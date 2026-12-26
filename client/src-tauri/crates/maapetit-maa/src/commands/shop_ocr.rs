//! Capture the running Petit Planet game window and extract the focused
//! Glenn's Goods item name via MaaFramework's built-in PaddleOCR model.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use maa_framework::buffer::MaaImageBuffer;
use maa_framework::common::{MaaStatus, Win32InputMethod, Win32ScreencapMethod};
use maa_framework::controller::Controller;
use maa_framework::resource::Resource;
use maa_framework::tasker::Tasker;
use maa_framework::toolkit::Toolkit;
use serde::Serialize;
use serde_json::{json, Value};

use maapetit_hdr::ManagedController;

use super::types::MaaState;
use maapetit_storage as utils;

pub const ERR_MAA_UNAVAILABLE: &str = "SHOP_OCR_MAA_UNAVAILABLE";
pub const ERR_TOOLKIT_UNAVAILABLE: &str = "SHOP_OCR_TOOLKIT_UNAVAILABLE";
pub const ERR_WINDOW_NOT_FOUND: &str = "SHOP_OCR_WINDOW_NOT_FOUND";
pub const ERR_CAPTURE_FAILED: &str = "SHOP_OCR_CAPTURE_FAILED";
pub const ERR_RESOURCE_NOT_FOUND: &str = "SHOP_OCR_RESOURCE_NOT_FOUND";
pub const ERR_RECOGNITION_FAILED: &str = "SHOP_OCR_RECOGNITION_FAILED";

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShopOcrCaptureResult {
    pub item_name: Option<String>,
    pub raw_texts: Vec<String>,
}

pub use petit_game::shop::{
    detect_yellow_selection_box, extract_selected_card_item_name, extract_shop_item_name, OcrBox,
};

struct CachedOcrEngine {
    // Keep `tasker` before `_resource` so Rust drops `Tasker` before `Resource`.
    tasker: Tasker,
    _resource: Resource,
}

struct CachedWin32Capture {
    hwnd: usize,
    controller: ManagedController,
}

// Temporary capture controller & OCR engine are held behind Mutexes and released
// explicitly via `aggregator_release_shop_ocr_impl` when the publish dialog closes.
struct ShopOcrRuntime {
    engine: Mutex<Option<CachedOcrEngine>>,
    capture: Mutex<Option<CachedWin32Capture>>,
}

static SHOP_OCR_RUNTIME: OnceLock<ShopOcrRuntime> = OnceLock::new();

fn runtime() -> &'static ShopOcrRuntime {
    SHOP_OCR_RUNTIME.get_or_init(|| ShopOcrRuntime {
        engine: Mutex::new(None),
        capture: Mutex::new(None),
    })
}

fn catch_toolkit_ffi<T>(call: impl FnOnce() -> T) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(call))
        .map_err(|_| ERR_TOOLKIT_UNAVAILABLE.to_string())
}

fn has_ocr_model_dir(path: &Path) -> bool {
    path.join("model").join("ocr").is_dir()
}

fn resolve_resource_dir(state: &MaaState) -> Result<PathBuf, String> {
    let mut candidates = Vec::new();
    if let Ok(guard) = state.resource_dir.lock() {
        if let Some(dir) = guard.as_ref() {
            candidates.push(dir.clone());
        }
    }
    if let Ok(exe_dir) = utils::get_exe_directory() {
        candidates.push(exe_dir.join("resource"));
        if let Some(parent) = exe_dir.parent() {
            candidates.push(parent.join("resource"));
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("resource"));
            if let Some(parent) = dir.parent() {
                candidates.push(parent.join("resource"));
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("resource"));
        if let Some(parent) = cwd.parent() {
            candidates.push(parent.join("resource"));
        }
    }
    for path in candidates {
        if has_ocr_model_dir(&path) {
            return Ok(path);
        }
    }
    Err(ERR_RESOURCE_NOT_FOUND.to_string())
}

fn find_loaded_instance_resource(state: &MaaState) -> Option<Resource> {
    let instances = state.instances.lock().ok()?;
    instances
        .values()
        .filter_map(|inst| inst.resource.as_ref())
        .find(|res| res.loaded())
        .cloned()
}

fn ensure_ocr_tasker(state: &MaaState) -> Result<Tasker, String> {
    let mut guard = runtime()
        .engine
        .lock()
        .map_err(|_| ERR_RECOGNITION_FAILED.to_string())?;
    if let Some(cached) = guard.as_ref() {
        return Ok(cached.tasker.clone());
    }

    let resource = if let Some(shared) = find_loaded_instance_resource(state) {
        shared
    } else {
        let res_dir = resolve_resource_dir(state)?;
        let resource = Resource::new().map_err(|_| ERR_RECOGNITION_FAILED.to_string())?;
        let res_str = res_dir.to_string_lossy().to_string();
        let job = resource
            .post_bundle(&res_str)
            .map_err(|_| ERR_RECOGNITION_FAILED.to_string())?;
        if job.wait() != MaaStatus::SUCCEEDED {
            return Err(ERR_RECOGNITION_FAILED.to_string());
        }
        resource
    };

    let tasker = Tasker::new().map_err(|_| ERR_RECOGNITION_FAILED.to_string())?;
    tasker
        .bind_resource(&resource)
        .map_err(|_| ERR_RECOGNITION_FAILED.to_string())?;
    let cloned = tasker.clone();
    *guard = Some(CachedOcrEngine {
        tasker,
        _resource: resource,
    });
    Ok(cloned)
}

/// Release any temporary Win32 capture controller (and its WGC session) and cached
/// OCR tasker/resource when the publish dialog closes.
pub async fn aggregator_release_shop_ocr_impl() {
    let _ = tokio::task::spawn_blocking(|| {
        if let Some(rt) = SHOP_OCR_RUNTIME.get() {
            let cap = rt.capture.lock().ok().and_then(|mut g| g.take());
            let eng = rt.engine.lock().ok().and_then(|mut g| g.take());
            drop(cap);
            drop(eng);
        }
    })
    .await;
}

fn is_petit_planet_window(name: &str, class_name: &str) -> bool {
    let lower_name = name.to_lowercase();
    let lower_class = class_name.to_lowercase();
    let title_match = lower_name.contains("星布谷地") || lower_name.contains("petit planet");
    if title_match {
        return true;
    }
    lower_class == "unitywndclass" && lower_name.contains("petit")
}

fn capture_via_existing_instance(state: &MaaState) -> Option<MaaImageBuffer> {
    let (controller, is_busy) = {
        let instances = state.instances.lock().ok()?;
        instances
            .values()
            .filter_map(|inst| {
                let ctrl = inst.controller.as_ref()?;
                if !ctrl.connected() {
                    return None;
                }
                Some((ctrl.clone(), inst.busy()))
            })
            .next()?
    };

    // When a task is actively running, read its cached frame first to avoid contending
    // with the active screencap pipeline.
    if is_busy {
        if let Ok(img) = controller.cached_image() {
            if img.width() > 0 && img.height() > 0 {
                return Some(img);
            }
        }
    }

    let id = controller.post_screencap().ok()?;
    if controller.wait(id) != MaaStatus::SUCCEEDED {
        return None;
    }
    controller.cached_image().ok()
}

fn controller_matches_hdr_mode(controller: &ManagedController) -> bool {
    #[cfg(windows)]
    {
        let want_proxy = maapetit_hdr::global_config().mode().uses_proxy();
        matches!(controller, ManagedController::HdrCustom(_)) == want_proxy
    }
    #[cfg(not(windows))]
    {
        let _ = controller;
        true
    }
}

fn wrap_connected_win32_controller(
    native: Controller,
    hwnd: usize,
    method: u64,
) -> ManagedController {
    #[cfg(windows)]
    {
        if !maapetit_hdr::global_config().mode().uses_proxy() {
            return ManagedController::Native(native);
        }
        match maapetit_hdr::HdrControllerHandle::wrap(native.clone(), hwnd as u64, method) {
            Ok(hdr_ctrl) => {
                let _ = hdr_ctrl.set_screenshot_target_short_side(720);
                let outer_ok = hdr_ctrl
                    .post_connection()
                    .map(|id| hdr_ctrl.wait(id) == MaaStatus::SUCCEEDED && hdr_ctrl.connected())
                    .unwrap_or(false);
                if outer_ok {
                    ManagedController::HdrCustom(hdr_ctrl)
                } else {
                    let _ = native.set_screenshot_use_raw_size(false);
                    let _ = native.set_screenshot_target_short_side(720);
                    ManagedController::Native(native)
                }
            }
            Err(_) => {
                let _ = native.set_screenshot_use_raw_size(false);
                let _ = native.set_screenshot_target_short_side(720);
                ManagedController::Native(native)
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd, method);
        ManagedController::Native(native)
    }
}

fn capture_via_win32_window() -> Result<MaaImageBuffer, String> {
    let windows = catch_toolkit_ffi(Toolkit::find_desktop_windows)?
        .map_err(|_| ERR_TOOLKIT_UNAVAILABLE.to_string())?;
    let target = windows
        .iter()
        .find(|w| is_petit_planet_window(&w.window_name, &w.class_name))
        .ok_or_else(|| ERR_WINDOW_NOT_FOUND.to_string())?;
    let hwnd = target.hwnd;

    let mut guard = runtime()
        .capture
        .lock()
        .map_err(|_| ERR_CAPTURE_FAILED.to_string())?;

    if let Some(cached) = guard.as_ref() {
        if cached.hwnd == hwnd
            && cached.controller.connected()
            && controller_matches_hdr_mode(&cached.controller)
        {
            if let Ok(id) = cached.controller.post_screencap() {
                if cached.controller.wait(id) == MaaStatus::SUCCEEDED {
                    if let Ok(img) = cached.controller.cached_image() {
                        if img.width() > 0 && img.height() > 0 {
                            return Ok(img);
                        }
                    }
                }
            }
        }
    }

    let methods = [
        Win32ScreencapMethod::FRAME_POOL,
        Win32ScreencapMethod::DXGI_DESKTOP_DUP,
        Win32ScreencapMethod::PRINT_WINDOW,
        Win32ScreencapMethod::GDI,
    ];
    for method in methods {
        let Ok(native) = Controller::new_win32(
            hwnd as *mut std::ffi::c_void,
            method.bits(),
            Win32InputMethod::SEIZE.bits(),
            Win32InputMethod::SEIZE.bits(),
        ) else {
            continue;
        };
        let _ = native.set_screenshot_target_short_side(720);
        let Ok(conn_id) = native.post_connection() else {
            continue;
        };
        if native.wait(conn_id) != MaaStatus::SUCCEEDED || !native.connected() {
            continue;
        }
        let controller = wrap_connected_win32_controller(native, hwnd, method.bits());
        let Ok(cap_id) = controller.post_screencap() else {
            continue;
        };
        if controller.wait(cap_id) != MaaStatus::SUCCEEDED {
            continue;
        }
        if let Ok(img) = controller.cached_image() {
            if img.width() > 0 && img.height() > 0 {
                *guard = Some(CachedWin32Capture { hwnd, controller });
                return Ok(img);
            }
        }
    }
    Err(ERR_CAPTURE_FAILED.to_string())
}

fn parse_ocr_boxes(detail: &Value) -> Vec<OcrBox> {
    let mut out = Vec::new();
    let Some(all) = detail.get("all").and_then(Value::as_array) else {
        return out;
    };
    for entry in all {
        let text = entry
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if text.is_empty() {
            continue;
        }
        let Some(rect) = entry.get("box").and_then(Value::as_array) else {
            continue;
        };
        if rect.len() < 4 {
            continue;
        }
        let x = rect[0].as_i64().unwrap_or(0) as i32;
        let y = rect[1].as_i64().unwrap_or(0) as i32;
        let w = rect[2].as_i64().unwrap_or(0) as i32;
        let h = rect[3].as_i64().unwrap_or(0) as i32;
        out.push(OcrBox { text, x, y, w, h });
    }
    out
}

fn run_ocr_on_roi(
    tasker: &Tasker,
    image: &MaaImageBuffer,
    roi: [i32; 4],
) -> Result<Vec<OcrBox>, String> {
    let reco_param = json!({
        "roi": roi,
        "threshold": 0.3
    })
    .to_string();

    let job = tasker
        .post_recognition("OCR", &reco_param, image)
        .map_err(|_| ERR_RECOGNITION_FAILED.to_string())?;
    job.wait();
    let task_id = job.id;
    let detail = tasker
        .get_task_detail(task_id)
        .map_err(|_| ERR_RECOGNITION_FAILED.to_string())?
        .and_then(|td| {
            td.nodes
                .into_iter()
                .flatten()
                .find_map(|node| {
                    node.recognition.or_else(|| {
                        if node.reco_id > 0 {
                            tasker.get_recognition_detail(node.reco_id).ok().flatten()
                        } else {
                            None
                        }
                    })
                })
                .or_else(|| {
                    td.node_id_list.into_iter().find_map(|nid| {
                        let node = tasker.get_node_detail(nid).ok().flatten()?;
                        node.recognition.or_else(|| {
                            if node.reco_id > 0 {
                                tasker.get_recognition_detail(node.reco_id).ok().flatten()
                            } else {
                                None
                            }
                        })
                    })
                })
        });

    Ok(detail
        .as_ref()
        .map(|d| parse_ocr_boxes(&d.detail))
        .unwrap_or_default())
}

pub async fn aggregator_capture_shop_item_impl(
    state: &Arc<MaaState>,
) -> Result<ShopOcrCaptureResult, String> {
    let state = state.clone();
    tokio::task::spawn_blocking(move || {
        state
            .library
            .ensure_loaded()
            .map_err(|_| ERR_MAA_UNAVAILABLE.to_string())?;
        let image = match capture_via_existing_instance(&state) {
            Some(img) if img.width() > 0 && img.height() > 0 => img,
            _ => capture_via_win32_window()?,
        };
        let width = image.width();
        let height = image.height();
        if width <= 0 || height <= 0 {
            return Err(ERR_CAPTURE_FAILED.to_string());
        }

        let tasker = ensure_ocr_tasker(&state)?;

        // 1. Check whether the Glenn's Goods dialog yellow-bordered card is active.
        if let Some(raw) = image.raw_data() {
            if let Some((bx, by, bw, bh)) =
                detect_yellow_selection_box(raw, width, height, image.channels())
            {
                let card_boxes = run_ocr_on_roi(&tasker, &image, [bx, by, bw, bh])?;
                if let Some(item_name) = extract_selected_card_item_name(&card_boxes) {
                    let raw_texts = card_boxes.iter().map(|b| b.text.clone()).collect();
                    return Ok(ShopOcrCaptureResult {
                        item_name: Some(item_name),
                        raw_texts,
                    });
                }
            }
        }

        // 2. Fallback to the in-world stand interaction overlay ("购买 / 试穿 / 查看详情").
        let roi_x = ((width as f64) * 0.48).round() as i32;
        let roi_y = ((height as f64) * 0.25).round() as i32;
        let roi_w = (width - roi_x).max(1);
        let roi_h = ((height as f64) * 0.62)
            .round()
            .min((height - roi_y) as f64) as i32;

        let boxes = run_ocr_on_roi(&tasker, &image, [roi_x, roi_y, roi_w, roi_h.max(1)])?;
        let raw_texts = boxes.iter().map(|b| b.text.clone()).collect();
        let item_name = extract_shop_item_name(&boxes);
        Ok(ShopOcrCaptureResult {
            item_name,
            raw_texts,
        })
    })
    .await
    .map_err(|_| ERR_RECOGNITION_FAILED.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_ocr_model_dir_rejects_empty_resource_dir() {
        let base =
            std::env::temp_dir().join(format!("maapetit-shop-ocr-res-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        assert!(!has_ocr_model_dir(&base));

        std::fs::create_dir_all(base.join("model").join("ocr")).unwrap();
        assert!(has_ocr_model_dir(&base));
        let _ = std::fs::remove_dir_all(&base);
    }
}

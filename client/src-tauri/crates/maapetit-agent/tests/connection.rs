use maa_framework::{
    agent_client::AgentClient, controller::Controller, custom_controller::CustomControllerCallback,
    resource::Resource, tasker::Tasker,
};
use std::{
    env, fs,
    path::PathBuf,
    process::{Child, Command},
    time::{Duration, Instant},
};

struct Screen {
    hwnd: usize,
    png: Vec<u8>,
}

fn resources() -> PathBuf {
    env::var_os("MAAPETIT_TEST_RESOURCE").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../../resource"),
        PathBuf::from,
    )
}

impl Screen {
    fn fixture(dir: &std::path::Path) -> image::ImageResult<Self> {
        let mut frame = image::RgbImage::new(1280, 720);
        for y in 64..76 {
            for x in 37..45 {
                frame.put_pixel(x, y, image::Rgb([255; 3]));
            }
        }
        let images = resources().join("image");
        for folder in ["dialogue", "exploration", "fishing", "cooking"] {
            let dest = dir.join("resource/image").join(folder);
            fs::create_dir_all(&dest)?;
            for item in fs::read_dir(images.join(folder))? {
                let item = item?;
                if item.file_type()?.is_file() {
                    fs::write(dest.join(item.file_name()), fs::read(item.path())?)?;
                }
            }
        }
        image::imageops::crop_imm(&frame, 37, 64, 8, 12)
            .to_image()
            .save(dir.join("resource/image/marker.png"))?;
        let mut png = std::io::Cursor::new(Vec::new());
        frame.write_to(&mut png, image::ImageFormat::Png)?;
        Ok(Self {
            hwnd: 0,
            png: png.into_inner(),
        })
    }
}
impl CustomControllerCallback for Screen {
    fn get_info(&self) -> String {
        format!(r#"{{"hwnd":{}}}"#, self.hwnd)
    }
    fn connect(&self) -> bool {
        true
    }

    fn request_uuid(&self) -> Option<String> {
        Some("test".into())
    }

    fn screencap(&self) -> Option<Vec<u8>> {
        Some(self.png.clone())
    }
}

struct Server(Child);

impl Server {
    fn wait_until(
        &mut self,
        check: impl Fn(&mut Child) -> std::io::Result<bool>,
    ) -> std::io::Result<()> {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !check(&mut self.0)? {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for agent (status {:?})",
                self.0.try_wait()?
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(())
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
#[ignore = "set MAAFW_BINARY_PATH to the directory containing MaaFramework and MaaAgentServer"]
fn runs_desktop_actions() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(windows)]
    if let Some(path) = env::var_os(window::FIXTURE) {
        return window::hidden_window(path.into());
    }
    let sdk = PathBuf::from(env::var_os("MAAFW_BINARY_PATH").ok_or("missing MAAFW_BINARY_PATH")?);
    let data = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR"))?;
    let screen = Screen::fixture(data.path())?;
    #[cfg(windows)]
    winsafe::SetDllDirectory(Some(&sdk.to_string_lossy())).unwrap();
    maa_framework::load_library(&sdk.join(format!(
        "{}MaaFramework{}",
        env::consts::DLL_PREFIX,
        env::consts::DLL_SUFFIX
    )))?;
    maa_framework::configure_logging(&data.path().to_string_lossy())?;
    eprintln!("MaaFramework {}", maa_framework::maa_version());

    let resource = Resource::new()?;
    let mut client = AgentClient::new(None)?;
    client.bind(resource.clone())?;
    client.set_timeout(20000)?;
    let output = data.path().join("stdout.log");
    let agent = env::var_os("MAAPETIT_TEST_AGENT")
        .unwrap_or_else(|| env!("CARGO_BIN_EXE_maapetit-agent").into());
    eprintln!("Testing {}", PathBuf::from(&agent).display());
    let mut process = Server(
        Command::new(agent)
            .current_dir(data.path())
            .arg(
                client
                    .identifier()
                    .ok_or("missing MaaFramework identifier")?,
            )
            .env("MAAPETIT_DATA_DIR", data.path())
            .env("MAAPETIT_NOTIFY_READY", "1")
            .stdout(fs::File::create(&output)?)
            .spawn()?,
    );
    process.wait_until(|child| {
        assert_eq!(
            child.try_wait()?,
            None,
            "agent exited before announcing readiness"
        );
        Ok(fs::read_to_string(&output)?
            .lines()
            .any(|line| line == "MAAPETIT_AGENT_READY"))
    })?;
    client.connect()?;
    assert!(client
        .custom_action_list()?
        .iter()
        .any(|name| name == "LogMessageAction"));

    for file in [
        "common.json",
        "custom_movement.json",
        "exploration.json",
        "game_keys.json",
    ] {
        let pipeline = resources().join("pipeline").join(file);
        assert!(resource
            .post_pipeline(&pipeline.to_string_lossy())?
            .wait()
            .succeeded());
    }
    let controller = Controller::new_custom(screen)?;
    assert!(controller.wait(controller.post_connection()?).succeeded());
    let tasker = Tasker::new()?;
    tasker.bind_resource(&resource)?;
    tasker.bind_controller(&controller)?;
    #[cfg(windows)]
    {
        // The workbench launches this pipeline directly, outside the staged
        // task list. An unregistered action also fails, but cannot report
        // the original request back to the workbench.
        let invalid = r#"{"MaaPetit_GlennFood":{"custom_action_param":{"request":"shop-test"}}}"#;
        assert!(tasker
            .post_task("MaaPetit_GlennFood", invalid)?
            .wait()
            .failed());
        let error: serde_json::Value =
            serde_json::from_slice(&fs::read(data.path().join("config/glenn-food-error.json"))?)?;
        assert_eq!(error["request"], "shop-test");
        assert!(!data.path().join("config/glenn-food.json").exists());
    }
    let marker = r#"{
        "MaaPetit_Daily_Action":{"next":["MaaPetit_UITemplate"],"timeout":1000},
        "MaaPetit_UITemplate":{"custom_recognition_param":{
            "template":"marker.png","roi":[30,60,20,20],"threshold":0.99
        }}
    }"#;
    assert!(tasker
        .post_task("MaaPetit_Daily_Action", marker)?
        .wait()
        .succeeded());
    let id = tasker
        .get_latest_node("MaaPetit_UITemplate")?
        .ok_or("template node not executed")?;
    let node = tasker.get_node_detail(id)?.ok_or("missing node details")?;
    let hit = tasker
        .get_recognition_detail(node.reco_id)?
        .ok_or("missing recognition details")?;
    assert!(hit.hit);
    let rect = hit.box_rect;
    assert_eq!((rect.x, rect.y, rect.width, rect.height), (37, 64, 8, 12));
    assert!(tasker
        .post_task("MaaPetit_Daily_Message", "{}")?
        .wait()
        .succeeded());
    let wait =
        r#"{"MaaPetit_CustomMovement":{"custom_action_param":{"movements":[["wait",0.01]]}}}"#;
    assert!(tasker
        .post_task("MaaPetit_CustomMovement", wait)?
        .wait()
        .succeeded());
    let invalid =
        r#"{"MaaPetit_CustomMovement":{"custom_action_param":{"movements":[["wait",31]]}}}"#;
    assert!(tasker
        .post_task("MaaPetit_CustomMovement", invalid)?
        .wait()
        .failed());
    #[cfg(windows)]
    assert!(tasker
        .post_task("MaaPetit_CloseGame", "{}")?
        .wait()
        .failed());
    #[cfg(windows)]
    window::check_close(&resource, data.path())?;
    check_replay(&resource, data.path())?;
    // An image with no text is a valid OCR result, not a capture error.
    let empty = r#"{"MaaPetit_InspectUI":{"custom_action_param":{"save_snapshot":false}}}"#;
    assert!(tasker
        .post_task("MaaPetit_InspectUI", empty)?
        .wait()
        .succeeded());
    check_stop(
        &tasker,
        "MaaPetit_CustomMovement",
        r#"{"MaaPetit_CustomMovement":{
        "custom_action_param":{"movements":[["wait",30]]},
        "next":["MaaPetit_Daily_Message"]
    }}"#,
    )?;
    #[cfg(windows)]
    {
        // No bound game window. A configured resident task must wait without sending input.
        check_stop(
            &tasker,
            "MaaPetit_Exploration",
            r#"{
            "MaaPetit_Assist_Dialogue":{"custom_action_param":{"value":true}},
            "MaaPetit_Assist_DialogueChoice":{"custom_action_param":{
                "mode":"single","skip_npc_menu":true,"blacklist":"店铺、旅程"
            }},
            "MaaPetit_Exploration":{"next":["MaaPetit_Daily_Message"]}
        }"#,
        )?;
        // Exercise the actual task overrides, with no other enabled assist to
        // mask a missing registration or a template that failed to load.
        let manifest = fs::read(resources().parent().unwrap().join("tasks/Exploration.json"))?;
        let options: serde_json::Value = serde_json::from_slice(&manifest)?;
        let features: Vec<&str> = serde_json::from_str(include_str!("../assists.json"))?;
        for selected in &features {
            let mut pipeline =
                serde_json::json!({"MaaPetit_Exploration":{"next":["MaaPetit_Daily_Message"]}});
            for feature in &features {
                let name = if feature == selected { "Yes" } else { "No" };
                let overrides = options["option"][feature]["cases"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|case| case["name"] == name)
                    .unwrap_or_else(|| panic!("{feature} lacks {name}"));
                pipeline
                    .as_object_mut()
                    .unwrap()
                    .extend(overrides["pipeline_override"].as_object().unwrap().clone());
            }
            eprintln!("Testing {selected} alone");
            check_stop(&tasker, "MaaPetit_Exploration", &pipeline.to_string())?;
        }
    }
    client.disconnect()?;
    process.wait_until(|child| Ok(child.try_wait()?.is_some()))?;
    assert!(process.0.wait()?.success());
    let log = fs::read_dir(data.path().join("debug/messages"))?
        .next()
        .unwrap()?;
    let contents = fs::read_to_string(log.path())?;
    assert!(contents.contains("MaaPetit ready"));
    assert!(contents.contains("MaaPetit_Daily_Message"));
    Ok(())
}

fn check_replay(
    resource: &Resource,
    data: &std::path::Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../..");
    assert!(resource
        .post_ocr_model(&resources().join("model/ocr").to_string_lossy())?
        .wait()
        .succeeded());
    assert!(resource
        .post_image(&resources().join("image").to_string_lossy())?
        .wait()
        .succeeded());
    let png = fs::read(root.join("tests/fixtures/glenn_sell/glenn_sell_3_qty14_1star.png"))?;
    let controller = Controller::new_custom(Screen { hwnd: 0, png })?;
    assert!(controller.wait(controller.post_connection()?).succeeded());
    let tasker = Tasker::new()?;
    tasker.bind_resource(resource)?;
    tasker.bind_controller(&controller)?;
    assert!(tasker
        .post_task("MaaPetit_InspectUI", "{}")?
        .wait()
        .succeeded());
    #[derive(serde::Deserialize)]
    struct Inspection {
        frame_size: [u32; 2],
        ocr_count: usize,
        ocr_hits: Vec<Hit>,
    }
    #[derive(serde::Deserialize)]
    struct Hit {
        text: String,
        center: [i32; 2],
    }
    let path = fs::read_dir(data.join("debug/calibration"))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|file| file.to_string_lossy().ends_with("-screen.json"))
        .ok_or("missing inspection report")?;
    let inspection: Inspection = serde_json::from_slice(&fs::read(&path)?)?;
    assert_eq!(inspection.frame_size, [1280, 720]);
    assert_eq!(inspection.ocr_count, inspection.ocr_hits.len());
    eprintln!("Detected {} OCR hits", inspection.ocr_count);
    assert!(inspection
        .ocr_hits
        .iter()
        .any(|hit| hit.text.contains("商店") && hit.center[0] < 180 && hit.center[1] < 70));
    let output = image::open(path.with_extension("png"))?.to_rgb8();
    assert!(image::imageops::crop_imm(&output, 1140, 700, 140, 20)
        .to_image()
        .as_raw()
        .iter()
        .all(|&byte| byte == 0));
    #[cfg(windows)]
    {
        // Only an OCR gate. No movement, item catalog request, or publication.
        for (text, expected) in [("商店", true), ("打开货柜", false)] {
            let options = serde_json::json!({"MaaPetit_ShopItemScan":{"custom_action_param":{
                "pipeline_name":"offline_scan",
                "steps":[{"gate":{"text":text,"roi":[0,0,230,85]},"duration_s":0}]
            }}});
            let job = tasker.post_task("MaaPetit_ShopItemScan", &options.to_string())?;
            assert_eq!(job.wait().succeeded(), expected);
        }
        let history: Vec<serde_json::Value> = serde_json::from_slice(&fs::read(
            data.join("config/shop_item_scan/offline_scan.json"),
        )?)?;
        assert_eq!(history.len(), 2);
        assert_eq!(history[0]["matched"], true);
        assert_eq!(history[1]["matched"], false);
    }
    // A real shop frame is neither the mailbox nor a valid target for input.
    let guarded = [
        "MaaPetit_ClaimMail",
        "MaaPetit_ClaimEvents",
        #[cfg(windows)]
        "MaaPetit_CoastalFishing",
        #[cfg(windows)]
        "MaaPetit_InlandLakeFishing",
        #[cfg(windows)]
        "MaaPetit_BazaarBridgeFishing",
        #[cfg(windows)]
        "MaaPetit_CoastalPatrolTest",
    ];
    for entry in guarded {
        assert!(tasker.post_task(entry, "{}")?.wait().failed());
    }
    let log = fs::read_dir(data.join("debug/messages"))?.next().unwrap()?;
    let contents = fs::read_to_string(log.path())?;
    for entry in guarded {
        assert!(contents
            .lines()
            .any(|line| line.contains(entry) && line.contains("游戏不在前台")));
    }
    Ok(())
}

fn check_stop(
    tasker: &Tasker,
    entry: &str,
    options: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let sink = tasker.add_context_sink(move |event, _| {
        if event == "Node.Action.Starting" {
            let _ = tx.send(());
        }
    })?;
    let marker_before = tasker.get_latest_node("MaaPetit_Daily_Message")?;
    let job = tasker.post_task(entry, options)?;
    rx.recv_timeout(Duration::from_secs(5))?;
    tasker.remove_context_sink(sink);
    // Let the remote callback enter its wait before requesting cancellation.
    std::thread::sleep(Duration::from_millis(100));
    assert!(!job.status().done(), "{entry} returned before cancellation");
    tasker.post_stop()?;
    let deadline = Instant::now() + Duration::from_secs(3);
    while !job.status().done() {
        assert!(Instant::now() < deadline, "{entry} ignored stop");
        std::thread::sleep(Duration::from_millis(20));
    }
    // MaaFramework may mark a stopped task successful. The next action must
    // remain untouched, and the agent must accept a fresh request.
    assert_eq!(
        tasker.get_latest_node("MaaPetit_Daily_Message")?,
        marker_before
    );
    assert!(tasker
        .post_task("MaaPetit_Daily_Message", "{}")?
        .wait()
        .succeeded());
    Ok(())
}

#[cfg(windows)]
mod window {
    use super::*;
    use windows::{
        core::w,
        Win32::{
            Foundation::{HWND, LPARAM, LRESULT, WPARAM},
            System::LibraryLoader::GetModuleHandleW,
            UI::WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW,
                GetWindowThreadProcessId, RegisterClassW, MSG, WINDOW_EX_STYLE, WM_CLOSE,
                WNDCLASSW, WS_OVERLAPPED,
            },
        },
    };

    pub(super) const FIXTURE: &str = "MAAPETIT_TEST_WINDOW_PATH";

    unsafe extern "system" fn dispatch(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        // SAFETY: forward the system-supplied arguments unchanged.
        unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
    }

    /// Re-enter the test harness in a child process, without a game or visible UI.
    pub(super) fn hidden_window(path: PathBuf) -> Result<(), Box<dyn std::error::Error>> {
        // SAFETY: this thread owns the window and handles its messages. The class
        // name and default procedure remain live for the lifetime of this process.
        unsafe {
            let class = WNDCLASSW {
                hInstance: GetModuleHandleW(None)?.into(),
                lpfnWndProc: Some(dispatch),
                lpszClassName: w!("UnityWndClass"),
                ..Default::default()
            };
            assert_ne!(RegisterClassW(&class), 0);
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class.lpszClassName,
                w!("Petit Planet"),
                WS_OVERLAPPED,
                0,
                0,
                100,
                100,
                None,
                None,
                Some(class.hInstance),
                None,
            )?;
            fs::write(path, (hwnd.0 as usize).to_string())?;
            let mut msg = MSG::default();
            loop {
                assert!(GetMessageW(&mut msg, None, 0, 0).0 > 0);
                DispatchMessageW(&msg);
                if msg.hwnd == hwnd && msg.message == WM_CLOSE {
                    return Ok(());
                }
            }
        }
    }

    pub(super) fn check_close(
        resource: &Resource,
        dir: &std::path::Path,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let handle = dir.join("test-window");
        let mut child = Server(
            Command::new(env::current_exe()?)
                .args(["--ignored", "--exact", "runs_desktop_actions"])
                .env(FIXTURE, &handle)
                .spawn()?,
        );
        child.wait_until(|proc| {
            assert_eq!(proc.try_wait()?, None);
            Ok(handle.is_file() && handle.metadata()?.len() > 0)
        })?;
        let hwnd = fs::read_to_string(handle)?.parse::<usize>()?;
        let mut owner = 0;
        // SAFETY: Windows checks the borrowed handle and writes into a live PID slot.
        unsafe { GetWindowThreadProcessId(HWND(hwnd as _), Some(&mut owner)) };
        assert_eq!(owner, child.0.id());
        let controller = Controller::new_custom(Screen {
            hwnd,
            png: Vec::new(),
        })?;
        assert!(controller.wait(controller.post_connection()?).succeeded());
        let tasker = Tasker::new()?;
        tasker.bind_resource(resource)?;
        tasker.bind_controller(&controller)?;
        let options = r#"{"MaaPetit_CloseGame":{"custom_action_param":{"force_kill":false,"graceful_wait":2}}}"#;
        assert!(tasker
            .post_task("MaaPetit_CloseGame", options)?
            .wait()
            .succeeded());
        child.wait_until(|proc| Ok(proc.try_wait()?.is_some()))?;
        assert!(child.0.wait()?.success());
        Ok(())
    }
}

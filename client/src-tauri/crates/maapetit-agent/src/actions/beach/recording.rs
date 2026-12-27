use super::super::claim::Screen;
use super::{
    desktop::Host,
    options::Direction,
    runtime::{Image, Run},
};
use chrono::Local;
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub(super) struct Evidence {
    summary: Option<PathBuf>,
    path: PathBuf,
    next: f64,
    saved: Option<f64>,
    observed: f64,
    error: bool,
    dirty: bool,
}
fn save(path: &Path, bgr: &[u8]) -> Option<()> {
    let [l, t, r, b] = maapetit_diagnostic_images::uid_cover_bounds(1280, 720)
        .ok()?
        .map(|v| v as usize);
    let mut rgb = bgr.to_owned();
    for row in rgb.chunks_exact_mut(3840).take(b).skip(t) {
        row[l * 3..r * 3].fill(0)
    }
    for p in rgb.chunks_exact_mut(3) {
        p.swap(0, 2);
    }
    let dir = path.parent()?;
    fs::create_dir_all(dir).ok()?;
    let mut file = NamedTempFile::new_in(dir).ok()?;
    use image::ImageEncoder;
    image::codecs::png::PngEncoder::new_with_quality(
        &mut file,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::Sub,
    )
    .write_image(&rgb, 1280, 720, image::ExtendedColorType::Rgb8)
    .ok()?;
    file.persist(path).ok()?;
    Some(())
}
fn trim(current: &Path) {
    let Some(dir) = current.parent() else { return };
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let names = regex::Regex::new(r"^[0-9]{8}-[0-9]{6}-[0-9]{6}\.png$").unwrap();
    let mut paths: Vec<_> = entries
        .flatten()
        .filter(|e| {
            e.file_type().is_ok_and(|ty| ty.is_file())
                && names.is_match(&e.file_name().to_string_lossy())
        })
        .map(|e| e.path())
        .filter(|p| p != current)
        .collect();
    paths.sort_unstable();
    let mut remaining =
        (5 * 1024 * 1024u64).saturating_sub(current.metadata().map_or(0, |m| m.len()));
    let mut slots = 11;
    for p in paths.into_iter().rev() {
        let Ok(m) = p.symlink_metadata() else {
            continue;
        };
        if !m.is_file() {
            continue;
        }
        if slots > 0 && m.len() <= remaining {
            slots -= 1;
            remaining -= m.len();
        } else {
            let _ = fs::remove_file(p);
        }
    }
}
impl Evidence {
    pub fn note(&self) -> String {
        match (self.error, self.saved) {
            (true, Some(_)) => format!("保存退出帧失败，保留最近一次截图 {}。", self.name()),
            (true, None) => "保存退出帧失败。".into(),
            (false, None) => "退出前没有有效游戏帧。".into(),
            (false, Some(_)) => format!("退出帧已保存到 debug/beachcombing/{}。", self.name()),
        }
    }
    fn name(&self) -> &str {
        self.path.file_name().unwrap().to_str().unwrap()
    }
    fn write(&mut self, bgr: &[u8]) {
        self.error = save(&self.path, bgr).is_none();
        if !self.error {
            if self.saved.is_none() {
                trim(&self.path)
            }
            self.saved = Some(self.observed);
            self.dirty = false;
        }
    }
}
impl<H: Host> Run<H> {
    pub fn begin_recording(&mut self, root: &Path) {
        let summary = root.join("cache/beachcombing-last-run.json");
        if let Some(old) = fs::read(&summary)
            .ok()
            .and_then(|v| serde_json::from_slice::<Value>(&v).ok())
            .filter(|v| v["status"] == "running")
        {
            let n = |k: &str| old[k].as_u64().unwrap_or(0);
            let note = old["screenshot"]
                .as_str()
                .map(|name| format!("最近画面见 debug/beachcombing/{name}。"))
                .unwrap_or_default();
            self.io.log(&format!("上次赶海未记录结束，可能意外退出。最后确认收获 {} 只。出钳 {} 次，未确认收获 {} 次，结果待确认 {} 次。{note}",n("catches"),n("attempts"),n("unconfirmed"),n("pending")));
        }
        self.evidence = Some(Evidence {
            summary: Some(summary),
            path: root
                .join("debug/beachcombing")
                .join(Local::now().format("%Y%m%d-%H%M%S-%6f.png").to_string()),
            next: 0.,
            saved: None,
            observed: 0.,
            error: false,
            dirty: false,
        });
        self.checkpoint("running", "");
    }
    pub fn observe(&mut self, f: &Image<H>, regular: bool) {
        let now = self.now();
        self.last = Some(f.clone());
        if let Some(e) = &mut self.evidence {
            e.observed = now;
            e.dirty = true;
            if regular && now >= e.next {
                e.next = now + 5.;
                e.write(f.pixels());
                self.checkpoint("running", "");
            }
        }
    }
    pub fn loss(&mut self, f: &Image<H>) {
        if !self.opts.debug || self.count.losses >= 3 || self.now() < self.count.next_loss {
            return;
        }
        self.count.losses += 1;
        self.count.next_loss = self.now() + 60.;
        if let Some(e) = &self.evidence {
            let path = e.path.with_file_name(format!(
                "{}-loss-{}.png",
                e.path.file_stem().unwrap().to_string_lossy(),
                self.count.losses
            ));
            save(&path, f.pixels());
        }
    }
    pub fn checkpoint(&mut self, status: &str, reason: &str) {
        let now = self.now();
        let Some(e) = &mut self.evidence else { return };
        if status != "running" && e.dirty {
            if let Some(f) = &self.last {
                e.write(f.pixels());
                trim(&e.path);
            }
        }
        let Some(path) = &e.summary else { return };
        let c = &self.count;
        let r = &self.results;
        let percent = |v: f64| (10000. * v).round_ties_even() / 100.;
        let row = json!({"status":status,"reason":reason,"catches":r.catches,"attempts":r.attempts,"unconfirmed":r.unconfirmed,
            "pending":r.attempts.saturating_sub(r.catches+r.unconfirmed),"acquisitions":c.acquired,"rechases":c.rechases,
            "confidence_percent":percent(self.opts.confidence),"tracking_confidence_percent":percent(self.opts.tracking()),
            "rechase_confidence_percent":(100.*self.opts.rechase).round_ties_even()as u32,"frames":c.frames,"matched":c.matched,
            "missed":c.missed,"suppressed_details":c.suppressed,"loss_images":c.losses,"patrol_direction":self.dir.map(Direction::name),
            "route_retries":c.retries,"screenshot":e.saved.map(|_|e.name()),"screenshot_age_ms":e.saved.map(|s|((now-s)*1000.).round_ties_even()as u64),
            "screenshot_error":e.error.then_some("保存失败"),"updated_at":Local::now().timestamp()});
        let write = || -> Option<()> {
            let dir = path.parent()?;
            fs::create_dir_all(dir).ok()?;
            let mut tmp = NamedTempFile::new_in(dir).ok()?;
            serde_json::to_writer(&mut tmp, &row).ok()?;
            tmp.persist(path).ok()?;
            Some(())
        };
        if write().is_none() {
            e.summary = None;
            self.io.log("无法保存赶海退出状态，本次仅记录消息日志。");
        }
    }
}

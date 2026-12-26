mod panel;
mod pointer;
#[cfg(test)]
mod replay;

use crate::actions::{input::Session, key, vision::Frame};
use panel::{Batch, Panel};
use pointer::{Click, Sampler, Samples};
use std::{
    io::{self, Write},
    time::{Duration, Instant},
};

type Rect = [i32; 4];
const CLOSE: Rect = [1193, 17, 56, 47];
const EXPIRY: Duration = Duration::from_secs(2);
const PREFIX: &str = "__MAAPETIT_FERTILIZER_V1__";

#[derive(Debug, PartialEq, Eq)]
struct Start {
    batch: Batch,
    started_ms: i64,
}

impl Start {
    fn send(&self, mut writer: impl Write) -> io::Result<()> {
        let event = serde_json::json!({
            "kind":"fertilizer.started","id":uuid::Uuid::new_v4().simple().to_string(),
            "startedAt":self.started_ms,"bags":self.batch.bags,"minutes":self.batch.minutes,
        });
        writeln!(writer, "{PREFIX}{event}")?;
        writer.flush()
    }
}

#[derive(Default)]
struct Page {
    close_icon: Vec<i64>,
    signature: Option<Vec<bool>>,
    batch: Option<Batch>,
    last_ready: Option<Instant>,
    click: Option<Click>,
    missing_since: Option<Instant>,
}

enum Observation {
    Watching,
    Closed(Option<Start>),
}

impl Page {
    fn accept(&mut self, click: Click, now: Instant) {
        if self.batch.is_none() || now.duration_since(click.released) > EXPIRY {
            return;
        }
        // A retry requires a ready frame between releases. A double click
        // while the panel is closing belongs to the first start.
        if let Some(old) = self.click {
            if !self
                .last_ready
                .is_some_and(|ready| old.released <= ready && ready < click.pressed)
            {
                return;
            }
        }
        self.click = Some(click);
        self.missing_since = None;
    }

    fn observe(
        &mut self,
        panel: &Panel<'_>,
        captured: Instant,
        now: Instant,
        samples: Samples,
        read: impl Fn(Rect) -> String,
    ) -> Observation {
        if self
            .click
            .is_some_and(|c| now.duration_since(c.released) > EXPIRY)
            && (panel.visible()
                || self
                    .missing_since
                    .is_none_or(|t| now.duration_since(t) > Duration::from_millis(500)))
        {
            self.click = None;
            self.missing_since = None;
        }
        let mut held = samples.held.is_some_and(|t| captured >= t);
        // A capture started before a press may still include a last ingredient change.
        let split = if panel.visible() {
            samples.clicks.partition_point(|c| c.pressed <= captured)
        } else {
            samples.clicks.len()
        };
        let (completed, pending) = samples.clicks.split_at(split);
        for &click in completed {
            held |= click.pressed <= captured && captured < click.released;
            self.accept(click, now);
        }
        if !panel.visible() {
            let (Some(click), Some(batch)) = (self.click, self.batch) else {
                return Observation::Closed(None);
            };
            if !panel.gone(&self.close_icon) {
                self.missing_since = None;
                return Observation::Watching;
            }
            if self.missing_since.is_none() {
                self.missing_since = Some(now);
                return Observation::Watching;
            }
            return Observation::Closed(Some(Start {
                batch,
                started_ms: click.started_ms,
            }));
        }
        self.missing_since = None;
        if !held {
            self.update(panel, captured, !pending.is_empty(), read);
        }
        for &click in pending {
            self.accept(click, now);
        }
        Observation::Watching
    }

    fn update(
        &mut self,
        panel: &Panel<'_>,
        captured: Instant,
        pending: bool,
        read: impl Fn(Rect) -> String,
    ) {
        let exiting = self.click.is_some() && !pending;
        let Some(signature) = panel.signature() else {
            if !exiting {
                self.batch = None;
                self.signature = None;
                self.click = None;
            }
            return;
        };
        if self.signature.as_ref().is_some_and(|old| {
            old.iter()
                .zip(&signature)
                .filter(|(a, b)| a != b)
                .take(35)
                .count()
                < 35
        }) {
            self.last_ready = Some(captured);
            return;
        }
        let materials = read([1160, 80, 102, 45]);
        let summary = read([970, 570, 195, 123]);
        let batch = Batch::parse(&materials, &summary);
        if batch.is_none()
            && !summary.chars().any(|c| c.is_ascii_digit())
            && materials.replace(' ', "") != "0/50"
            && (exiting
                || self
                    .last_ready
                    .is_some_and(|t| captured.duration_since(t) <= Duration::from_millis(400)))
        {
            return;
        }
        if self.batch != batch {
            self.click = None;
        }
        self.batch = batch;
        self.signature = batch.map(|_| signature);
        if batch.is_some() {
            self.last_ready = Some(captured);
        }
    }
}

pub(super) struct Fertilizer {
    enabled: bool,
    active: Option<(Sampler, Page)>,
    next: Option<Instant>,
}

impl Fertilizer {
    pub(super) fn new(enabled: bool) -> Self {
        Self {
            enabled,
            active: None,
            next: None,
        }
    }
    pub(super) fn reset(&mut self) {
        self.active = None;
        self.next = None;
    }

    pub(super) fn tick(
        &mut self,
        session: &Session<'_>,
        frame: &Frame<'_>,
        capture_started: Instant,
    ) -> Result<bool, &'static str> {
        if !self.enabled {
            return Ok(false);
        }
        if self.next.is_some_and(|next| capture_started < next) {
            return Ok(self.active.is_some());
        }
        let panel = Panel::new(frame.bgr().as_chunks::<3>().0);
        let read = |roi: Rect| {
            let mut hits = frame.ocr(roi).unwrap_or_default();
            hits.sort_by_key(|h| (h.rect.y / 12, h.rect.x));
            hits.into_iter().map(|h| h.text).collect::<String>()
        };
        if self.active.is_none() {
            self.next = Some(capture_started + Duration::from_millis(350));
            if !panel.visible() {
                return Ok(false);
            }
            let Some((_, window)) = session.foreground() else {
                return Ok(false);
            };
            let menu = key::resolve(session.context, "menu").ok_or("无法读取配肥窗口的返回键。")?;
            let Some(sampler) = Sampler::start(&window, menu) else {
                return Ok(false);
            };
            if !read([64, 14, 78, 54]).contains("配肥") {
                return Ok(false);
            }
            self.active = Some((
                sampler,
                Page {
                    close_icon: panel.close_icon(),
                    ..Page::default()
                },
            ));
        }
        self.next = Some(capture_started + Duration::from_millis(90));
        let Some((sampler, page)) = &mut self.active else {
            return Ok(false);
        };
        let Some(samples) = sampler.take() else {
            self.reset();
            return Ok(false);
        };
        if let Observation::Closed(event) =
            page.observe(&panel, capture_started, Instant::now(), samples, read)
        {
            if let Some(event) = event {
                if session.foreground().is_some() && sampler.take().is_some() {
                    event
                        .send(io::stdout().lock())
                        .map_err(|_| "无法向宿主报告配肥开始时间。")?;
                }
            }
            self.reset();
        }
        Ok(true)
    }
}

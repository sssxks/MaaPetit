//! Observe desktop gain toasts and catch dialogue without sending inputs.
mod catalog;
mod screen;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(super) use tests::toast;

use super::vision::{Frame, TextHit};
use maapetit_account::{Catch, CatchKind, Rarity};
use petit_task::{
    CatchMarks, ToastStack, BOTTOM_REEMIT_GUARD, RECENT_CATCH_WINDOW, TOAST_RESET_GRACE,
};
use screen::{Row, Signature, Toast};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Event {
    pub(super) kind: CatchKind,
    pub(super) catch: Catch,
    pub(super) upgrade: bool,
}

pub(super) fn has_toast(bgr: &[u8]) -> bool {
    bgr.len() == 1280 * 720 * 3 && screen::visible(bgr.as_chunks::<3>().0)
}

#[derive(Default)]
pub(super) struct Watcher {
    next: Option<Instant>,
    absent: Option<Instant>,
    toast: Option<Toast>,
    stack: ToastStack,
    recent: Vec<(Instant, Event)>,
    dialogue: Option<Signature>,
    visible: Option<Event>,
}

impl Watcher {
    /// Between independent casts only sample whether the previous toast is
    /// still visible. No OCR or event emission during the bite wait.
    pub(super) fn between_casts(&mut self, bgr: &[u8]) {
        if bgr.len() == 1280 * 720 * 3
            && (self.toast.is_some() || self.visible.is_some() || !self.stack.is_empty())
            && Toast::detect(bgr.as_chunks::<3>().0).is_none()
        {
            *self = Self::default();
        }
    }

    pub(super) fn observe(&mut self, frame: &Frame<'_>, dialogue: bool) -> Vec<Event> {
        if (frame.width(), frame.height()) != (1280, 720) {
            return vec![];
        }
        self.sample(frame.bgr(), dialogue, Instant::now(), |roi| frame.ocr(roi))
    }

    fn sample(
        &mut self,
        bgr: &[u8],
        dialogue: bool,
        now: Instant,
        mut read: impl FnMut([i32; 4]) -> Option<Vec<TextHit>>,
    ) -> Vec<Event> {
        if self.next.is_some_and(|at| now < at) || bgr.len() != 1280 * 720 * 3 {
            return vec![];
        }
        self.next = Some(now + Duration::from_millis(180));
        self.recent
            .retain(|(at, _)| now.saturating_duration_since(*at) <= RECENT_CATCH_WINDOW);
        let pixels = bgr.as_chunks::<3>().0;
        let mut events = Vec::new();
        if let Some(toast) = Toast::detect(pixels) {
            self.absent = None;
            if !self.toast.as_ref().is_some_and(|prev| prev.same(&toast)) {
                if let Some(hits) = read(screen::STACK) {
                    let rows = toast.rows(&hits);
                    // A failed OCR read must not erase a previously counted stack.
                    if rows[1].is_some() {
                        self.accept(rows, now, &mut events);
                        self.toast = Some(toast);
                    }
                }
            }
        } else {
            self.toast = None;
            if now - *self.absent.get_or_insert(now) >= TOAST_RESET_GRACE {
                self.stack.clear();
            }
        }
        if let Some(signature) = dialogue.then(|| screen::bubble(pixels)).flatten() {
            if !self
                .dialogue
                .as_ref()
                .is_some_and(|last| signature.same(last))
            {
                if let Some(hits) = read(screen::DIALOGUE) {
                    let has_text = hits.iter().any(|h| h.score >= 0.65 && !h.text.is_empty());
                    if let Some(event) = screen::dialogue(&hits) {
                        self.annotate(event, now, &mut events);
                    }
                    if has_text {
                        self.dialogue = Some(signature);
                    }
                }
            }
        } else {
            self.dialogue = None;
            self.visible = None;
        }
        events
    }

    fn accept(&mut self, rows: [Option<Row>; 2], now: Instant, events: &mut Vec<Event>) {
        // A second copy at the bottom of a two-row stack is a new catch,
        // while an item sliding from bottom to top remains the same catch.
        for (slot, row) in rows.iter().enumerate() {
            let Some(row) = row else { continue };
            let Some(event) = &row.event else { continue };
            if self.stack.consume(&row.key) {
                let switched = slot == 1 && self.stack.switched(&row.key);
                if !switched
                    || self.recent.iter().any(|(t, e)| {
                        e.catch.name == event.catch.name && now - *t < BOTTOM_REEMIT_GUARD
                    })
                {
                    continue;
                }
            }
            self.recent.push((now, event.clone()));
            events.push(event.clone());
        }
        let bottom = rows[1].as_ref().map(|r| r.key.clone()).unwrap_or_default();
        self.stack
            .replace(rows.iter().flatten().map(|r| r.key.as_str()), bottom);
    }

    fn annotate(&mut self, mut event: Event, now: Instant, events: &mut Vec<Event>) {
        if self.visible.as_ref() == Some(&event) {
            return;
        }
        self.visible = Some(event.clone());
        if let Some((_, recent)) = self
            .recent
            .iter_mut()
            .rev()
            .find(|(_, e)| e.kind == event.kind && e.catch.name == event.catch.name)
        {
            let old = &mut recent.catch;
            let mut marks = CatchMarks {
                radiant: old.radiant,
                is_new: old.is_new,
            };
            let Some(extra) = marks.upgrade(CatchMarks {
                radiant: event.catch.radiant,
                is_new: event.catch.is_new,
            }) else {
                return;
            };
            old.radiant = marks.radiant;
            old.is_new = marks.is_new;
            event.catch.radiant = extra.radiant;
            event.catch.is_new = extra.is_new;
            event.upgrade = true;
        } else {
            self.recent.push((now, event.clone()));
        }
        events.push(event);
    }
}

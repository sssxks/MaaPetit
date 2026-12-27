mod choice;
mod detect;
mod signature;

use super::super::{
    input::Session,
    key::{self, Binding},
    viewport::Display,
    vision::Frame,
    zh,
};
use choice::{Policy, Selection};
pub(in crate::actions) use detect::{Detector, State};
use maa_framework::context::Context;
use signature::Line;
use std::{
    path::Path,
    time::{Duration, Instant},
};

struct Controls {
    skip: Binding,
    choices: Policy,
}

/// Used only after a confirmed catch. This path has no menu selection policy.
pub(in crate::actions) struct LandingDialogue {
    detector: Detector,
    skip: Binding,
    last: Option<(Line, Instant)>,
}

impl LandingDialogue {
    pub(in crate::actions) fn visible(&mut self, frame: &Frame<'_>) -> bool {
        self.detector.observe(frame.bgr().as_chunks::<3>().0) != State::None
    }

    pub(in crate::actions) fn new(context: &Context) -> Result<Self, &'static str> {
        Ok(Self {
            detector: Detector::load(Path::new("resource/image")).ok_or("无法读取对话模板。")?,
            skip: key::resolve(context, "skip").ok_or("对话推进键配置无效。")?,
            last: None,
        })
    }

    pub(in crate::actions) fn tick(
        &mut self,
        session: &Session<'_>,
        frame: &Frame<'_>,
        display: &Display,
    ) -> Result<bool, &'static str> {
        if (frame.width(), frame.height()) != (1280, 720) {
            return Ok(false);
        }
        let Some(line) = self.detector.advance_line(frame.bgr().as_chunks::<3>().0) else {
            return Ok(false);
        };
        if self.last.as_ref().is_some_and(|(previous, at)| {
            at.elapsed() < Duration::from_millis(650)
                || (at.elapsed() < Duration::from_secs(6) && previous.same(&line))
        }) {
            return Ok(false);
        }
        let fresh = display.capture(session).ok_or("鱼获对话截图失败。")?;
        if (fresh.width(), fresh.height()) != (1280, 720)
            || !self
                .detector
                .advance_line(fresh.bgr().as_chunks::<3>().0)
                .is_some_and(|current| current.same(&line))
        {
            return Ok(false);
        }
        if !session.press(self.skip, Duration::ZERO) {
            return Err("无法发送鱼获对话推进键。");
        }
        self.last = Some((line, Instant::now()));
        Ok(true)
    }
}

pub(super) struct Dialogue {
    detector: Detector,
    controls: Option<Controls>,
    history: History,
}

#[derive(Default)]
struct History {
    seen: Option<Instant>,
    next: Option<Instant>,
    exiting: bool,
    typing: Option<Line>,
    last: Option<(Line, Instant)>,
    selection: Selection,
}

impl History {
    fn active(&mut self, state: State, now: Instant) -> bool {
        if state == State::None {
            let Some(seen) = self.seen else { return false };
            let elapsed = now.duration_since(seen);
            if elapsed >= Duration::from_millis(350) {
                *self = Self {
                    seen: Some(seen),
                    ..Self::default()
                };
            }
            return elapsed < Duration::from_millis(550);
        }
        self.seen = Some(now);
        if state != State::Choice {
            self.selection = Selection::default();
        }
        match state {
            State::Exiting => self.exiting = true,
            State::Waiting | State::Choice | State::Advance => self.exiting = false,
            _ => {}
        }
        true
    }

    fn should_press(&self, state: State, line: &Line, now: Instant) -> bool {
        let last = self.last.as_ref().filter(|(old, _)| old.same(line));
        match state {
            State::Typing => {
                !self.exiting
                    && last.is_none()
                    && !self.typing.as_ref().is_some_and(|old| old.same(line))
            }
            State::Advance => {
                last.is_none_or(|(_, t)| now.duration_since(*t) >= Duration::from_millis(450))
            }
            _ => false,
        }
    }
}

impl Dialogue {
    pub(super) fn new(context: &Context, enabled: bool) -> Result<Self, &'static str> {
        let controls = if enabled {
            Some(Controls {
                skip: key::resolve(context, "skip").ok_or("对话推进键配置无效。")?,
                choices: Policy::new(
                    key::settings(context, "MaaPetit_Assist_DialogueChoice")
                        .ok_or("对话选项配置无效。")?,
                ),
            })
        } else {
            None
        };
        Ok(Self {
            detector: Detector::load(Path::new("resource/image")).ok_or("无法读取对话模板。")?,
            controls,
            history: History::default(),
        })
    }

    pub(super) fn reset(&mut self) {
        self.history = History::default();
    }

    /// Even manual dialogue owns the input until the closing animation clears.
    pub(super) fn tick(
        &mut self,
        session: &Session<'_>,
        frame: &Frame<'_>,
    ) -> Result<bool, &'static str> {
        let pixels = frame.bgr().as_chunks::<3>().0;
        let state = self.detector.observe(pixels);
        let now = Instant::now();
        let h = &mut self.history;
        if !h.active(state, now) {
            return Ok(false);
        }
        let Some(controls) = &self.controls else {
            return Ok(true);
        };
        if matches!(state, State::None | State::Exiting) || h.next.is_some_and(|t| now < t) {
            return Ok(true);
        }
        let line = Line::read(pixels);
        if state == State::Waiting {
            h.last = Some((line, now));
            return Ok(true);
        }

        let delay = if state == State::Choice {
            h.last = Some((line, now));
            let Some(sig) = h
                .selection
                .candidate(&controls.choices, frame, &self.detector.options)
            else {
                return Ok(true);
            };
            // OCR can outlive the menu. Revalidate the frame before using its coordinates.
            let Some(fresh) = session.capture() else {
                return Ok(true);
            };
            if (fresh.width(), fresh.height()) != (1280, 720)
                || self.detector.observe(fresh.bgr().as_chunks::<3>().0) != State::Choice
            {
                return Ok(true);
            }
            let Some((x, y)) = h.selection.confirm(&fresh, &self.detector.options, &sig) else {
                return Ok(true);
            };
            if !session.click(x, y) {
                return Err("无法点击对话选项。");
            }
            h.selection.clicked(sig);
            160
        } else {
            if !h.should_press(state, &line, now) {
                return Ok(true);
            }
            if !session.press(controls.skip, Duration::ZERO) {
                return Err("无法发送对话推进键。");
            }
            if state == State::Typing {
                h.typing = Some(line);
                120
            } else {
                h.typing = None;
                h.last = Some((line, Instant::now()));
                140
            }
        };
        h.next = Some(Instant::now() + Duration::from_millis(delay));
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn suppress_exit_animation_and_held_dialogue() {
        let mut h = History::default();
        let now = Instant::now();
        let p = vec![[212, 234, 236]; 1280 * 720];
        let line = Line::read(&p);
        assert!(!h.active(State::None, now));
        assert!(h.active(State::Typing, now));
        assert!(h.should_press(State::Typing, &line, now));
        h.typing = Some(Line::read(&p));
        assert!(!h.should_press(State::Typing, &line, now));
        h.typing = None;
        assert!(h.active(State::Exiting, now));
        assert!(h.active(State::Typing, now));
        assert!(!h.should_press(State::Typing, &line, now));
        assert!(h.active(State::None, now + Duration::from_millis(400)));
        assert!(!h.active(State::None, now + Duration::from_millis(551)));
        assert!(h.should_press(State::Typing, &line, now));
        h.last = Some((Line::read(&p), now));
        assert!(!h.should_press(State::Advance, &line, now));
        assert!(h.should_press(State::Advance, &line, now + Duration::from_millis(451)));
    }
}

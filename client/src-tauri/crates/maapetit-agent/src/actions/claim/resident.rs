//! Passive, single-input assistance for pages opened by the player.
use super::{
    center, changed, encyclopedia as folio, footprints as book, markers::badges, zh, Frame, Point,
    Result, Roi, Screen, Session, Ui,
};
use std::time::{Duration, Instant};

const HEADER: Roi = [20, 10, 430, 80];

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Cards,
    Orbit,
    Value,
    Category,
}

#[derive(Clone, Copy)]
struct Target(Page, Point);
impl Target {
    fn near(self, other: Self) -> bool {
        self.0 == other.0
            && self.1 .0.abs_diff(other.1 .0) <= 16
            && self.1 .1.abs_diff(other.1 .1) <= 16
    }
}

pub(in crate::actions) struct Resident {
    footprints: bool,
    encyclopedia: bool,
    next: Option<Instant>,
    candidate: Option<Target>,
    tried: Vec<Target>,
    popup_until: Option<Instant>,
    absent: bool,
}

impl Resident {
    pub(in crate::actions) fn new(footprints: bool, encyclopedia: bool) -> Self {
        Self {
            footprints,
            encyclopedia,
            next: None,
            candidate: None,
            tried: Vec::new(),
            popup_until: None,
            absent: false,
        }
    }

    pub(in crate::actions) fn tick(
        &mut self,
        session: &Session<'_>,
        frame: &Frame<'_>,
    ) -> Result<bool> {
        self.update(session, frame, Instant::now())
    }

    fn identify(&self, frame: &impl Screen) -> Result<Option<Page>> {
        // Only this narrow crop is read on unrelated game screens.
        let hits = frame.read(HEADER)?;
        let labels: Vec<_> = hits
            .iter()
            .filter(|hit| hit.score >= 0.82)
            .map(|hit| zh::normalize(hit.text.trim()))
            .collect();
        let has = |words: &[&str]| labels.iter().any(|label| words.contains(&label.as_str()));
        if self.footprints
            && (has(&["足迹手册", "络米足迹", "ルミートレイル", "トレイル手帳"])
                || (has(&["常驻", "常设", "恒常"]) && has(&["每日", "デイリー", "毎日"])))
        {
            let daily = frame.contains([20, 175, 920, 115], &["每日足迹行为", "今日已走过星球"])?;
            return Ok(Some(if daily { Page::Orbit } else { Page::Cards }));
        }
        if self.encyclopedia {
            if has(&["万象收藏值", "万象フォリオ値"])
                || (has(&["万象收藏", "万象フォリオ"])
                    && has(&["收藏值", "収集値", "フォリオ値", "コレクション値"]))
            {
                return Ok(Some(Page::Value));
            }
            if has(&[
                "生物", "植物", "杂物", "家具", "服饰", "菜肴", "雑貨", "衣装", "料理",
            ]) && (folio::expanded(frame)
                || frame.contains(folio::CAPSULE, &["收集度", "収集度"])?)
            {
                return Ok(Some(Page::Category));
            }
        }
        Ok(None)
    }

    fn target(&self, page: Page, frame: &impl Screen) -> Result<Option<Target>> {
        let fresh = |point: &Point| !self.tried.iter().any(|t| t.near(Target(page, *point)));
        if page != Page::Orbit {
            let (roi, labels) = if page == Page::Cards {
                (book::CARDS, book::CARD_LABELS)
            } else {
                (folio::CLAIM, folio::REWARDS)
            };
            let hits = frame.read(roi)?;
            if hits.iter().any(|hit| {
                matches!(
                    zh::normalize(hit.text.trim()).as_str(),
                    "确认" | "确定" | "购买" | "取消" | "使用" | "兑换"
                )
            }) {
                return Ok(None);
            }
            if let Some(point) = hits
                .iter()
                .filter(|hit| {
                    hit.score >= 0.85 && labels.contains(&zh::normalize(hit.text.trim()).as_str())
                })
                .map(|hit| center(hit.rect))
                .find(fresh)
            {
                return Ok(Some(Target(page, point)));
            }
        }
        let point = match page {
            Page::Cards => None,
            Page::Orbit => badges(frame, book::DAILY_REWARD, 0.78)
                .into_iter()
                .map(book::orbit_target)
                .find(fresh),
            Page::Value => folio::value_targets(frame).find(fresh),
            Page::Category => {
                let milestone = if folio::expanded(frame) {
                    folio::milestones(frame).into_iter().find(fresh)
                } else {
                    None
                };
                milestone
                    .or_else(|| folio::groups(frame).into_iter().find(fresh))
                    .or_else(|| folio::group_chests(frame).into_iter().find(fresh))
            }
        };
        Ok(point.map(|point| Target(page, point)))
    }

    fn update(&mut self, ui: &impl Ui, frame: &impl Screen, now: Instant) -> Result<bool> {
        if !(self.footprints || self.encyclopedia) || self.next.is_some_and(|at| now < at) {
            return Ok(false);
        }
        self.next = Some(now + Duration::from_secs(2));
        let previous = self.candidate.take();
        let waiting = self.popup_until.is_some_and(|until| now <= until);
        if waiting && frame.reward_prompt()? {
            // Both cues are required before dismissing our own reward overlay.
            if frame.reward_title()? && ui.capture()?.reward_prompt()? {
                self.popup_until = None;
                self.next = Some(now + Duration::from_millis(850));
                ui.click((640, 675), 0)?;
                return Ok(true);
            }
            return Ok(false);
        }
        let Some(page) = self.identify(frame)? else {
            // A single missed header (e.g. a fading modal) cannot re-arm a click.
            if !waiting && self.absent {
                self.tried.clear();
            }
            self.absent = !waiting;
            return Ok(false);
        };
        self.absent = false;
        let popup = if waiting {
            frame.reward_title()?
        } else {
            frame.reward_popup()?
        };
        if self.tried.len() >= 48 || popup {
            return Ok(false);
        }
        let Some(target) = self.target(page, frame)? else {
            return Ok(false);
        };
        if !previous.is_some_and(|p| p.near(target)) {
            self.candidate = Some(target);
            self.next = Some(now + Duration::from_millis(300));
            return Ok(false);
        }
        // OCR can outlive a manual page change. Compare header and target with
        // a fresh capture just before posting the single foreground click.
        let (x, y) = target.1;
        let fresh = ui.capture()?;
        if changed(frame, &fresh, HEADER)
            || changed(
                frame,
                &fresh,
                [(x - 48).clamp(0, 1184), (y - 34).clamp(0, 652), 96, 68],
            )
        {
            return Ok(false);
        }
        self.tried.push(target);
        self.next = Some(now + Duration::from_millis(850));
        self.popup_until = Some(now + Duration::from_secs(4));
        ui.click(target.1, 0)?;
        Ok(true)
    }
}

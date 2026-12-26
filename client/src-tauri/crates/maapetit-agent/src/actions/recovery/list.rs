use super::{
    cards::{banner, selected, shift, visitors, Page, PITCH},
    center,
    friends::TAB,
    unique, Host, Result, Task, TextHit, Ui,
};

const UNCONFIRMED: &str = "无法确认下一个可见好友，停止本次操作。";

impl<H: Host> Task<'_, H> {
    fn page(&self, entering: bool) -> Result<Page> {
        let mut visitor_frames = 0;
        let mut retries = 0;
        let polls = if entering { 8 } else { 1 };
        for poll in 0..polls {
            if poll > 0 {
                self.wait(250)?;
            }
            let frame = self.capture()?;
            let Some(tab) = unique(&self.labels(&frame, TAB)?, "星空好友", TAB) else {
                visitor_frames = 0;
                continue;
            };
            if visitors(&frame) {
                visitor_frames += 1;
                if visitor_frames == 2 && retries < 2 && poll + 1 < polls {
                    self.log("仍在「星空过客」，重试切换「星空好友」。");
                    self.click(tab, 650)?;
                    retries += 1;
                    visitor_frames = 0;
                }
                continue;
            }
            visitor_frames = 0;
            let mut hits = self.labels(&frame, [115, 96, 246, 548])?;
            hits.retain(|h| !h.text.contains("好友申请"));
            if hits.iter().any(|h| !banner(h)) {
                return Ok(hits);
            }
        }
        Ok(Vec::new())
    }

    fn scroll(&self, before: &[TextHit], rewind: bool) -> Result<(Page, i32)> {
        let error = if rewind {
            "无法确认好友列表回顶，未发送拜访请求。"
        } else {
            "滚动失败或无法确认好友列表位置，停止拜访。"
        };
        if before.is_empty() {
            return Err(error);
        }
        let (start, end) = if rewind {
            (220, 220 + 3 * PITCH)
        } else {
            (550, 550 - 3 * PITCH)
        };
        self.check()?;
        self.host.drag(start, end, self.deadline)?;
        self.wait(350)?;
        let mut previous: Option<i32> = None;
        for attempt in 0..4 {
            if attempt > 0 {
                self.wait(180)?;
            }
            let after = self.page(false)?;
            let measured = if rewind {
                shift(&after, before)
            } else {
                shift(before, &after)
            };
            if let (Some(old), Some(new)) = (previous, measured) {
                if (old - new).abs() <= 4 {
                    return Ok((after, new));
                }
            }
            previous = measured;
        }
        Err(error)
    }

    pub(super) fn rewind(&self) -> Result<i32> {
        let mut still = false;
        for i in 0..120 {
            let before = self.page(i == 0)?;
            if before.is_empty() {
                return Err("未确认切到「星空好友」或未读到好友卡片，未发送拜访请求。");
            }
            if i == 0 {
                self.log("正在将好友列表滚回顶部。");
            }
            let (after, delta) = self.scroll(&before, true)?;
            if still && delta == 0 {
                if before.iter().chain(&after).any(banner) {
                    self.log("检测到挚友置顶提示，从提示下方的第一张好友卡片开始。");
                    return Ok(185);
                }
                return Ok(135);
            }
            still = delta == 0;
        }
        Err("达到回顶滚动上限，未发送拜访请求。")
    }

    pub(super) fn advance(&self, page: Option<&[TextHit]>) -> Result<(Page, i32)> {
        let before = self.page(false)?;
        if page.is_some_and(|old| shift(old, &before) != Some(0)) {
            return Err("好友列表位置已变化，停止拜访。");
        }
        let result = self.scroll(&before, false)?;
        if result.1 == 0 {
            return Err("已尝试所有可见好友，列表已到底或未滚动。");
        }
        Ok(result)
    }

    fn click_card(&self, y: i32, page: Option<&[TextHit]>) -> Result {
        let frame = self.capture()?;
        if unique(&self.labels(&frame, TAB)?, "星空好友", TAB).is_none() || visitors(&frame) {
            return Err(UNCONFIRMED);
        }
        let mut row = self.labels(&frame, [115, y - 39, 246, 78])?;
        row.retain(|h| !banner(h));
        if row.is_empty() || row.iter().any(|h| h.text.contains("好友申请")) {
            return Err(UNCONFIRMED);
        }
        if let Some(expected) = page {
            let agrees = expected
                .iter()
                .any(|h| (center(h.rect).1 - y).abs() < 39 && row.iter().any(|r| r.text == h.text));
            if !agrees {
                let fresh = self.page(false)?;
                if shift(expected, &fresh) != Some(0)
                    || !fresh.iter().any(|h| (center(h.rect).1 - y).abs() <= 33)
                {
                    return Err(UNCONFIRMED);
                }
            }
        }
        self.click((200, y), 650)
    }

    pub(super) fn selection(&self) -> Result<Option<i32>> {
        let y = selected(&self.capture()?);
        self.check()?;
        Ok(y)
    }

    pub(super) fn select(&self, y: i32, page: Option<&[TextHit]>) -> Result<i32> {
        if !(112..=611).contains(&y) {
            return Err(UNCONFIRMED);
        }
        for _ in 0..2 {
            self.click_card(y, page)?;
            for poll in 0..3 {
                if poll > 0 {
                    self.wait(150)?;
                }
                if let Some(actual) = self.selection()?.filter(|p| (p - y).abs() <= 39) {
                    return Ok(actual);
                }
            }
        }
        Err(UNCONFIRMED)
    }
}

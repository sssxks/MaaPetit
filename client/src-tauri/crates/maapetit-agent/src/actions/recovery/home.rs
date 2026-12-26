use super::{unique, Command, Duration, Host, Result, Roi, Task, TextHit, Ui};

const DIALOG: Roi = [388, 180, 504, 310];
const CONFIRM: Roi = [645, 420, 215, 60];

fn question(hits: &[TextHit]) -> bool {
    hits.iter()
        .any(|h| h.text.trim_end_matches(['?', '？']) == "确认回家吗")
}

impl<H: Host> Task<'_, H> {
    pub(super) fn home(&self) -> Result {
        let until = self.host.now() + Duration::from_secs(20);
        loop {
            let frame = self.capture()?;
            if let Some(point) = self.host.door(&frame) {
                self.perform(Command::AltClick(point), 650)
                    .map_err(|_| "未能点击「回家」。")?;
                break;
            }
            self.poll(until, 350, "等待「回家」超时，未执行点击。")?;
        }
        let until = self.host.now() + Duration::from_secs(8);
        loop {
            let hits = self.labels(&self.capture()?, DIALOG)?;
            if question(&hits) {
                if let Some(point) = unique(&hits, "确认", CONFIRM) {
                    self.click(point, 650)
                        .map_err(|_| "未能点击「确认回家」。")?;
                    break;
                }
            }
            self.poll(until, 350, "等待「确认回家」超时，未执行点击。")?;
        }
        self.log("已点击确认回家，等待加载完成。");
        self.loaded()
    }

    fn loaded(&self) -> Result {
        const TIMEOUT: &str = "未确认回家加载完成，停止任务。";
        let until = self.host.now() + Duration::from_secs(30);
        let mut last = "";
        let mut since = None;
        while self.host.now() < until {
            let frame = self.capture()?;
            let blocked = if !self.host.main(&frame)? {
                Some("等待主界面文字或图标。")
            } else if question(&self.labels(&frame, DIALOG)?) {
                Some("仍有回家确认框。")
            } else if self.host.door(&frame).is_some() {
                Some("仍有回家入口。")
            } else {
                None
            };
            self.check()?;
            let reason = blocked.unwrap_or("主界面文字已识别。");
            if last != reason {
                self.log(reason);
                last = reason;
            }
            let now = self.host.now();
            if now >= until {
                break;
            }
            if blocked.is_some() {
                since = None;
            } else if let Some(first) = since {
                if now.duration_since(first) >= Duration::from_secs(1) {
                    self.log("回家后的主界面已稳定。");
                    return Ok(());
                }
            } else {
                since = Some(now);
            }
            self.poll(until, 350, TIMEOUT)?;
        }
        Err(TIMEOUT)
    }
}

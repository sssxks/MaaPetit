use super::{
    cards::PITCH, inside, unique, visit, Command, Duration, Host, Point, Result, Roi, Task,
    TextHit, Ui,
};

pub(super) const TAB: Roi = [227, 10, 216, 69];
const GRID: Roi = [118, 169, 367, 397];
const FULL: Roi = [0, 0, 1280, 720];
const VISITS: usize = 30;

fn phone(hits: &[TextHit]) -> Option<Option<Point>> {
    let anchors = [
        "奇物商城",
        "星海唤舟",
        "活动中心",
        "络米足迹",
        "星湾",
        "问田",
        "星订单",
        "备忘录",
        "小街角",
    ];
    let mut matches = anchors
        .iter()
        .filter(|&&name| hits.iter().any(|h| h.text == name && inside(h, GRID)));
    matches.nth(1)?;
    Some(
        unique(hits, "友呼", GRID)
            .map(|(x, y)| (x, y - 48))
            .filter(|&(_, y)| y >= GRID[1]),
    )
}

// Only these complete toasts permit sending another request. Star codes also
// recognize shorter phrases that may occur in names on a visible friend list.
fn rejection(text: &str) -> Option<&'static str> {
    if text.contains("该星球正在建设中暂时无法拜访") {
        Some("星球正在建设中")
    } else if text.match_indices("目标星球主人").any(|(i, prefix)| {
        text[i + prefix.len()..]
            .split_once("正忙没有回应拜访请求")
            .is_some_and(|(name, _)| name.chars().count() <= 40)
    }) {
        Some("目标星球主人正忙，没有回应拜访请求")
    } else if text.contains("对方已关闭访问权限") {
        Some("对方已关闭访问权限")
    } else if text.contains("联机玩家客户端版本不一致无法进行多人游戏") {
        Some("联机玩家客户端版本不一致")
    } else {
        None
    }
}

fn status(hits: &[TextHit]) -> String {
    hits.iter()
        .flat_map(|h| h.text.chars())
        .filter(|c| c.is_alphanumeric())
        .collect()
}

impl<H: Host> Task<'_, H> {
    fn open(&self) -> Result {
        let frame = self.capture()?;
        let hits = self.labels(&frame, [118, 10, 367, 556])?;
        if hits.iter().any(|h| h.text == "星空好友" && inside(h, TAB)) {
            self.log("友呼已打开，直接继续。");
            return Ok(());
        }
        let mut grid = phone(&hits);
        if grid.is_none() {
            if !self.host.main(&frame)? {
                return Err("未确认当前界面可打开手机，未按 Esc。");
            }
            self.perform(Command::Key(27), 650)
                .map_err(|_| "未能按 Esc 打开手机菜单。")?;
        }
        for attempt in 0..6 {
            if attempt > 0 {
                self.wait(400)?;
            }
            if attempt > 0 || grid.is_none() {
                grid = phone(&self.labels(&self.capture()?, GRID)?);
            }
            if let Some(Some(point)) = grid {
                self.click(point, 650).map_err(|_| "点击友呼图标失败。")?;
                self.log("已点击手机菜单中的友呼图标。");
                return Ok(());
            }
        }
        Err("未能确认手机菜单中的唯一友呼入口，未执行点击。")
    }

    fn click_label(&self, label: &str, roi: Roi, delay: u64) -> Result {
        for attempt in 0..6 {
            if attempt > 0 {
                self.wait(400)?;
            }
            if let Some(p) = unique(&self.labels(&self.capture()?, roi)?, label, roi) {
                self.click(p, delay)?;
                self.log(&format!("已点击「{label}」。"));
                return Ok(());
            }
        }
        Err(match label {
            "星空好友" => "未识别到唯一的「星空好友」，停止本次操作。",
            "互动" => "未识别到唯一的「互动」，停止本次操作。",
            _ => "未识别到唯一的「拜访星球」，停止本次操作。",
        })
    }

    fn response(&self) -> Result<Option<&'static str>> {
        let until = self.host.now() + Duration::from_secs(90);
        let mut pending = false;
        loop {
            let hits = self.labels(&self.capture()?, FULL)?;
            let text = status(&hits);
            if let Some(reason) = rejection(&text) {
                return Ok(Some(reason));
            }
            if visit::skip(&hits) {
                return Ok(None);
            }
            if !pending && text.contains("访问请求已发出") {
                pending = true;
                self.log("访问请求已发出，正在等待回应或到达提示。");
            }
            self.poll(
                until,
                300,
                "等待拜访结果超时，未确认到达，不重复发送拜访请求。",
            )?;
        }
    }

    fn clear_toast(&self) -> Result {
        for _ in 0..14 {
            self.wait(300)?;
            if rejection(&status(&self.labels(&self.capture()?, FULL)?)).is_none() {
                return Ok(());
            }
        }
        Err("拜访失败提示持续未消失，停止本次操作。")
    }

    pub(super) fn friends(&self) -> Result {
        self.open()?;
        self.click_label("星空好友", TAB, 650)?;
        let mut next = self.rewind()?;
        let mut page = None;
        let mut scrolls = 0;
        for index in 1..=VISITS {
            while next > 611 {
                if scrolls >= 120 {
                    return Err("已达到好友列表滚动上限，停止拜访。");
                }
                let (after, shift) = self.advance(page.as_deref())?;
                page = Some(after);
                next -= shift;
                scrolls += 1;
                if let Some(y) = self.selection()? {
                    if (y + PITCH - next).abs() > 32 {
                        return Err("选中位置与滚动距离不符，停止拜访。");
                    }
                    next = y + PITCH;
                }
                self.log(&format!(
                    "好友列表第 {scrolls} 次下翻，实测移动 {shift}px。"
                ));
            }
            let selected = self.select(next, page.as_deref())?;
            self.log(&format!("已确认选中第 {index} 位好友，尝试拜访。"));
            self.click_label("互动", [1035, 628, 223, 67], 650)?;
            self.click_label("拜访星球", [1015, 280, 260, 340], 0)?;
            let Some(reason) = self.response()? else {
                self.perform(Command::Key(27), 650)
                    .map_err(|_| "已确认拜访成功，但按 Esc 跳过失败。")?;
                self.log("已确认拜访成功，已按 Esc 跳过。");
                return Ok(());
            };
            self.log(&format!("拜访失败（{reason}）。"));
            if index == VISITS {
                break;
            }
            self.clear_toast()?;
            next = selected + PITCH;
        }
        Err("已达到好友拜访次数上限，停止拜访。")
    }
}

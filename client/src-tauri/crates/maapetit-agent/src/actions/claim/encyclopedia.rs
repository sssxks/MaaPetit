use super::{
    back, changed, colors, finish,
    markers::{badges, chests},
    open_phone, Command, Point, Result, Roi, Screen, Ui, APPS,
};

const TITLES: &[&str] = &["万象收藏", "万象フォリオ"];
const HEADER: Roi = [20, 15, 220, 75];
pub(super) const CAPSULE: Roi = [50, 605, 315, 95];
const CONTENT: Roi = [60, 82, 1165, 526];
pub(super) const CLAIM: Roi = [100, 90, 1080, 600];
pub(super) const REWARDS: &[&str] = &[
    "一键领取",
    "领取奖励",
    "全部领取",
    "领取全部",
    "领取",
    "受け取る",
    "一括受取",
    "受取",
    "報酬を受け取る",
];

#[derive(Copy, Clone, Debug, PartialEq)]
enum Page {
    Desk,
    Value,
    Category,
}

pub(super) fn expanded(frame: &impl Screen) -> bool {
    // The expanded milestone bar paints a continuous dark brown track.
    colors(frame, [500, 640, 520, 48])
        .filter(|&[_, _, v]| v < 95)
        .take(13728)
        .count()
        == 13728
}

fn identify(frame: &impl Screen) -> Result<Option<Page>> {
    if frame.contains(HEADER, TITLES)? {
        return Ok(Some(
            if frame.contains(
                HEADER,
                &["收藏值", "収集値", "フォリオ値", "コレクション値"],
            )? {
                Page::Value
            } else {
                Page::Desk
            },
        ));
    }
    if frame.contains(
        [70, 15, 220, 75],
        &[
            "生物", "植物", "杂物", "家具", "服饰", "菜肴", "雑貨", "衣装", "料理",
        ],
    )? && (expanded(frame) || frame.contains(CAPSULE, &["收集度", "収集度"])?)
    {
        return Ok(Some(Page::Category));
    }
    Ok(None)
}

pub(super) fn claim(ui: &impl Ui) -> Result {
    let initial = identify(&ui.capture()?)?;
    match initial {
        Some(Page::Desk) => {}
        Some(Page::Value) => value(ui)?,
        Some(Page::Category) => category(ui)?,
        None => {
            open_phone(ui)?;
            let icon = ui
                .capture()?
                .find(APPS, TITLES)?
                .ok_or("手机上未找到万象收藏")?;
            ui.click(icon, 1000)?;
        }
    }
    let mut visited = Vec::new();
    for _ in 0..8 {
        let frame = wait_for(ui, Page::Desk)?;
        let target = badges(&frame, [10, 80, 1250, 620], 0.76)
            .into_iter()
            .filter_map(desk_target)
            .find(|p| !visited.contains(p));
        let Some(point) = target else {
            return finish(ui);
        };
        visited.push(point);
        ui.click(point, 950)?;
        if point == VALUE_BUTTON {
            value(ui)?;
        } else {
            category(ui)?;
        }
    }
    Err("万象收藏分类未处理完")
}

// Badge coordinates sit on the corner of the parent button. Ignore markers
// that cannot be associated with a known button on the desk.
const VALUE_BUTTON: Point = (147, 655);
fn desk_target((x, y): Point) -> Option<Point> {
    [
        (584, 238),
        (1014, 244),
        (258, 478),
        (872, 399),
        (598, 535),
        (995, 577),
        VALUE_BUTTON,
    ]
    .into_iter()
    .filter(|&(a, b)| a <= x + 18 && b >= y - 18 && (a - x).pow(2) + (b - y).pow(2) <= 150 * 150)
    .min_by_key(|&(a, b)| (a - x).pow(2) + (b - y).pow(2))
}

fn wait_for<U: Ui>(ui: &U, expected: Page) -> Result<U::Screen<'_>> {
    for _ in 0..12 {
        let frame = ui.capture()?;
        if frame.reward_popup()? {
            ui.click((640, 675), 650)?;
        } else if identify(&frame)? == Some(expected) {
            return Ok(frame);
        } else {
            ui.perform(Command::Wait, 300)?;
        }
    }
    Err("未能确认万象收藏页面")
}

pub(super) fn value_targets(frame: &impl Screen) -> impl Iterator<Item = Point> {
    badges(frame, [80, 90, 1120, 600], 0.76)
        .into_iter()
        .map(|(x, y)| (x - 24, (y + 20).min(685)))
}

fn value(ui: &impl Ui) -> Result {
    let mut quiet = 0;
    let mut last = None;
    for _ in 0..28 {
        let frame = ui.capture()?;
        if frame.reward_popup()? {
            ui.click((640, 675), 650)?;
            continue;
        }
        match identify(&frame)? {
            Some(Page::Value) => {}
            Some(Page::Desk) => return Ok(()),
            Some(Page::Category) => return Err("收藏值页面意外切换"),
            None => {
                // Confirm a record tally only when the overlay itself identifies it.
                let tally = frame.contains([260, 180, 760, 260], &["万象记录", "稀有记录"])?
                    || frame.contains([500, 350, 380, 260], &["总计收藏值"])?;
                if !tally {
                    ui.perform(Command::Wait, 350)?;
                    continue;
                }
                let confirm = frame.find([860, 610, 360, 100], &["确认", "确定"])?;
                let skip = frame.find([1080, 0, 200, 90], &["跳过", "Skip", "スキップ"])?;
                ui.click(confirm.or(skip).unwrap_or((640, 660)), 900)?;
                continue;
            }
        }
        let target = frame
            .find(CLAIM, REWARDS)?
            .or_else(|| value_targets(&frame).next());
        if let Some(point) = target {
            if last == Some(point) {
                return Err("收藏值奖励未响应");
            }
            last = Some(point);
            ui.click(point, 750)?;
            quiet = 0;
        } else if quiet < 2 {
            quiet += 1;
            ui.perform(Command::Wait, 350)?;
        } else {
            return back(ui, &frame);
        }
    }
    Err("收藏值结算未完成")
}

fn selected(frame: &impl Screen, x: i32) -> bool {
    colors(frame, [x - 14, 45, 28, 18])
        .filter(|&[h, s, v]| (15..=32).contains(&h) && s >= 100 && v >= 180)
        .take(91)
        .count()
        == 91
}

#[derive(Default)]
struct Tab {
    tried: Vec<Point>,
    opened_bar: bool,
    scrolls: usize,
}

pub(super) fn milestones(frame: &impl Screen) -> Vec<Point> {
    badges(frame, [280, 608, 940, 98], 0.76)
        .into_iter()
        .map(|(x, y)| (x - 24, (y + 20).min(690)))
        .collect()
}

pub(super) fn groups(frame: &impl Screen) -> Vec<Point> {
    badges(frame, CONTENT, 0.76)
        .into_iter()
        .map(|(x, y)| ((x - 16).max(70), (y + 16).min(605)))
        .collect()
}

pub(super) fn group_chests(frame: &impl Screen) -> Vec<Point> {
    chests(frame, [1100, 82, 130, 540])
}

impl Tab {
    fn target(&mut self, frame: &impl Screen) -> Option<Point> {
        if expanded(frame) {
            if let Some(point) = self.untried(milestones(frame)) {
                return Some(point);
            }
        } else if !self.opened_bar && !badges(frame, CAPSULE, 0.76).is_empty() {
            self.opened_bar = true;
            return Some((180, 656));
        }
        self.untried(groups(frame))
            .or_else(|| self.untried(group_chests(frame)))
    }

    fn untried(&mut self, points: Vec<Point>) -> Option<Point> {
        let pt = points.into_iter().find(|&(x, y)| {
            self.tried
                .iter()
                .all(|&(a, b)| (a - x).abs() > 16 || (b - y).abs() > 16)
        })?;
        self.tried.push(pt);
        Some(pt)
    }
}

fn category(ui: &impl Ui) -> Result {
    let mut visited = Vec::<i32>::new();
    let mut tab = Tab::default();
    let mut before_scroll = None;
    for _ in 0..48 {
        let frame = wait_for(ui, Page::Category)?;
        if let Some(point) = tab.target(&frame) {
            ui.click(point, 800)?;
            let after = ui.capture()?;
            if after.reward_popup()? {
                ui.click((640, 675), 650)?;
            } else if let Some(button) = after.find(CLAIM, REWARDS)? {
                ui.click(button, 800)?;
            }
            continue;
        }
        let mut active = false;
        let mut next = None;
        for (x, y) in badges(&frame, [340, 6, 600, 76], 0.76) {
            let tx = (x - 18).max(360);
            if selected(&frame, tx) {
                active = true;
            } else if next.is_none() && visited.iter().all(|seen| (tx - *seen).abs() > 22) {
                next = Some((tx, (y + 20).clamp(44, 62)));
            }
        }
        if active {
            if !tab.opened_bar
                && !expanded(&frame)
                && frame.contains(CAPSULE, &["收集度", "収集度"])?
            {
                tab.opened_bar = true;
                ui.click((180, 656), 650)?;
                continue;
            }
            if tab.scrolls < 16
                && before_scroll
                    .as_ref()
                    .is_none_or(|old| changed(old, &frame, CONTENT))
            {
                before_scroll = Some(frame);
                ui.perform(Command::Swipe((640, 540), (640, 180)), 500)?;
                tab.scrolls += 1;
                tab.tried.clear();
                continue;
            }
        }
        let Some(point) = next else {
            return back(ui, &frame);
        };
        visited.push(point.0);
        tab = Tab::default();
        before_scroll = None;
        ui.click(point, 850)?;
    }
    Err("万象收藏分类未能处理完")
}

mod shift;
use serde_json::Value;
use shift::Background;

#[derive(Debug)]
pub(super) struct Layout {
    rows: u32,
    columns: u32,
    stride: u32,
    crossing: [u32; 2],
    cell: [u32; 2],
    side_ms: u32,
    turn_ms: u32,
    right: bool,
    turn_wait: u32,
    face_wait: u32,
    pickup_wait: u32,
    hold: f64,
    pickup: Option<u32>,
    pickup_on_move: bool,
    eat: bool,
}

#[derive(Debug, PartialEq)]
enum Step {
    Turn(&'static str),
    Walk(&'static str, u32),
    Chop(&'static str),
}

impl Layout {
    pub(super) fn parse(p: &Value) -> Result<Self, String> {
        let int = |key: &str, default: u32, min: u32, max: u32| {
            let Some(v) = p.get(key) else {
                return Ok(default);
            };
            let raw = v.as_str().map(str::trim);
            let number = match raw {
                Some(s) if s.len() <= 4 && s.bytes().all(|b| b.is_ascii_digit()) => s.parse().ok(),
                None => v.as_u64().and_then(|n| u32::try_from(n).ok()),
                _ => None,
            };
            number
                .filter(|n| (min..=max).contains(n))
                .ok_or_else(|| format!("{key} 应为 {min}–{max} 的整数"))
        };
        let flag = |key: &str, default| {
            p.get(key).map_or(Ok(default), |v| {
                v.as_bool().ok_or_else(|| format!("{key} 必须是布尔值"))
            })
        };
        let right = match p.get("side").map(Value::as_str) {
            None | Some(Some("right")) => true,
            Some(Some("left")) => false,
            _ => return Err("首列方向应为 left 或 right".into()),
        };
        let v = &p["blind_chop_hold_s"];
        let hold = v
            .as_f64()
            .or_else(|| v.as_str()?.trim().parse().ok())
            .filter(|n| n.is_finite() && *n > 0.)
            .unwrap_or(1.5)
            .clamp(1., 15.);
        let eat = flag(
            if p.get("blind_auto_eat").is_some() {
                "blind_auto_eat"
            } else {
                "auto_eat"
            },
            true,
        )?;
        let pickup = flag("auto_pickup", true)?;
        let pickup_on_move = flag("pickup_on_move", false)? && pickup;
        Ok(Self {
            right,
            hold,
            eat,
            pickup_on_move,
            face_wait: int("face_wait_ms", 500, 0, 999)?,
            turn_wait: int("turn_wait_ms", 500, 0, 2000)?,
            pickup_wait: int("pickup_wait_ms", 1000, 0, 5000)?,
            rows: int("rows", 4, 1, 99)?,
            columns: int("columns", 4, 1, 99)?,
            stride: int("spacing", 1, 0, 19)? + 1,
            crossing: [int("across", 5, 2, 21)? - 1, int("bridge", 2, 2, 21)? - 1],
            cell: [int("up_ms", 240, 1, 999)?, int("down_ms", 240, 1, 999)?],
            side_ms: int("side_ms", 240, 1, 999)?,
            turn_ms: int("turn_ms", 20, 1, 99)?,
            pickup: pickup.then_some(int("pickup_ms", 1000, 200, 5000)?),
        })
    }

    // Stream each lane. Only the facing direction alternates at a crossing.
    fn route(&self) -> impl Iterator<Item = Step> + '_ {
        use Step::*;
        (0..self.columns).flat_map(move |col| {
            let i = (col % 2) as usize;
            let lane = ["forward", "backward"][i];
            let tree = if (i == 0) == self.right {
                "right"
            } else {
                "left"
            };
            let side = if self.right { "right" } else { "left" };
            let cell = self.cell[i];
            let last = col + 1 == self.columns;
            [Turn(lane), Walk(lane, [1, 2][i] * cell)]
                .into_iter()
                .chain((0..self.rows).flat_map(move |row| {
                    [
                        (row != 0).then_some(Walk(lane, self.stride * cell)),
                        Some(Chop(tree)),
                        (!last || row + 1 < self.rows).then_some(Turn(lane)),
                    ]
                    .into_iter()
                    .flatten()
                }))
                .chain(
                    [
                        Walk(lane, [2, 1][i] * cell),
                        Turn(side),
                        Walk(side, self.crossing[i] * self.side_ms),
                    ]
                    .into_iter()
                    .take(if last { 0 } else { 3 }),
                )
        })
    }
}

use super::{
    swing::{Chop, Swing},
    Host, Stop,
};

impl Layout {
    pub(super) fn run(&self, h: &impl Host) -> super::Result {
        let mut done = 0;
        let mut eaten = 0;
        let total = self.rows * self.columns;
        let seconds = |ms: u32| f64::from(ms) / 1000.;
        h.check()?;
        h.equip(None)?;
        h.walking()?;
        let pickup = self.pickup.map(seconds);
        let plan = pickup.map_or_else(|| "自动拾取已关闭".into(), |s| format!("长按拾取 {s:.1}s"));
        h.log(&format!(
            "盲砍：{} 列 × {} 行，每棵挥斧 {} 秒，{plan}。",
            self.columns, self.rows, self.hold
        ));
        let mut previous: Option<Background> = None;
        let mut walk_ms = 0;
        for step in self.route() {
            h.check()?;
            match step {
                Step::Turn(key) => {
                    h.hold(key, seconds(self.turn_ms))?;
                    h.wait(seconds(self.turn_wait))?;
                }
                Step::Walk(key, ms) => {
                    h.hold(key, seconds(ms))?;
                    walk_ms = ms;
                    h.wait(0.25)?;
                    if self.pickup_on_move {
                        h.check()?;
                        if let Some(f) = h.capture() {
                            h.pickup_walking(&f)?;
                        }
                    }
                }
                Step::Chop(face) => {
                    let Some(f) = h.capture() else {
                        h.log("盲砍停止：画面不可用。");
                        return Err(Stop::MissingFrame);
                    };
                    if h.vitality(&f) {
                        h.log("盲砍停止：联机生机值耗尽。");
                        return Err(Stop::Vitality);
                    }
                    let chop = Chop {
                        face,
                        facing: false,
                        turn: Some((seconds(self.turn_ms), seconds(self.face_wait))),
                        swing: Swing::Held(self.hold),
                        pickup,
                        wait: seconds(self.pickup_wait),
                        eat: self.eat,
                    };
                    let (column, row) = (done / self.rows + 1, done % self.rows);
                    let start = h.pixels(&f).and_then(Background::read);
                    if let (Some(last), Some(current)) = (&previous, &start) {
                        if row > 0 {
                            h.log(&format!(
                                "盲砍测距 列{column} 第{row}→{}棵 回正及移动 {walk_ms}ms 背景 {}",
                                row + 1,
                                last.shift(current)
                            ));
                        }
                    }
                    let end = chop.execute(h, f, &mut eaten, None)?;
                    previous = end
                        .as_ref()
                        .and_then(|f| h.pixels(f))
                        .and_then(Background::read);
                    if let (Some(first), Some(last)) = (&start, &previous) {
                        h.log(&format!(
                            "盲砍测距 列{column} 第{}棵 面树至本棵结束 背景 {}",
                            row + 1,
                            first.shift(last)
                        ));
                    }
                    h.check()?;
                    done += 1;
                    h.count(done, "actions");
                    h.log(&format!("盲砍：已完成 {done}/{total} 个点位。"));
                }
            }
        }
        h.check()
    }
}

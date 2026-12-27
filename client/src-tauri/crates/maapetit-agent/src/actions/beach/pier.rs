use super::{
    super::cv::Cv,
    desktop::{Host, Result},
    lane::{self, part},
    motion::Walk,
    returning,
    runtime::{Image, Run},
    sand::{grid, shrink},
    shore::count,
};
pub(super) const BACK: Walk = Walk {
    forward: -1,
    side: 0,
};
pub(super) struct Pier {
    near: bool,
    left: f64,
    right: f64,
}
pub(super) fn obstacle(p: &[u8]) -> Option<Pier> {
    let near = count(p, [473, 288, 806, 468]) >= 4500;
    if !near && count(p, [230, 72, 1049, 439]) < 55000 {
        return None;
    }
    let mut hist = [0usize; 1280];
    for row in p.chunks_exact(1280) {
        for (n, v) in hist.iter_mut().zip(row) {
            *n += usize::from(*v != 0)
        }
    }
    let n = hist.iter().sum::<usize>();
    let percentile = |p: f64| {
        let k = p * (n - 1) as f64;
        let at = |i: usize| {
            let mut sum = 0;
            hist.iter()
                .position(|&n| {
                    sum += n;
                    sum > i
                })
                .unwrap() as f64
        };
        at(k as usize) * (1. - k.fract()) + at(k.ceil() as usize) * k.fract()
    };
    Some(Pier {
        near,
        left: percentile(0.02),
        right: percentile(0.98),
    })
}
impl Pier {
    pub fn side(&self) -> i8 {
        if self.left + self.right >= 1280. {
            1
        } else {
            -1
        }
    }
    fn central(&self, side: i8) -> bool {
        if side > 0 {
            self.left < 680.
        } else {
            self.right > 600.
        }
    }
}
struct Lanes {
    flank: bool,
    sand: bool,
    ground: bool,
    back: bool,
    pier: Vec<u8>,
    ocean: Vec<u8>,
}
impl Lanes {
    fn new(cv: &Cv, side: i8, m: &[u8], p: &[u8], o: Option<&[u8]>) -> Self {
        let pier = shrink(cv, Some(p));
        let ocean = shrink(cv, o);
        let marked = grid(|i| pier[i] != 0 || m[i] == 1);
        let land: Vec<_> = m
            .iter()
            .zip(&pier)
            .map(|(&v, &b)| if b == 0 { v } else { 0 })
            .collect();
        let x = if side > 0 { 88 } else { 182 };
        let flank = part(&land, [x, 117, x + 50, 154], |v| v == 3) >= 0.50
            && part(&land, [x, 135, x + 50, 154], |v| v == 3) >= 0.50
            && part(&marked, [x, 117, x + 50, 154], |v| v > 0) < 0.12;
        let blocked = grid(|i| marked[i] != 0 || ocean[i] != 0);
        let dry = grid(|i| blocked[i] == 0 && m[i] == 3);
        let wing = |x| part(&dry, [x, 100, x + 20, 132], |v| v != 0);
        let boot = |x| part(&dry, [x, 126, x + 24, 144], |v| v != 0);
        let sand = part(&blocked, [130, 92, 190, 142], |v| v > 0) < 0.08
            && (92..142).all(|y| part(&blocked, [130, y, 190, y + 1], |v| v > 0) < 0.35)
            && wing(120).min(wing(180)) >= 0.40
            && (wing(120) + wing(180)) * 0.5 >= 0.65
            && boot(114).max(boot(182)) >= 0.50;
        let sea = lane::ocean(cv, &land, o);
        Self {
            flank,
            sand,
            ground: lane::clear(&land, &sea, Walk::FORWARD),
            back: lane::clear(&land, &sea, BACK),
            pier,
            ocean,
        }
    }
}
#[derive(Default)]
pub(super) struct Bypass {
    pub started: Option<f64>,
    reentry: Option<f64>,
    clear: u32,
    walked: f64,
    last: f64,
    pub until: f64,
    failures: u32,
    failed_at: f64,
}
enum Step {
    Go(Walk),
    Failed(i32),
    Clear,
}
impl Bypass {
    pub fn start<H: Host>(&mut self, r: &mut Run<H>, p: &[u8], m: &[u8]) -> bool {
        if !lane::feet(m) {
            let lanes = Lanes::new(&r.cv, r.sea(), m, p, r.terrain.ocean.as_deref());
            if !lanes.flank && !lanes.sand {
                return false;
            }
        }
        r.path.begin();
        self.started = Some(r.now());
        self.reentry = None;
        self.clear = 0;
        self.walked = 0.;
        r.trace("检测到木码头，保持镜头方向，沿可通行的沙地绕行。");
        true
    }
    fn step(&self, pier: Option<&Pier>, side: i8, lanes: &Lanes, elapsed: f64) -> Step {
        if elapsed >= 7. {
            return Step::Failed(0);
        }
        if let Some(p) = pier {
            let central = p.central(side);
            if lanes.sand {
                return Step::Go(Walk {
                    forward: 1,
                    side: if central && lanes.ground && lanes.flank {
                        -side
                    } else {
                        0
                    },
                });
            }
            if lanes.flank && (central || !lanes.ground || p.near) {
                return Step::Go(Walk {
                    forward: i8::from(!central && lanes.ground),
                    side: -side,
                });
            }
            if central || !lanes.ground {
                return if lanes.back && elapsed < 0.55 {
                    Step::Go(BACK)
                } else if elapsed < 1.3 {
                    Step::Go(Walk::STOP)
                } else {
                    Step::Failed(0)
                };
            }
        }
        if !lanes.ground {
            return Step::Failed(12 * side as i32);
        }
        if pier.is_none() && self.clear >= 3 && self.walked >= 1.25 {
            Step::Clear
        } else {
            Step::Go(Walk::FORWARD)
        }
    }
    pub fn advance<H: Host>(
        &mut self,
        r: &mut Run<H>,
        f: &Image<H>,
        m: &[u8],
        now: f64,
    ) -> Result<bool> {
        let p = r.route_masks(f)?;
        let pier = obstacle(&p);
        let mut lanes = Lanes::new(&r.cv, r.sea(), m, &p, r.terrain.ocean.as_deref());
        if lane::feet(m) {
            self.reentry = None
        } else if pier.is_some() && lanes.sand {
            lanes.sand = now - *self.reentry.get_or_insert(now) < 0.45
        }
        if pier.is_some() || !lanes.ground {
            self.clear = 0;
            self.walked = 0.
        } else {
            if self.clear > 0 && r.walk.forward > 0 {
                self.walked += (now - self.last).min(0.25)
            }
            self.clear += 1
        }
        self.last = now;
        let action = self.step(pier.as_ref(), r.sea(), &lanes, now - self.started.unwrap());
        r.walk(if let Step::Go(k) = action {
            k
        } else {
            Walk::STOP
        })?;
        r.sprint(f, "detour")?;
        let cleared = match action {
            Step::Go(_) => {
                r.io.wait(0.05)?;
                return Ok(false);
            }
            Step::Clear => {
                self.failures = 0;
                true
            }
            Step::Failed(mut yaw) => {
                self.failures = if now - self.failed_at < 10. {
                    self.failures + 1
                } else {
                    1
                };
                self.failed_at = now;
                if self.failures >= 4 {
                    return Err("码头连续绕行受阻，已停步，避免在同一位置反复后退。".into());
                }
                if self.failures >= 2 && pier.is_some() {
                    let keys = returning::step(&r.cv, m, None, &lanes.ocean, &lanes.pier, &[], 0);
                    if keys.side != 0 {
                        yaw = 30 * keys.side as i32
                    }
                }
                if yaw != 0 {
                    r.patrol_turn(yaw * 8)?
                }
                false
            }
        };
        self.started = None;
        self.clear = 0;
        self.until = now + if cleared { 3. } else { 1.5 };
        r.path.finish(now);
        r.trace(if cleared {
            "已沿干沙通过码头，保持原巡航方向。"
        } else {
            "码头侧方通道受阻，停步重新判断沙滩。"
        });
        r.io.wait(0.08)?;
        Ok(true)
    }
}

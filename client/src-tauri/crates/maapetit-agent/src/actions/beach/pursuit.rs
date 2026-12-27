use super::{
    desktop::{Host, Result},
    motion::Walk,
    runtime::{Image, Run},
    species::{Chase, Plan},
    tracking::project,
    Detection, Point,
};
pub(super) struct Pursuit<H: Host> {
    pub state: Chase,
    pub course: Walk,
    pub sweep: i32,
    pub stepped: bool,
    pub due: bool,
    pub reference: Option<Image<H>>,
    pub until: f64,
    pub worker: bool,
    pub empty: u32,
    pub blocked: bool,
    pub pose: Option<f64>,
    pub still: Option<f64>,
    pub cue: u8,
    pub close: bool,
    pub turning: bool,
    pub moved: bool,
    pub expected: Point,
    pub yaw: f64,
    pub pitch: i32,
    pub dir: f64,
    pub swept: f64,
    pub base_yaw: f64,
    pub base_pitch: i32,
}
impl<H: Host> Pursuit<H> {
    pub fn new(t: Detection) -> Self {
        Self {
            state: Chase::new(t),
            course: Walk::FORWARD,
            sweep: 0,
            stepped: false,
            due: false,
            reference: None,
            until: 0.,
            worker: false,
            empty: 0,
            blocked: false,
            pose: None,
            still: None,
            cue: 0,
            close: false,
            turning: false,
            moved: false,
            expected: (0., 0.),
            yaw: 0.,
            pitch: 0,
            dir: 1.,
            swept: 0.,
            base_yaw: 0.,
            base_pitch: 0,
        }
    }
    pub fn limit(&self) -> u32 {
        if self.state.lock.exhausted() {
            84
        } else {
            120
        }
    }
    pub fn remember(&mut self, keys: Walk) {
        self.course = keys;
        self.sweep = 0;
        self.stepped = false;
    }
    pub fn record(&mut self, dx: i32, dy: i32, scale: f64, large: bool) {
        self.yaw = dx as f64 / 8.;
        self.pitch = dy;
        self.expected = project(self.yaw, dy, scale);
        self.moved = large;
    }
}
pub(super) fn yaw_step(error: f64, last: f64, limit: f64, dead: f64, kd: f64) -> i32 {
    if error.abs() <= dead {
        return 0;
    }
    let mut kp = if error.abs() < 12. { 0.72 } else { 0.90 };
    if error * last < 0. && error.abs() < 28. {
        kp *= 0.55
    } else if error * last > 0. && error.abs() >= 10_f64.max(last.abs() * 0.88) {
        kp = 0.98
    }
    let mut cmd = kp * error + if last != 0. { kd * (error - last) } else { 0. };
    if cmd * error <= 0. {
        cmd = 0.25 * kp * error;
    }
    (cmd.clamp(-limit, limit) * 8.)
        .clamp(-480., 480.)
        .round_ties_even() as i32
}
impl<H: Host> Run<H> {
    pub fn lift(&self, t: Detection, radius: Option<f64>) -> i32 {
        let scale = self.io.scale();
        let (x, y) = t.center();
        let goal = if let Some(r) = radius {
            if (x - 640.).abs() > r || y - project(0., self.pitch, scale).1 < 360. - 130. * scale {
                return 0;
            }
            540
        } else {
            t.pitch(scale, self.pitch)
        };
        let remaining = goal - self.pitch;
        if remaining >= 10 {
            60.min(remaining)
        } else {
            0
        }
    }
    pub fn adjust(&mut self, p: &mut Pursuit<H>, dx: i32, dy: i32) -> Result {
        self.camera(dx, dy)?;
        self.pitch += dy;
        p.record(dx, dy, self.io.scale(), true);
        Ok(())
    }
    pub fn advance(
        &mut self,
        f: &Image<H>,
        p: &mut Pursuit<H>,
        plan: &Plan,
        waiting: bool,
    ) -> Result<bool> {
        let t = p.state.target;
        let (x, y) = t.center();
        let dx = x - 640.;
        let feet = self.feet();
        let scale = self.io.scale();
        let s = &plan.steer;
        let cautious = t.id >= 5;
        let mut angle = s.angle;
        let apf = if !cautious && !s.arrival {
            super::lane::deflect(
                &self.terrain.reefs,
                feet,
                if dx >= 0. { 1. } else { -1. },
                Some((x, y)),
            )
        } else {
            0.
        };
        if !plan.running && !cautious && !s.arrival && !self.terrain.reefs.is_empty() {
            angle = (angle + apf).clamp(-52., 52.)
        }
        if dx.abs() >= 24. {
            p.state.escape = dx.signum();
        }
        let moving = self.walk.forward > 0;
        let free = !cautious || t.species() == 7;
        let aligned = if s.arrival {
            dx.abs() <= if moving { 165. } else { 135. } && s.ahead > 12.
        } else {
            angle.abs() <= if moving { 32. } else { 24. } && s.ahead > 18.
        };
        let mut advance = !free && aligned && !(waiting && plan.near);
        let mut bearing = s.bearing;
        let yaw = if plan.running {
            let behind = s.ahead < -18.;
            if behind {
                if dx.abs() < 24. && s.ahead >= -85. {
                    angle = 0.;
                    bearing = 180.;
                } else {
                    let keep = p.turning && p.state.angle != 0. && dx.abs() < 50.;
                    angle = 42_f64.copysign(if keep { p.state.angle } else { angle });
                    bearing = dx.atan2(s.ahead).to_degrees();
                }
                if !p.turning {
                    self.trace("虾蟹已到脚后，回身追捕。");
                }
            } else {
                angle = if dx.abs() > 8. {
                    angle
                        .abs()
                        .min(if s.arrival { 14. } else { 42. })
                        .copysign(dx)
                } else {
                    0.
                };
            }
            p.turning = behind;
            (angle * 8.).round_ties_even() as i32
        } else {
            let (cap, kd) = if s.arrival {
                (14., 0.28)
            } else if t.species() == 7 {
                (22., 0.22)
            } else {
                let straight = if free {
                    s.bearing.abs() <= 67.5
                } else {
                    advance
                };
                (if straight { 26. } else { 42. }, 0.16)
            };
            yaw_step(angle, p.state.angle, cap, 2.2, kd)
        };
        let residual = bearing - yaw as f64 / 8.;
        let mut keys = if free || advance {
            Walk::bearing(residual)
        } else {
            Walk::STOP
        };
        if free {
            if plan.running && !p.turning && keys.forward <= 0 {
                keys = Walk {
                    forward: 1,
                    side: if residual < 0. { -1 } else { 1 },
                };
            }
            advance = keys.forward > 0;
            if apf.abs() >= 8. && !p.turning {
                keys.side = apf.signum() as i8;
            }
        }
        p.state.angle = angle;
        if self.opts.contour && advance && self.snow(f, feet) {
            self.stop()?;
            return Ok(cautious && self.held);
        }
        let down = if cautious {
            self.lift(t, None)
        } else {
            let mut want = t.pitch(scale, 0);
            if p.close && dx.abs() <= 250. && y <= 560. {
                want = want.max(360);
            }
            let rem = want - self.pitch;
            if rem >= 40 {
                140.min(rem)
            } else {
                0
            }
        };
        let turn = yaw != 0 || down != 0;
        if plan.running {
            if p.turning {
                if self.walk.forward > 0 {
                    self.stop()?;
                }
                if !self.lane(f, Walk::bearing(bearing), false)? {
                    self.stop()?;
                    self.trace("脚后通道受阻，停止移动。");
                    return Ok(false);
                }
            }
            if turn {
                self.camera(yaw, down)?;
                self.pitch += down;
            }
            if p.due {
                p.due = false;
                self.status(f, false, false)?;
            }
        }
        if advance
            && s.ahead > 135.
            && (p.state.step == 1 || p.state.step % 6 == 0 || (cautious && !moving))
        {
            self.ground(f, feet)?;
            if self.deep_path(t.center()) {
                self.stop()?;
                if !p.state.lock.confirmed {
                    self.trace("目标路径经过深海，放弃追击并回到沙边。");
                    return Ok(false);
                }
                p.blocked = true;
                keys = Walk::STOP;
            } else if p.state.lock.confirmed {
                p.blocked = false;
            }
        }
        if p.blocked && keys.forward > 0 {
            keys = Walk::STOP;
        }
        if cautious && yaw != 0 {
            self.stop()?
        } else {
            self.walk(keys)?
        }
        if keys != Walk::STOP {
            p.remember(keys);
            if !cautious {
                self.sprint(f, "walk_chase")?
            }
        }
        if !plan.running && turn {
            self.camera(yaw, down)?;
            if cautious && yaw != 0 {
                self.walk(keys)?;
            }
            self.pitch += down;
        }
        p.record(yaw, down, scale, yaw.abs() > 90 || down != 0);
        Ok(true)
    }
}

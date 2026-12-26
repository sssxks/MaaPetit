//! Translate the planner's screen-space tangent into a keyboard chord.
//! Hold the dominant axis throughout and release the correction axis early.
use crate::actions::{
    assist,
    input::{HeldKeys, Session},
    key::{self, Binding},
    vision::Frame,
};
use petit_hud::Terrain;
use std::time::{Duration, Instant};

type Result = std::result::Result<(), &'static str>;
const INPUT: &str = "巡逻输入中断，请检查游戏是否在前台。";
const KEYS: &str = "巡逻移动按键无效或重复。";

#[derive(Default)]
pub(super) struct Walker {
    terrain: Terrain,
    moved: bool,
    running: Option<bool>,
    accelerated: Option<Instant>,
}

struct Step {
    main: &'static str,
    correction: &'static str,
    diagonal: Duration,
    total: Duration,
}
fn step([x, y]: [f32; 2], short: bool) -> Option<Step> {
    let horizontal = if x < 0. { "left" } else { "right" };
    let vertical = if y < 0. { "forward" } else { "backward" };
    let (x, y) = (x.abs(), y.abs());
    if !x.is_finite() || !y.is_finite() || x.max(y) == 0. {
        return None;
    }
    let (main, correction) = if x >= y {
        (horizontal, vertical)
    } else {
        (vertical, horizontal)
    };
    let ratio = x.min(y) / x.max(y);
    // A diagonal moves at 1/sqrt(2) speed along each axis.
    let fraction = ratio / (ratio + (1. - ratio) * std::f32::consts::FRAC_1_SQRT_2);
    let total = Duration::from_millis(if short { 360 } else { 750 });
    let diagonal = total.mul_f32(fraction).min(total);
    Some(Step {
        main,
        correction,
        diagonal: if diagonal < Duration::from_millis(45) {
            Duration::ZERO
        } else {
            diagonal
        },
        total,
    })
}

fn yaw(degrees: f32) -> Option<i32> {
    // Same initial gain as the desktop coast scanner before calibration.
    degrees
        .is_finite()
        .then(|| (degrees.clamp(-70., 70.) * 8.).round() as i32)
}

impl Walker {
    pub(super) fn stalled(&mut self, frame: &Frame<'_>) -> bool {
        if (frame.width(), frame.height()) != (1280, 720) {
            self.running = None;
            return false;
        }
        self.running = assist::running(frame.bgr());
        self.terrain
            .stalled_desktop(frame.bgr(), std::mem::take(&mut self.moved))
    }

    pub(super) fn walk(
        &mut self,
        session: &Session<'_>,
        direction: [f32; 2],
        short: bool,
        sprint: bool,
    ) -> Result {
        let plan = step(direction, short).ok_or("巡逻方向无效。")?;
        let resolve = |name: &str| {
            key::resolve(session.context, name)
                .filter(|b| matches!(b, Binding::Key(_)))
                .ok_or(KEYS)
        };
        let main = resolve(plan.main)?;
        let side = (!plan.diagonal.is_zero())
            .then(|| resolve(plan.correction))
            .transpose()?;
        if side == Some(main) {
            return Err(KEYS);
        }
        let accelerate = sprint && !short;
        let toggle = self.running.take() == Some(!accelerate)
            && (!accelerate
                || self
                    .accelerated
                    .is_none_or(|when| when.elapsed() >= Duration::from_millis(1800)));
        if toggle {
            let run = resolve("toggle_run")?;
            if run == main || side == Some(run) {
                return Err(KEYS);
            }
            if !session.press(run, Duration::from_millis(60)) {
                return Err(INPUT);
            }
            if accelerate {
                self.accelerated = Some(Instant::now());
            }
        }
        let mut held = HeldKeys::begin(session, &[main])?;
        if let Some(side) = side {
            let mut second = HeldKeys::begin(session, &[side])?;
            second.wait(session, plan.diagonal)?;
            second.release()?;
        }
        held.wait(session, plan.total - plan.diagonal)?;
        held.release()?;
        self.moved = true;
        session
            .wait(Duration::from_millis(180))
            .then_some(())
            .ok_or(INPUT)
    }

    pub(super) fn turn(&mut self, session: &Session<'_>, degrees: f32) -> Result {
        let mut dx = yaw(degrees).ok_or("巡逻转向角度无效。")?;
        self.moved = false;
        self.running = None;
        while dx != 0 {
            let part = dx.clamp(-110, 110);
            if !session.turn(part, 0) || !session.wait(Duration::from_millis(35)) {
                return Err(INPUT);
            }
            dx -= part;
        }
        session
            .wait(Duration::from_millis(350))
            .then_some(())
            .ok_or(INPUT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn coast_tangent_and_recovery_step() {
        let normal = step([-1., 0.], false).unwrap();
        assert_eq!((normal.main, normal.diagonal), ("left", Duration::ZERO));
        let escape = step([1., 0.42], true).unwrap();
        assert_eq!((escape.main, escape.correction), ("right", "backward"));
        assert!(escape.diagonal < escape.total && escape.total < normal.total);
        let diagonal = step([-1., -1.], false).unwrap();
        assert_eq!(diagonal.correction, "forward");
        assert_eq!(diagonal.diagonal, diagonal.total);
        assert_eq!(step([0.2, -1.], false).unwrap().main, "forward");
    }
    #[test]
    fn reject_invalid_motion_and_bound_turns() {
        assert!(step([0., 0.], false).is_none());
        assert!(step([f32::NAN, 1.], false).is_none());
        assert_eq!(yaw(f32::INFINITY), None);
        assert_eq!(yaw(-90.), Some(-560));
        assert_eq!(yaw(45.), Some(360));
    }
}

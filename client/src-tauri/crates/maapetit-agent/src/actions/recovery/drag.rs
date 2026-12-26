//! Match the foreground ScrollRect gesture, including the stationary end hold.
use super::{Duration, Instant, Result, Session};
use crate::actions::{input, key::Button};
use maa_framework::sys;

pub(super) fn drag(session: &Session<'_>, from: i32, to: i32, deadline: Option<Instant>) -> Result {
    const FAILED: &str = "好友列表拖动失败。";
    let (controller, window) = session.foreground().ok_or(FAILED)?;
    let check = || {
        if session.stopping() || !window.active() || deadline.is_some_and(|d| Instant::now() >= d) {
            Err(FAILED)
        } else {
            Ok(())
        }
    };
    let wait = |duration: Duration| {
        check()?;
        if !session.wait(duration) {
            return Err(FAILED);
        }
        check()
    };
    let move_to = |y| {
        check()?;
        // SAFETY: all jobs borrow the callback's live controller and use contact zero.
        let job = unsafe { sys::MaaControllerPostTouchMove(controller.raw(), 0, 200, y, 0) };
        controller.wait(job).succeeded().then_some(()).ok_or(FAILED)
    };
    move_to(from)?;
    wait(Duration::from_millis(15))?;
    // SAFETY: the controller stays live through the matching up job, even on failure.
    let down = unsafe { sys::MaaControllerPostTouchDown(controller.raw(), 0, 200, from, 0) };
    let dragged = (|| {
        if !controller.wait(down).succeeded() {
            return Err(FAILED);
        }
        wait(Duration::from_millis(15))?;
        let prime = from + 14 * (to - from).signum();
        move_to(prime)?;
        wait(Duration::from_millis(14))?;
        let start = Instant::now();
        let duration = Duration::from_millis(480);
        let mut last = prime;
        loop {
            let elapsed = start.elapsed().min(duration);
            let t = elapsed.as_secs_f64() / duration.as_secs_f64();
            let y = (f64::from(prime) + f64::from(to - prime) * (1. - (1. - t).powi(3)))
                .round_ties_even() as i32;
            if y != last || elapsed == duration {
                move_to(y)?;
                last = y;
            }
            if elapsed == duration {
                break;
            }
            wait(Duration::from_millis(14).min(duration.saturating_sub(start.elapsed())))?;
        }
        let end = Instant::now() + Duration::from_millis(320);
        while Instant::now() < end {
            wait(Duration::from_millis(25).min(end.saturating_duration_since(Instant::now())))?;
        }
        Ok(())
    })();
    // SAFETY: always balance a down attempt, including cancellation and lost focus.
    let up = unsafe { sys::MaaControllerPostTouchUp(controller.raw(), 0) };
    if !controller.wait(up).succeeded() {
        input::mouse(Button::Left, false);
        return Err(FAILED);
    }
    dragged?;
    check()
}

//! Drive a Rust coastal task from an external capture/input loop.
use crate::detection::{FACING_LEFT, FACING_RIGHT};
use petit_game::{AimFrame, FrameAction, Input, Session};
use petit_hud::ToolCue;
use petit_task::{CastAction, CastObservation, End, Mode, PatrolLimits, Request, Run};
use std::{ptr, slice};

pub(super) const REEL_GLARE: u32 = 1024;
pub(super) const CATCH_PROMPT: u32 = 2048;
pub(super) const CATCH_STORY: u32 = 4096;
pub(super) const OTHER_TOOL: u32 = 8192;
pub(super) const ROD_IN_MENU: u32 = 16384;
pub(super) const COVERED_TOOL: u32 = 32768;
const TOOL_FLAGS: u32 = OTHER_TOOL | ROD_IN_MENU | COVERED_TOOL;

#[unsafe(no_mangle)]
pub extern "C" fn maapetit_run_new_v1(patrol: i32, now: u64) -> *mut Session {
    let mode = if patrol == 0 {
        Mode::Single
    } else {
        Mode::Patrol
    };
    session(Run::new(mode, now))
}

fn limits(casts: u32, seconds: u32) -> Option<PatrolLimits> {
    PatrolLimits::new(
        (casts != 0).then_some(casts),
        (seconds != 0).then_some(seconds),
    )
}

/// # Safety
/// Pass six aligned writable integers for defaults and maxima.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_patrol_limits_v1(out: *mut u32) -> i32 {
    if out.is_null() {
        return -1;
    }
    // SAFETY: the host supplies six writable elements for the duration of this call.
    let values = unsafe { &mut *out.cast::<[u32; 6]>() };
    values[..3].copy_from_slice(&PatrolLimits::default().values());
    values[3..].copy_from_slice(&PatrolLimits::MAX.values());
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn maapetit_run_validate_patrol_v1(casts: u32, seconds: u32) -> i32 {
    if limits(casts, seconds).is_some() {
        0
    } else {
        -1
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn maapetit_run_patrol_v1(now: u64, casts: u32, seconds: u32) -> *mut Session {
    let Some(limits) = limits(casts, seconds) else {
        return ptr::null_mut();
    };
    session(Run::patrol(now, limits))
}

#[unsafe(no_mangle)]
pub extern "C" fn maapetit_run_validate_patrol_v2(casts: u32, seconds: u32, meals: u32) -> i32 {
    if limits(casts, seconds)
        .and_then(|l| l.with_meals(meals))
        .is_some()
    {
        0
    } else {
        -1
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn maapetit_run_patrol_v2(
    now: u64,
    casts: u32,
    seconds: u32,
    meals: u32,
) -> *mut Session {
    let Some(limits) = limits(casts, seconds).and_then(|l| l.with_meals(meals)) else {
        return ptr::null_mut();
    };
    session(Run::patrol(now, limits))
}

/// Opt into the continuous joystick input (code 8). Older constructors
/// continue to emit only self-contained gestures.
#[unsafe(no_mangle)]
pub extern "C" fn maapetit_run_patrol_v3(
    now: u64,
    casts: u32,
    seconds: u32,
    meals: u32,
) -> *mut Session {
    let Some(limits) = limits(casts, seconds).and_then(|l| l.with_meals(meals)) else {
        return ptr::null_mut();
    };
    Box::into_raw(Box::new(Session::continuous(Run::patrol(now, limits))))
}

#[unsafe(no_mangle)]
pub extern "C" fn maapetit_run_island_v1() -> *mut Session {
    Box::into_raw(Box::new(Session::continuous(Run::island())))
}

#[unsafe(no_mangle)]
pub extern "C" fn maapetit_run_timed_island_v1(now: u64, seconds: u32) -> *mut Session {
    let Some(task) = Run::timed_island(now, seconds) else {
        return ptr::null_mut();
    };
    Box::into_raw(Box::new(Session::continuous(task)))
}

#[unsafe(no_mangle)]
pub extern "C" fn maapetit_run_survey_v1(now: u64, seconds: u32) -> *mut Session {
    let Some(task) = Run::survey(now, seconds) else {
        return ptr::null_mut();
    };
    Box::into_raw(Box::new(Session::continuous(task)))
}

fn session(task: Run) -> *mut Session {
    Box::into_raw(Box::new(Session::new(task)))
}

/// # Safety
/// Free a handle from either run constructor exactly once after all calls finish.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_run_free_v1(p: *mut Session) {
    if !p.is_null() {
        // SAFETY: ownership transfers back from the caller.
        drop(unsafe { Box::from_raw(p) });
    }
}

/// # Safety
/// Supply a live handle without concurrent mutation.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_run_request_v1(p: *const Session) -> i32 {
    // SAFETY: caller supplies a live handle or null.
    let Some(s) = (unsafe { p.as_ref() }) else {
        return -1;
    };
    match s.request() {
        Request::Scan => 0,
        Request::Aim => 1,
        Request::Bite => 2,
        Request::Reel => 3,
        Request::Evidence => 4,
        Request::Done => 5,
    }
}

fn encode(input: Input) -> [i32; 8] {
    let (code, delay) = match input {
        Input::Move {
            from,
            to,
            lease_ms,
            tracking,
        } => {
            return [
                8,
                0,
                from[0],
                from[1],
                to[0],
                to[1],
                lease_ms,
                i32::from(tracking),
            ];
        }
        Input::Pan {
            stick,
            camera,
            lease_ms,
        } => {
            return [9, 0, stick[0], stick[1], camera[0], camera[1], lease_ms, 0];
        }
        Input::Delay(ms) => (0, ms),
        Input::Swipe(g) => {
            return [
                1,
                g.settle as i32,
                g.from[0],
                g.from[1],
                g.to[0],
                g.to[1],
                g.duration as i32,
                g.hold as i32,
            ];
        }
        Input::Aim(ms) => (2, ms),
        Input::Adjust(ms) => (3, ms),
        Input::Drag([x, y], ms) => return [3, ms as i32, x, y, 0, 0, 0, 0],
        Input::Release => (4, 0),
        Input::Hold => (5, 0),
        Input::Rest => (6, 0),
        Input::Stop => (7, 0),
    };
    [code, delay as i32, 0, 0, 0, 0, 0, 0]
}

/// # Safety
/// Exclusive session and eight writable output integers. For a scan, supply
/// immutable disjoint frame, mask and center buffers of the specified sizes.
/// If the rod is unavailable and not held, the host can omit all three
/// buffers (null pointers and zero lengths) and skip scene inference.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_run_frame_v1(
    p: *mut Session,
    now: u64,
    flags: u32,
    held: u32,
    since: u64,
    pixels: *const u8,
    bytes: u32,
    mask: *const u8,
    len: u32,
    centers: *const f32,
    count: u32,
    out: *mut i32,
) -> i32 {
    if out.is_null() || flags & TOOL_FLAGS != 0 {
        return -1;
    }
    let mut result = [0; 10];
    // SAFETY: same session and input buffers, with a private expanded output.
    let status = unsafe {
        maapetit_run_frame_v2(
            p,
            now,
            flags,
            held,
            since,
            pixels,
            bytes,
            mask,
            len,
            centers,
            count,
            result.as_mut_ptr(),
        )
    };
    if status == 0 {
        // SAFETY: the v1 caller owns eight writable integers.
        unsafe { out.copy_from_nonoverlapping(result.as_ptr(), 8) };
    }
    status
}

/// # Safety
/// Same exclusive session and disjoint input buffers as v1, but provide
/// ten writable integers for the gesture, its purpose and approach loss.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_run_frame_v2(
    p: *mut Session,
    now: u64,
    flags: u32,
    held: u32,
    since: u64,
    pixels: *const u8,
    bytes: u32,
    mask: *const u8,
    len: u32,
    centers: *const f32,
    count: u32,
    out: *mut i32,
) -> i32 {
    if p.is_null()
        || out.is_null()
        || flags & !(0xff | REEL_GLARE | CATCH_PROMPT | CATCH_STORY | TOOL_FLAGS) != 0
        || held > 1
    {
        return -1;
    }
    // SAFETY: caller grants exclusive access to a live handle.
    let s = unsafe { &mut *p };
    let ready = flags & 1 != 0;
    let prompt = match flags & (CATCH_PROMPT | CATCH_STORY) {
        0 => None,
        CATCH_PROMPT => Some(petit_task::CatchPage::Name),
        CATCH_STORY => Some(petit_task::CatchPage::Description),
        _ => return -1,
    };
    if prompt.is_some() && (s.request() != Request::Scan || ready || held != 0) {
        return -1;
    }
    let request = s.request();
    let cue = match flags & TOOL_FLAGS {
        0 => ToolCue::Unknown,
        OTHER_TOOL => ToolCue::Other,
        ROD_IN_MENU => ToolCue::RodInMenu,
        COVERED_TOOL => ToolCue::Covered,
        _ => return -1,
    };
    if cue != ToolCue::Unknown
        && (held != 0
            || prompt.is_some()
            || !matches!(request, Request::Scan | Request::Aim)
            || flags & (1 | 2 | 4 | 64 | REEL_GLARE) != 0)
    {
        return -1;
    }
    let command = match request {
        Request::Scan
            if !ready
                && held == 0
                && bytes == 0
                && len == 0
                && count == 0
                && pixels.is_null()
                && mask.is_null()
                && centers.is_null() =>
        {
            s.scan(now, false, &[], &[], &[])
        }
        Request::Scan => {
            if bytes != 1280 * 576 * 4
                || len != 320 * 192
                || count > 4096
                || pixels.is_null()
                || mask.is_null()
                || (count > 0 && centers.is_null())
            {
                return -1;
            }
            // SAFETY: checked lengths above, inputs remain live through this call.
            let (image, map, fish) = unsafe {
                (
                    slice::from_raw_parts(pixels, bytes as usize),
                    slice::from_raw_parts(mask, len as usize),
                    if count == 0 {
                        &[][..]
                    } else {
                        slice::from_raw_parts(centers.cast::<[f32; 2]>(), count as usize)
                    },
                )
            };
            s.scan(now, ready, image, map, fish)
        }
        Request::Aim | Request::Bite | Request::Reel => {
            let pause = if flags & (REEL_GLARE | 1 | 4 | 64) == REEL_GLARE {
                s.obscured_reel(now, held != 0, flags & 8 != 0)
            } else {
                None
            };
            pause.or_else(|| {
                s.frame(
                    now,
                    CastObservation {
                        ready,
                        line_out: flags & 64 != 0,
                        bite: flags & 2 != 0,
                        reel: flags & 4 != 0,
                        red: flags & 8 != 0,
                        fish: flags & 16 != 0,
                        hit: flags & 32 != 0,
                    },
                    held != 0,
                    since,
                    flags & 128 != 0,
                )
            })
        }
        _ => None,
    };
    let Some(command) = command else {
        return -1;
    };
    let (input, action) = s.frame_input(command, now, prompt, cue);
    // SAFETY: caller provides ten writable i32 slots.
    let out = unsafe { &mut *out.cast::<[i32; 10]>() };
    out[..8].copy_from_slice(&encode(input));
    out[8] = match action {
        FrameAction::None => 0,
        FrameAction::Eat => 1,
        FrameAction::Retract => 2,
        FrameAction::OpenTools => 3,
        FrameAction::SelectRod => 4,
        FrameAction::ConfirmCatch => 5,
        FrameAction::LookDown => 6,
    };
    out[9] = i32::from(request == Request::Scan && s.lost_shadow());
    0
}

/// Observe the same frame for both hook cues and optional bobber diagnostics.
/// Elapsed time starts at the completed release and ends at image delivery.
///
/// # Safety
/// Supply an exclusive live session, a packed 1280×576 BGRA frame and one
/// writable i32 for the measurement. Buffers must be live and disjoint.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_run_bite_hud_v1(
    p: *mut Session,
    data: *const u8,
    len: u32,
    elapsed: u64,
    dip: *mut i32,
) -> i32 {
    if dip.is_null() {
        return -1;
    }
    let mut sample = [0; 7];
    // SAFETY: the caller supplies the session and frame. The diagnostic
    // buffer is private to this invocation.
    let flags = unsafe { maapetit_run_bite_hud_v2(p, data, len, elapsed, sample.as_mut_ptr()) };
    if flags >= 0 {
        // SAFETY: the caller owns the single writable measurement.
        unsafe { dip.write(sample[0]) };
    }
    flags
}

/// Return the strongest hook candidate alongside the bobber reading.
/// A partial hook is useful evidence but never changes the HUD flags.
///
/// # Safety
/// Supply an exclusive live session, exactly one packed 1280×576 BGRA
/// frame, and seven writable i32s. Buffers must be live and disjoint.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_run_bite_hud_v2(
    p: *mut Session,
    data: *const u8,
    len: u32,
    elapsed: u64,
    out: *mut i32,
) -> i32 {
    if out.is_null() {
        return -1;
    }
    let mut sample = [0; 8];
    // SAFETY: the original session and frame are live. Only the first
    // seven fields belong to the v2 caller's buffer.
    let flags = unsafe { maapetit_run_bite_hud_v3(p, data, len, elapsed, sample.as_mut_ptr()) };
    if flags >= 0 {
        // SAFETY: the caller owns seven disjoint writable slots.
        unsafe {
            ptr::copy_nonoverlapping(sample.as_ptr(), out, 7);
        }
    }
    flags
}

/// Append an optional shadow probe number. Zero means skip, one restarts
/// a sequence after a hidden line. No sampled shadows drive task input.
///
/// # Safety
/// Supply an exclusive live session, a packed 1280×576 BGRA frame and
/// eight writable i32s. Buffers must be live and disjoint.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_run_bite_hud_v3(
    p: *mut Session,
    data: *const u8,
    len: u32,
    elapsed: u64,
    out: *mut i32,
) -> i32 {
    if p.is_null() || out.is_null() || data.is_null() || len != 1280 * 576 * 4 {
        return -1;
    }
    // SAFETY: the caller owns the session and the validated frame.
    let (session, frame) = unsafe { (&mut *p, slice::from_raw_parts(data, len as usize)) };
    if session.request() != Request::Bite {
        return -1;
    }
    let Ok(Some((hud, hook))) =
        std::panic::catch_unwind(|| petit_hud::observe_hook(frame, elapsed))
    else {
        return -1;
    };
    let dip = match session.first_dip(frame, elapsed) {
        petit_hud::Dip::Unlocated => -1,
        petit_hud::Dip::Watching => 0,
        petit_hud::Dip::Observed(t) => i32::try_from(t).unwrap_or(-1),
    };
    let sample = [
        dip,
        hook.score() as i32,
        hook.x as i32,
        hook.y as i32,
        hook.size as i32,
        hook.shank as i32,
        hook.background as i32,
        i32::from(session.shadow_probe(elapsed, hud)),
    ];
    // SAFETY: the caller supplies all eight writable slots.
    unsafe { out.cast::<[i32; 8]>().write(sample) };
    crate::coastal::flags(hud)
}

/// Read the initial search center even when the bobber was never found.
///
/// # Safety
/// Supply a live, idle session and two writable u32 values disjoint from it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_run_bobber_anchor_v1(p: *const Session, out: *mut u32) -> i32 {
    if p.is_null() || out.is_null() {
        return -1;
    }
    // SAFETY: the session is live and not being mutated during this call.
    let Some(bobber) = (unsafe { &*p }).bobber() else {
        return 0;
    };
    // SAFETY: the caller owns two writable integers.
    unsafe { out.cast::<[u32; 2]>().write(bobber.anchor()) };
    1
}

/// Read the last confirmed float position until the next press.
///
/// # Safety
/// Supply a live, idle session and two writable doubles disjoint from it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_run_bobber_rest_v1(p: *const Session, out: *mut f64) -> i32 {
    if p.is_null() || out.is_null() {
        return -1;
    }
    // SAFETY: the session is live and not being mutated during this call.
    let Some(center) = (unsafe { &*p }).bobber().and_then(petit_hud::Bobber::rest) else {
        return 0;
    };
    // SAFETY: the caller owns two writable doubles.
    unsafe { out.cast::<[f64; 2]>().write(center) };
    1
}

/// Live held rod only. Age measures elapsed time since image delivery, using
/// the same milliseconds as the time since the last actual touch event.
///
/// # Safety
/// Supply an exclusive continuous session, count readable center pairs and
/// eight writable output integers. The buffers must not overlap.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_run_aim_v1(
    p: *mut Session,
    now: u64,
    since: u64,
    age: u64,
    flags: u32,
    rx: f64,
    ry: f64,
    centers: *const f64,
    count: u32,
    out: *mut i32,
) -> i32 {
    if p.is_null() || out.is_null() || count > 4096 || (count != 0 && centers.is_null()) {
        return -1;
    }
    let fish = if count == 0 {
        &[][..]
    } else {
        // SAFETY: valid center pairs for this call, checked non-null above.
        unsafe { slice::from_raw_parts(centers.cast::<[f64; 2]>(), count as usize) }
    };
    let heading = match flags & !(0xff | REEL_GLARE) {
        0 => None,
        FACING_LEFT if count == 1 => Some(petit_hud::Heading::Left),
        FACING_RIGHT if count == 1 => Some(petit_hud::Heading::Right),
        _ => return -1,
    };
    let ring = (flags & 128 != 0).then_some([rx, ry]);
    // SAFETY: caller holds the only live reference to this handle.
    let s = unsafe { &mut *p };
    let frame = AimFrame {
        hit: flags & 32 != 0,
        ring,
        fish,
        heading,
    };
    let Some(input) = s.aim(now, since, age, frame) else {
        return -1;
    };
    // SAFETY: caller supplies eight writable integers.
    unsafe { out.cast::<[i32; 8]>().write(encode(input)) };
    0
}

/// # Safety
/// Exclusive session, eight writable output integers and len readable UTF-8 bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_run_landed_v1(
    p: *mut Session,
    now: u64,
    name: *const u8,
    len: u32,
    out: *mut i32,
) -> i32 {
    if p.is_null() || out.is_null() || len > 256 || (len != 0 && name.is_null()) {
        return -1;
    }
    let fish = if len == 0 {
        None
    } else {
        // SAFETY: input length validated above, caller keeps name live.
        let Ok(text) = str::from_utf8(unsafe { slice::from_raw_parts(name, len as usize) }) else {
            return -1;
        };
        Some(text.to_owned())
    };
    // SAFETY: caller grants exclusive access and eight writable output slots.
    unsafe {
        let Some(command) = (*p).task.landed(now, fish) else {
            return -1;
        };
        out.cast::<[i32; 8]>().write(encode((*p).input(command)));
    }
    0
}

/// # Safety
/// Pass a live, exclusively borrowed handle. Release any active input in the host.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_run_interrupt_v1(p: *mut Session) {
    // SAFETY: caller grants exclusive access to the session for this call.
    if let Some(s) = unsafe { p.as_mut() } {
        s.task.interrupt();
    }
}

/// Enable cumulative search counters and write a JSON snapshot. Returns byte
/// length or -1 on failure. No scene data is retained by the counters.
///
/// # Safety
/// Provide exclusive access to a live session and capacity disjoint writable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_run_search_profile_v1(
    p: *mut Session,
    out: *mut u8,
    capacity: u32,
) -> i32 {
    if p.is_null() || out.is_null() || capacity as usize > isize::MAX as usize {
        return -1;
    }
    // SAFETY: caller provides exclusive access to both disjoint buffers.
    let (session, mut bytes) =
        unsafe { (&mut *p, slice::from_raw_parts_mut(out, capacity as usize)) };
    if serde_json::to_writer(&mut bytes, session.search_profile()).is_err() {
        return -1;
    }
    (capacity as usize - bytes.len()) as i32
}

/// Enable local inspection on the first call, then take a pending pair.
/// Capacity is measured in u32 words (five header words + two ARGB crops).
///
/// # Safety
/// Live exclusive handle and capacity writable words not aliasing the handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_run_search_sample_v1(
    p: *mut Session,
    out: *mut u32,
    capacity: u32,
) -> i32 {
    if p.is_null() || out.is_null() || capacity as usize > isize::MAX as usize / 4 {
        return -1;
    }
    // SAFETY: validated lengths, disjoint buffers supplied by the caller.
    let (session, pair) = unsafe { (&mut *p, slice::from_raw_parts_mut(out, capacity as usize)) };
    session
        .take_search_sample(pair)
        .map_or(-1, |code| code as i32)
}

/// # Safety
/// Live handle and capacity writable bytes not aliasing the handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_run_result_v1(
    p: *const Session,
    out: *mut u8,
    capacity: u32,
) -> i32 {
    if p.is_null() || out.is_null() {
        return -1;
    }
    // SAFETY: immutable access for the duration of this call.
    let task = &unsafe { &*p }.task;
    let Some((end, report)) = task.summary() else {
        return -1;
    };
    let reason = match end {
        End::Complete => "complete",
        End::Deadline => "deadline",
        End::LostCoast => "lost",
        End::Blocked => "blocked",
        End::Exhausted => "exhausted",
        End::Interrupted => "interrupted",
        End::Rod(CastAction::NotReady) => "not_ready",
        End::Rod(CastAction::NoFish) => "no_fish",
        End::Rod(CastAction::NoBite) => "no_bite",
        End::Rod(CastAction::Cancelled) => "cancelled",
        End::Rod(_) => "timeout",
    };
    let json = serde_json::json!({
        "reason": reason,
        "attempts": report.attempts,
        "bites": report.bites,
        "catches": report.catches,
        "meal_requests": report.meal_requests
    })
    .to_string();
    if json.len() > capacity as usize {
        return -1;
    }
    // SAFETY: disjoint writable buffer with validated capacity.
    unsafe { ptr::copy_nonoverlapping(json.as_ptr(), out, json.len()) };
    json.len() as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equipment_taps_require_exclusive_evidence_and_carry_their_purpose() {
        let mut session = Session::continuous(Run::island());
        let mut read = |now, flags| {
            let mut out = [0; 10];
            // SAFETY: an exclusive session and a complete v2 result buffer.
            // Unavailable HUD scans require no inference buffers.
            let status = unsafe {
                maapetit_run_frame_v2(
                    &mut session,
                    now,
                    flags,
                    0,
                    0,
                    ptr::null(),
                    0,
                    ptr::null(),
                    0,
                    ptr::null(),
                    0,
                    out.as_mut_ptr(),
                )
            };
            (status, out[0], out[8])
        };
        for bad in [
            OTHER_TOOL | ROD_IN_MENU,
            OTHER_TOOL | COVERED_TOOL,
            OTHER_TOOL | CATCH_PROMPT,
            OTHER_TOOL | 64,
        ] {
            assert_eq!(read(0, bad).0, -1);
        }
        assert_eq!(read(0, OTHER_TOOL), (0, 0, 0));
        assert_eq!(read(100, OTHER_TOOL), (0, 1, 3));
        assert_eq!(read(560, ROD_IN_MENU), (0, 0, 0));
        assert_eq!(read(680, ROD_IN_MENU), (0, 1, 4));
        assert_eq!(read(1200, 0), (0, 0, 0));
    }

    #[test]
    fn hook_diagnostics_replace_stale_coordinates_and_do_not_advance_the_cast() {
        let mut s = Session::continuous(Run::new(Mode::Single, 0));
        let mut frame = vec![0u8; 1280 * 576 * 4];
        let mut sample = [99; 7];
        let obs = CastObservation {
            ready: true,
            fish: true,
            ..Default::default()
        };
        s.frame(0, obs, false, 0, false).unwrap();
        s.frame(
            400,
            CastObservation {
                hit: true,
                ..Default::default()
            },
            true,
            400,
            true,
        )
        .unwrap();
        assert_eq!(s.request(), Request::Bite);
        let len = frame.len() as u32;
        // SAFETY: the session, frame and result slots are disjoint and live.
        unsafe {
            assert_eq!(
                maapetit_run_bite_hud_v2(
                    &mut s,
                    frame.as_ptr(),
                    len - 1,
                    2100,
                    sample.as_mut_ptr()
                ),
                -1
            );
            assert_eq!(sample, [99; 7]);
            assert_eq!(
                maapetit_run_bite_hud_v2(&mut s, frame.as_ptr(), len, 2150, sample.as_mut_ptr()),
                0
            );
            assert_eq!(sample, [-1, 0, 0, 0, 0, 0, 0]);
            let mut extended = [99; 8];
            assert_eq!(
                maapetit_run_bite_hud_v3(&mut s, frame.as_ptr(), len, 2175, extended.as_mut_ptr()),
                0
            );
            assert_eq!(&extended[..7], &sample);
            assert_eq!(extended[7], 0);
            let mut dip = 99;
            assert_eq!(
                maapetit_run_bite_hud_v1(&mut s, frame.as_ptr(), len, 2200, &mut dip),
                0
            );
            assert_eq!(dip, sample[0]);
            frame.fill(255);
            let flags =
                maapetit_run_bite_hud_v2(&mut s, frame.as_ptr(), len, 2260, sample.as_mut_ptr());
            assert_eq!(
                flags,
                crate::coastal::maapetit_coastal_observe_v2(frame.as_ptr(), len)
            );
        }
        assert_eq!(s.request(), Request::Bite);
    }

    #[test]
    fn surf_washing_across_the_wheel_does_not_end_a_fight() {
        let mut session = Session::continuous(Run::new(Mode::Single, 0));
        let flags = |glare: bool| {
            let mut frame = vec![0u8; 1280 * 576 * 4];
            for y in 393_i32..444 {
                for x in 1113_i32..1164 {
                    let r2 = (x - 1138).pow(2) + (y - 418).pow(2);
                    if r2 <= 25 * 25 && (glare || r2 >= 14 * 14) {
                        let pos = ((y * 1280 + x) * 4) as usize;
                        frame[pos..pos + 4].fill(234);
                    }
                }
            }
            // SAFETY: the entire BGRA image lives through this call.
            unsafe {
                crate::coastal::maapetit_coastal_observe_v2(frame.as_ptr(), frame.len() as u32)
                    as u32
            }
        };
        let wheel = flags(false);
        let glare = flags(true);
        assert_eq!(wheel, 4);
        assert_eq!(glare, REEL_GLARE);
        let mut step = |now, flags, held, since| {
            let mut out = [0; 8];
            // SAFETY: no scan request, exclusive session and writable command buffer.
            let status = unsafe {
                maapetit_run_frame_v1(
                    &mut session,
                    now,
                    flags,
                    held,
                    since,
                    ptr::null(),
                    0,
                    ptr::null(),
                    0,
                    ptr::null(),
                    0,
                    out.as_mut_ptr(),
                )
            };
            assert_eq!(status, 0);
            out[0]
        };
        assert_eq!(step(0, 17, 0, 0), 2);
        assert_eq!(step(400, 48, 1, 400), 4);
        assert_eq!(step(3600, 2, 0, 3200), 5);
        assert_eq!(step(3950, wheel, 1, 350), 5);
        // 626 ms from the last good wheel to a false landing in a live trace.
        assert_eq!(step(4229, glare, 1, 629), 0);
        assert_eq!(step(4350, glare | 8, 1, 750), 6);
        assert_eq!(step(4487, glare, 0, 137), 0);
        assert_eq!(step(4576, glare, 0, 226), 0);
        assert_eq!(step(4860, wheel, 0, 510), 5);
        // Persistent glare cannot renew the last reliable observation.
        assert_eq!(step(4990, glare, 1, 130), 0);
        assert_eq!(step(6820, glare, 1, 1960), 0);
        assert_eq!(step(6880, glare, 1, 2020), 5);
        assert_eq!(step(7000, glare, 1, 2140), 4);
        assert_eq!(session.request(), Request::Evidence);
    }

    #[test]
    fn patrol_keeps_confirmed_fish_when_the_game_loses_focus() {
        let run = maapetit_run_patrol_v2(0, 12, 720, 1);
        assert!(!run.is_null());
        let pixels = vec![0; 1280 * 576 * 4];
        let mut mask = vec![0; 320 * 192];
        mask[..320 * 84].fill(1);
        let center = [640., 240.];
        let mut out = [0; 8];
        // SAFETY: the handle is exclusively owned until free, all slices
        // below stay live and their lengths are passed in the ABI's units.
        unsafe {
            for (time, flags, held, elapsed, command) in [
                (0, 17, 0, 0, 0),       // first sighting
                (400, 17, 0, 0, 1),     // swipe to face fish
                (1600, 17, 0, 0, 2),    // aim
                (2800, 48, 1, 1200, 4), // release
                (9000, 66, 0, 6200, 5), // bite with line out
                (11100, 0, 1, 2100, 4), // no reel animation
            ] {
                assert_eq!(
                    maapetit_run_frame_v1(
                        run,
                        time,
                        flags,
                        held,
                        elapsed,
                        pixels.as_ptr(),
                        pixels.len() as u32,
                        mask.as_ptr(),
                        mask.len() as u32,
                        center.as_ptr(),
                        1,
                        out.as_mut_ptr(),
                    ),
                    0
                );
                assert_eq!(out[0], command, "at {time} ms");
            }
            let fish = "黄脚立";
            assert_eq!(
                maapetit_run_landed_v1(
                    run,
                    14000,
                    fish.as_ptr(),
                    fish.len() as u32,
                    out.as_mut_ptr()
                ),
                0
            );
            assert_eq!(maapetit_run_request_v1(run), 0);
            // Just after OCR, the game can still display the line-out icon.
            // No scene is needed to wait, but an available rod requires one.
            for (time, flags, expected, command) in [
                (14120, 64, 0, 0),
                (14300, 1, -1, 0),
                (16500, 0, 0, 0), // still in flight
                (19000, CATCH_PROMPT, 0, 0),
                (19200, CATCH_PROMPT, 0, 1), // one tap
                (19700, CATCH_PROMPT, 0, 0),
                (20000, CATCH_PROMPT, 0, 0),
                (20300, CATCH_STORY, 0, 0),
                (20500, CATCH_STORY, 0, 1),
                (20800, CATCH_STORY, 0, 0),
                (21000, CATCH_STORY, 0, 0),
            ] {
                assert_eq!(
                    maapetit_run_frame_v1(
                        run,
                        time,
                        flags,
                        0,
                        0,
                        ptr::null(),
                        0,
                        ptr::null(),
                        0,
                        ptr::null(),
                        0,
                        out.as_mut_ptr()
                    ),
                    expected
                );
                assert_eq!(out[0], command);
                if command == 1 {
                    assert_eq!(&out[2..6], &[1200, 930, 1200, 930]);
                }
                assert_eq!(maapetit_run_request_v1(run), 0);
            }
            maapetit_run_interrupt_v1(run);
            assert_eq!(maapetit_run_request_v1(run), 5);
            let mut buf = [0; 256];
            assert_eq!(maapetit_run_result_v1(run, buf.as_mut_ptr(), 1), -1);
            let len = maapetit_run_result_v1(run, buf.as_mut_ptr(), buf.len() as u32);
            maapetit_run_free_v1(run);
            let report: serde_json::Value = serde_json::from_slice(&buf[..len as usize]).unwrap();
            assert_eq!(
                report,
                serde_json::json!({
                    "reason": "interrupted", "attempts": 1, "bites": 1,
                    "catches": [fish], "meal_requests": 0
                })
            );
        }
    }
}

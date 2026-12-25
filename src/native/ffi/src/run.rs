//! Drive a Rust coastal task from an external capture/input loop.
use petit_hud::navigation::{self, Gesture, Terrain};
use petit_task::{
    coastal::{Action, Observation},
    coastal_run::{Command, End, Gear, Mode, PatrolLimits, Request, Run, Scan},
    patrol::Shore,
};
use std::{ptr, slice};

pub struct Session {
    task: Run,
    terrain: Terrain,
    walked: bool,
}

impl Session {
    fn scan(
        &mut self,
        now: u64,
        ready: bool,
        pixels: &[u8],
        mask: &[u8],
        fish: &[[f32; 2]],
    ) -> Option<Command> {
        let stalled = self.terrain.stalled(pixels, self.walked);
        let shore = petit_hud::shore::measure(mask).map(|s| Shore {
            normal: s.normal,
            distance: s.distance,
            pier: s.pier,
        });
        let target = petit_hud::targets::nearest(mask, fish);
        let gear = if !ready {
            Gear::Unavailable
        } else if petit_hud::fishing::exhausted(pixels) {
            Gear::Exhausted
        } else {
            Gear::Ready
        };
        let command = self.task.scan(
            now,
            Scan {
                gear,
                shore,
                target,
                stalled,
            },
        )?;
        self.walked = matches!(command, Command::Walk(..));
        Some(command)
    }
}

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

fn session(task: Run) -> *mut Session {
    Box::into_raw(Box::new(Session {
        task,
        terrain: Terrain::default(),
        walked: false,
    }))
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
    match s.task.request() {
        Request::Scan => 0,
        Request::Aim => 1,
        Request::Bite => 2,
        Request::Reel => 3,
        Request::Evidence => 4,
        Request::Done => 5,
    }
}

fn gesture(g: Gesture) -> [i32; 8] {
    [
        1,
        g.settle as i32,
        g.from[0],
        g.from[1],
        g.to[0],
        g.to[1],
        g.duration as i32,
        g.hold as i32,
    ]
}

fn encode(action: Command) -> [i32; 8] {
    let (code, delay) = match action {
        Command::Settle => (0, 360),
        Command::Walk(dir, short) => return gesture(navigation::walk(dir, short)),
        Command::Turn(angle) => return gesture(navigation::turn(angle)),
        Command::Face(target) => return gesture(navigation::face(target)),
        Command::Aim => (2, 1150),
        Command::Adjust => (3, 470),
        Command::Eat => return gesture(navigation::eat()),
        Command::Retract => {
            let rod = petit_hud::aim::ROD_BUTTON;
            return gesture(Gesture {
                from: rod,
                to: rod,
                duration: 60,
                hold: 0,
                settle: 600,
            });
        }
        Command::Release => (4, 0),
        Command::Wait => (0, 15),
        Command::Hold => (5, 0),
        Command::Rest => (6, 0),
        Command::Stop => (7, 0),
    };
    [code, delay, 0, 0, 0, 0, 0, 0]
}

/// # Safety
/// Exclusive session and eight writable output integers. For a scan, supply
/// immutable disjoint frame, mask and center buffers of the specified sizes.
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
    if p.is_null() || out.is_null() || flags > 127 || held > 1 {
        return -1;
    }
    // SAFETY: caller grants exclusive access to a live handle.
    let s = unsafe { &mut *p };
    let ready = flags & 1 != 0;
    let command = match s.task.request() {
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
        Request::Aim | Request::Bite | Request::Reel => s.task.frame(
            now,
            Observation {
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
        ),
        _ => None,
    };
    let Some(command) = command else {
        return -1;
    };
    // SAFETY: caller provides eight writable i32 slots.
    unsafe { out.cast::<[i32; 8]>().write(encode(command)) };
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
        out.cast::<[i32; 8]>().write(encode(command));
    }
    0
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
    let Some((end, attempts, catches)) = task.summary() else {
        return -1;
    };
    let reason = match end {
        End::Complete => "complete",
        End::Deadline => "deadline",
        End::LostCoast => "lost",
        End::Blocked => "blocked",
        End::Exhausted => "exhausted",
        End::Rod(Action::NotReady) => "not_ready",
        End::Rod(Action::NoFish) => "no_fish",
        End::Rod(Action::NoBite) => "no_bite",
        End::Rod(Action::Cancelled) => "cancelled",
        End::Rod(_) => "timeout",
    };
    let json =
        serde_json::json!({"reason":reason,"attempts":attempts,"catches":catches,"meal_requests":task.meal_requests()}).to_string();
    if json.len() > capacity as usize {
        return -1;
    }
    // SAFETY: disjoint writable buffer with validated capacity.
    unsafe { ptr::copy_nonoverlapping(json.as_ptr(), out, json.len()) };
    json.len() as i32
}

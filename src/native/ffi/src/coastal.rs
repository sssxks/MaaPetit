use petit_task::coastal::{Action, Cast, Observation};
use std::{panic::catch_unwind, slice};

/// # Safety
/// Supply len readable image bytes and capacity writable aligned floats.
/// The two buffers must be live, disjoint and exclusively held for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_coastal_input_v1(
    data: *const u8,
    len: u32,
    cx: i32,
    cy: i32,
    out: *mut f32,
    capacity: u32,
) -> i32 {
    use petit_hud::tensor;
    if data.is_null() || out.is_null() || len != 1280 * 720 * 4 {
        return -1;
    }
    let full = (cx, cy) == (-1, -1);
    let expected = if full { 3 * 640 * 384 } else { 3 * 96 * 96 };
    if capacity != expected {
        return -1;
    }
    // SAFETY: caller supplies disjoint buffers of the exact checked sizes.
    let (frame, tensor) = unsafe {
        (
            slice::from_raw_parts(data, len as usize),
            slice::from_raw_parts_mut(out, capacity as usize),
        )
    };
    let result = catch_unwind(std::panic::AssertUnwindSafe(|| {
        if full {
            tensor::fish(frame, tensor)
        } else {
            tensor::bobber(frame, [cx, cy], tensor)
        }
    }));
    if matches!(result, Ok(Some(()))) {
        0
    } else {
        -1
    }
}

/// # Safety
/// Supply count readable, aligned pairs of f64 coordinates.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_coastal_aligned_v1(
    rx: f64,
    ry: f64,
    fish: *const f64,
    count: u32,
) -> i32 {
    if count > 5040 || (count > 0 && fish.is_null()) {
        return -1;
    }
    let fish = if count == 0 {
        &[][..]
    } else {
        // SAFETY: caller supplies count pairs, capped at model capacity.
        unsafe { slice::from_raw_parts(fish.cast::<[f64; 2]>(), count as usize) }
    };
    i32::from(petit_hud::aim::aligned([rx, ry], fish))
}

/// # Safety
/// Supply count readable, aligned pairs of f64 coordinates and two aligned
/// writable i32 coordinates. The buffers must not overlap.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_coastal_drag_v1(
    point: *mut i32,
    rx: f64,
    ry: f64,
    fish: *const f64,
    count: u32,
) -> i32 {
    if point.is_null() || count > 5040 || (count > 0 && fish.is_null()) {
        return -1;
    }
    if count == 0 {
        return 0;
    }
    // SAFETY: fixed pairs have array layout, count is capped at model capacity.
    let (point, fish) = unsafe {
        (
            &mut *point.cast::<[i32; 2]>(),
            slice::from_raw_parts(fish.cast::<[f64; 2]>(), count as usize),
        )
    };
    if let Some(next) = petit_hud::aim::drag(*point, [rx, ry], fish) {
        *point = next;
        1
    } else {
        0
    }
}

/// # Safety
/// The input must be readable, the output writable and the two buffers disjoint
/// for the specified lengths. No other thread may access output during this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_coastal_view_v1(
    data: *const u8,
    len: u32,
    dst: *mut u8,
    capacity: u32,
) -> i32 {
    if data.is_null() || dst.is_null() || len != 1280 * 576 * 4 || capacity != 1280 * 720 * 4 {
        return -1;
    }
    // SAFETY: caller owns disjoint live buffers of these checked sizes.
    let (input, output) = unsafe {
        (
            slice::from_raw_parts(data, len as usize),
            slice::from_raw_parts_mut(dst, capacity as usize),
        )
    };
    match catch_unwind(std::panic::AssertUnwindSafe(|| {
        petit_hud::viewport::desktop_view(input, output)
    })) {
        Ok(Some(())) => 0,
        _ => -1,
    }
}

/// # Safety
/// The buffer must be readable and immutable for len bytes during this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_coastal_observe_v1(data: *const u8, len: u32) -> i32 {
    // SAFETY: same input contract. Preserve the original four-bit result.
    match unsafe { maapetit_coastal_observe_v2(data, len) } {
        -1 => -1,
        flags => flags & 15,
    }
}

/// # Safety
/// The buffer must be readable and immutable for len bytes during this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_coastal_observe_v2(data: *const u8, len: u32) -> i32 {
    if data.is_null() || len != 1280 * 576 * 4 {
        return -1;
    }
    // SAFETY: exact fixed size checked above, validity guaranteed by caller.
    let bgra = unsafe { slice::from_raw_parts(data, len as usize) };
    match catch_unwind(|| petit_hud::fishing::observe(bgra)) {
        Ok(Some(o)) => {
            i32::from(o.ready)
                | (i32::from(o.bite) << 1)
                | (i32::from(o.reel) << 2)
                | (i32::from(o.red) << 3)
                | (i32::from(o.line_out) << 6)
        }
        _ => -1,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn maapetit_cast_new_v1() -> *mut Cast {
    Box::into_raw(Box::default())
}

/// # Safety
/// Pass a live, exclusively borrowed handle returned by maapetit_cast_new_v1.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_cast_step_v1(
    cast: *mut Cast,
    now_ms: u64,
    flags: u32,
    held: u32,
    since_input_ms: u64,
) -> i32 {
    if cast.is_null() || flags > 63 || held > 1 {
        return -1;
    }
    let obs = Observation {
        ready: flags & 1 != 0,
        line_out: false,
        bite: flags & 2 != 0,
        reel: flags & 4 != 0,
        red: flags & 8 != 0,
        fish: flags & 16 != 0,
        hit: flags & 32 != 0,
    };
    // SAFETY: the caller has exclusive access for the duration of step.
    match unsafe { &mut *cast }.step(now_ms, obs, held != 0, since_input_ms) {
        Action::Aim => 0,
        Action::Adjust => 1,
        Action::Release => 2,
        Action::Wait => 3,
        Action::Hold => 4,
        Action::Rest => 5,
        Action::NotReady => 6,
        Action::NoFish => 7,
        Action::NoBite => 8,
        Action::NoReel => 9,
        Action::Finished => 10,
        Action::Timeout => 11,
        Action::Cancelled => 12,
    }
}

/// # Safety
/// Pass null or a live, exclusively owned handle from maapetit_cast_new_v1 exactly once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_cast_free_v1(cast: *mut Cast) {
    if !cast.is_null() {
        // SAFETY: ownership transfers back exactly once.
        drop(unsafe { Box::from_raw(cast) });
    }
}

/// # Safety
/// Supply two writable integers for the current touch layout.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_rod_button_v1(point: *mut i32) {
    if !point.is_null() {
        // SAFETY: caller provides aligned storage for a physical touch point.
        unsafe { point.cast::<[i32; 2]>().write(petit_hud::aim::ROD_BUTTON) };
    }
}

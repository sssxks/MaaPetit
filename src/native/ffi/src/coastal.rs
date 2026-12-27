#[cfg(target_os = "android")]
mod placement;

use petit_task::{Cast, CastAction, CastObservation};
use std::{panic::catch_unwind, slice};

/// Moving, untracked scans only. An accelerated full scan overlaps shore
/// inference. Switching to a smaller CPU model can lose that advantage.
/// Give detection half the frame before trading away resolution.
#[unsafe(no_mangle)]
pub extern "C" fn maapetit_coastal_quick_scan_v1(
    age_ns: u64,
    last_full_ns: u64,
    previous_full_ns: u64,
) -> i32 {
    const BUDGET: u64 = 1_000_000_000 / 30 / 2;
    i32::from(age_ns < 300_000_000 && last_full_ns.min(previous_full_ns) > BUDGET)
}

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
            petit_hud::fish_tensor(frame, tensor)
        } else {
            petit_hud::bobber_tensor(frame, [cx, cy], tensor)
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
    i32::from(petit_hud::aligned([rx, ry], fish))
}

/// # Safety
/// Supply count readable, aligned (center x, center y, width, height) tuples.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_coastal_aligned_v2(
    rx: f64,
    ry: f64,
    fish: *const f64,
    count: u32,
) -> i32 {
    if count > 5040 || (count > 0 && (fish.is_null() || !fish.is_aligned())) {
        return -1;
    }
    let boxes = if count == 0 {
        &[]
    } else {
        // SAFETY: caller supplies count quadruples, capped at model capacity.
        unsafe { slice::from_raw_parts(fish.cast::<[f64; 4]>(), count as usize) }
    };
    i32::from(petit_hud::aligned_boxes([rx, ry], boxes))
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
    if let Some(next) = petit_hud::drag(*point, [rx, ry], fish) {
        *point = next;
        1
    } else {
        0
    }
}

/// Copy the opaque Android mirror plane in one pass. Bitmap.getPixels also
/// unpremultiplies translucent pixels, so ask the caller to use it in that case.
///
/// # Safety
/// The tightly packed input and output must be disjoint and valid for the
/// specified lengths. The caller owns the output exclusively during this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_coastal_rgba_v1(
    data: *const u8,
    len: u32,
    dst: *mut u8,
    capacity: u32,
) -> i32 {
    if data.is_null() || dst.is_null() || len != 1280 * 576 * 4 || capacity != len {
        return -1;
    }
    // SAFETY: the caller provides disjoint byte buffers of these checked sizes.
    let (rgba, bgra) = unsafe {
        (
            slice::from_raw_parts(data, len as usize),
            slice::from_raw_parts_mut(dst, capacity as usize),
        )
    };
    let mut opacity = 255;
    for (&[r, g, b, a], pixel) in rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(bgra.as_chunks_mut::<4>().0)
    {
        *pixel = [b, g, r, a];
        opacity &= a;
    }
    i32::from(opacity != 255)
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
        #[cfg(target_os = "android")]
        let _placement = placement::viewport();
        petit_hud::desktop_view(input, output)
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
    // SAFETY: same fixed frame contract.
    unsafe { observe(data, len, false, false) }
}

/// Scan-only cues on the same frame, avoiding a second image transfer.
///
/// # Safety
/// The buffer must be readable and immutable for len bytes during this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_coastal_scan_hud_v1(data: *const u8, len: u32) -> i32 {
    // SAFETY: same fixed frame contract.
    unsafe { observe(data, len, true, false) }
}

/// Include equipment evidence on scans and before the first press.
///
/// # Safety
/// The buffer must be readable and immutable for len bytes during this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_coastal_gear_hud_v1(data: *const u8, len: u32, scan: u32) -> i32 {
    if scan > 1 {
        return -1;
    }
    // SAFETY: same fixed frame contract.
    unsafe { observe(data, len, scan != 0, true) }
}

unsafe fn observe(data: *const u8, len: u32, scan: bool, tools: bool) -> i32 {
    if data.is_null() || len != 1280 * 576 * 4 {
        return -1;
    }
    // SAFETY: exact fixed size checked above, validity guaranteed by caller.
    let bgra = unsafe { slice::from_raw_parts(data, len as usize) };
    catch_unwind(|| {
        // A ready scan uses only the rod bit. Keep the full observation
        // before pressing and during a cast, and on ambiguous screens.
        if tools && scan && petit_hud::rod_ready(bgra) {
            return 1;
        }
        let Some(o) = petit_hud::observe_fishing(bgra) else {
            return -1;
        };
        let mut result = flags(o);
        if scan && !o.ready {
            result |= match petit_hud::landing_prompt(bgra) {
                Some(petit_hud::LandingPrompt::Highlighted) => crate::run::CATCH_PROMPT as i32,
                Some(petit_hud::LandingPrompt::Plain) => crate::run::CATCH_STORY as i32,
                None => 0,
            };
        }
        if tools
            && !o.ready
            && !o.reel
            && !o.line_out
            && !o.bite
            && result & (crate::run::CATCH_PROMPT | crate::run::CATCH_STORY) as i32 == 0
        {
            match petit_hud::tool_cue(bgra) {
                // On the shifted layout a cream menu row fills the wheel
                // samples. Glare is a pause hint for an active fight, never
                // a wheel. A confirmed menu can still be selected.
                petit_hud::ToolCue::RodInMenu => {
                    result &= !(crate::run::REEL_GLARE as i32);
                    result |= crate::run::ROD_IN_MENU as i32;
                }
                petit_hud::ToolCue::Other if !o.reel_glare => {
                    result |= crate::run::OTHER_TOOL as i32
                }
                petit_hud::ToolCue::Covered if !o.reel_glare => {
                    result |= crate::run::COVERED_TOOL as i32
                }
                _ => {}
            }
        }
        result
    })
    .unwrap_or(-1)
}

pub(super) fn flags(o: petit_hud::FishingObservation) -> i32 {
    i32::from(o.ready)
        | (i32::from(o.bite) << 1)
        | (i32::from(o.reel) << 2)
        | (i32::from(o.red) << 3)
        | (i32::from(o.line_out) << 6)
        | if o.reel_glare {
            crate::run::REEL_GLARE as i32
        } else {
            0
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
    let obs = CastObservation {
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
        CastAction::Aim => 0,
        CastAction::Adjust => 1,
        CastAction::Release => 2,
        CastAction::Wait => 3,
        CastAction::Hold => 4,
        CastAction::Rest => 5,
        CastAction::NotReady => 6,
        CastAction::NoFish => 7,
        CastAction::NoBite => 8,
        CastAction::NoReel => 9,
        CastAction::Finished => 10,
        CastAction::Timeout => 11,
        CastAction::Cancelled => 12,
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
        unsafe { point.cast::<[i32; 2]>().write(petit_hud::ROD_BUTTON) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run::{REEL_GLARE, ROD_IN_MENU};

    #[test]
    fn transient_accelerator_delays_preserve_resolution_but_slow_cpu_search_can_switch() {
        let ms = |age: u64, last: u64, previous: u64| {
            maapetit_coastal_quick_scan_v1(age * 1_000_000, last * 1_000_000, previous * 1_000_000)
        };
        assert_eq!(ms(33, 9, 10), 0);
        assert_eq!(ms(33, 23, 8), 0);
        assert_eq!(ms(33, 23, 21), 1);
        assert_eq!(ms(300, 23, 21), 0);
    }

    #[test]
    fn skip_fight_cues_only_on_ready_gear_scans() {
        let mut frame = vec![[0u8; 4]; 1280 * 576];
        for y in 100..300 {
            frame[y * 1280 + 600 - y / 2] = [45, 45, 255, 0];
        }
        let read = |pixels: &[[u8; 4]], scan, gear| {
            let b = pixels.as_flattened();
            // SAFETY: pixels owns an entire frame for the call.
            unsafe { observe(b.as_ptr(), b.len() as u32, scan, gear) }
        };
        assert_eq!(read(&frame, true, true), 8);
        for (x, y) in [
            (1135, 286),
            (1162, 258),
            (1190, 286),
            (1162, 312),
            (1120, 452),
            (1124, 440),
            (1128, 428),
            (1140, 420),
            (1152, 412),
        ] {
            frame[y * 1280 + x + 23] = [255; 4];
        }
        assert_eq!(read(&frame, true, true), 1);
        assert_eq!(read(&frame, false, true), 1 | 8);
        assert_eq!(read(&frame, true, false), 1 | 8);
    }

    #[test]
    fn shifted_menu_masks_glare_but_never_a_real_wheel() {
        let mut frame = vec![[0u8; 4]; 1280 * 576];
        let sample = |x: usize, y: usize| y * 1280 + x + 23;
        for (x, y) in [(1044, 29), (1100, 62), (1024, 69), (1100, 91), (1044, 127)] {
            frame[sample(x, y)] = [199, 223, 227, 255];
        }
        for (x, y) in [
            (997, 57),
            (999, 52),
            (1000, 49),
            (1005, 43),
            (1008, 40),
            (1011, 37),
        ] {
            frame[sample(x, y)] = [50, 70, 105, 255];
        }
        for y in 400..=436 {
            frame[sample(1116, y)..=sample(1160, y)].fill([255; 4]);
        }
        let cues = |pixels: &[[u8; 4]], gear| {
            let bytes = pixels.as_flattened();
            // SAFETY: the whole image remains readable during observation.
            unsafe { observe(bytes.as_ptr(), bytes.len() as u32, true, gear) as u32 }
        };
        assert_eq!(cues(&frame, false), REEL_GLARE);
        assert_eq!(cues(&frame, true), ROD_IN_MENU);
        for y in 416..=428 {
            frame[sample(1130, y)..=sample(1148, y)].fill([0; 4]);
        }
        assert_eq!(cues(&frame, true), 1 << 2);
    }
}

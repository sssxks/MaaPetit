use petit_task::patrol::{Intent, Patrol, Shore};
use std::slice;

/// # Safety
/// Supply 320x192 mask bytes and four disjoint writable floats.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_shore_v1(mask: *const u8, len: u32, out: *mut f32) -> i32 {
    if mask.is_null() || len != 320 * 192 || out.is_null() {
        return -1;
    }
    // SAFETY: mask is readable for the validated length.
    let Some(coast) =
        petit_hud::shore::measure(unsafe { slice::from_raw_parts(mask, len as usize) })
    else {
        return 0;
    };
    let [x, y] = coast.normal;
    // SAFETY: caller supplies four writable floats.
    unsafe {
        out.cast::<[f32; 4]>().write([
            x,
            y,
            coast.distance,
            u8::from(coast.pier_offset.is_some()) as f32,
        ])
    };
    1
}

#[unsafe(no_mangle)]
pub extern "C" fn maapetit_patrol_new_v1() -> *mut Patrol {
    Box::into_raw(Box::default())
}

/// # Safety
/// Use a live, exclusively owned handle and two writable floats.
/// Optional coast and fish point to four and two readable floats respectively.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_patrol_step_v1(
    p: *mut Patrol,
    ready: i32,
    coast: *const f32,
    fish: *const f32,
    stalled: i32,
    out: *mut f32,
) -> i32 {
    if p.is_null() || out.is_null() {
        return -1;
    }
    // SAFETY: caller supplies valid, aligned inputs when present and exclusive state.
    let (patrol, shore, target) = unsafe {
        (
            &mut *p,
            coast
                .cast::<[f32; 4]>()
                .as_ref()
                .map(|&[x, y, d, pier]| Shore {
                    normal: [x, y],
                    distance: d,
                    pier_offset: (pier > 0.).then_some(0.),
                }),
            fish.cast::<[f32; 2]>().as_ref().copied(),
        )
    };
    let (code, args) = match patrol.next(ready != 0, shore, target, stalled != 0) {
        Intent::Observe => (0, [0.; 2]),
        Intent::Walk { direction, short } => (if short { 2 } else { 1 }, direction),
        Intent::FaceSea(angle) => (3, [angle, 0.]),
        Intent::Cast(_) => (4, [0.; 2]),
        Intent::LostCoast => (5, [0.; 2]),
        Intent::Blocked => (6, [0.; 2]),
        Intent::NotReady => (7, [0.; 2]),
    };
    // SAFETY: caller supplies two writable floats.
    unsafe { out.cast::<[f32; 2]>().write(args) };
    code
}

/// # Safety
/// Free an exclusively owned patrol handle exactly once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_patrol_free_v1(p: *mut Patrol) {
    if !p.is_null() {
        // SAFETY: the pointer was allocated by maapetit_patrol_new_v1.
        drop(unsafe { Box::from_raw(p) });
    }
}

use petit_hud::shore::{self, AREA, Tensor, VIEW_BYTES};

/// # Safety
/// Supply disjoint readable BGRA bytes and writable aligned RGB floats.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_coast_input_v1(
    bgra: *const u8,
    len: u32,
    out: *mut f32,
    capacity: u32,
) -> i32 {
    if bgra.is_null()
        || len as usize != VIEW_BYTES
        || out.is_null()
        || !out.is_aligned()
        || capacity as usize != 3 * AREA
    {
        return -1;
    }
    // SAFETY: exact element counts and alignment checked above, caller owns disjoint buffers.
    unsafe { shore::preprocess(&*bgra.cast(), &mut *out.cast::<Tensor>()) };
    0
}

/// # Safety
/// Supply disjoint readable aligned logits and writable mask bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_coast_mask_v1(
    logits: *const f32,
    count: u32,
    mask: *mut u8,
    capacity: u32,
) -> i32 {
    if logits.is_null()
        || !logits.is_aligned()
        || count as usize != 3 * AREA
        || mask.is_null()
        || capacity as usize != AREA
    {
        return -1;
    }
    // SAFETY: exact element counts and alignment checked above, caller owns disjoint buffers.
    unsafe { shore::mask(&*logits.cast::<Tensor>(), &mut *mask.cast()) };
    0
}

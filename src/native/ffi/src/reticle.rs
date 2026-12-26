use petit_hud::{ReticleDetector, ReticleState};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    ptr, slice,
};

/// # Safety
/// Both pointers must be valid for reads of len bytes during construction.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_reticle_new_v1(
    miss: *const u8,
    hit: *const u8,
    len: u32,
) -> *mut ReticleDetector {
    if miss.is_null() || hit.is_null() || len != 30 * 36 {
        return ptr::null_mut();
    }
    // SAFETY: both immutable template buffers have the checked length.
    let (miss, hit) = unsafe {
        (
            slice::from_raw_parts(miss, len as usize),
            slice::from_raw_parts(hit, len as usize),
        )
    };
    match catch_unwind(|| ReticleDetector::new(miss, hit)) {
        Ok(Some(detector)) => Box::into_raw(Box::new(detector)),
        _ => ptr::null_mut(),
    }
}

/// # Safety
/// detector is exclusively borrowed for this call. Provide len readable bytes
/// and capacity writable groups of four doubles in non-overlapping buffers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_reticle_candidates_v1(
    detector: *mut ReticleDetector,
    bgra: *const u8,
    len: u32,
    out: *mut f64,
    capacity: u32,
) -> i32 {
    if detector.is_null()
        || bgra.is_null()
        || len != 1280 * 720 * 4
        || (capacity != 0 && out.is_null())
    {
        return -1;
    }
    // SAFETY: exclusive handle and immutable image provided by caller.
    let (detector, frame) = unsafe { (&mut *detector, slice::from_raw_parts(bgra, len as usize)) };
    let Ok(found) = catch_unwind(AssertUnwindSafe(|| detector.candidates(frame))) else {
        return -1;
    };
    if !found.is_empty() && found.len() <= capacity as usize {
        // SAFETY: the candidate count is bounded by the number of input pixels.
        let dst = unsafe { slice::from_raw_parts_mut(out.cast::<[f64; 4]>(), found.len()) };
        for (slot, item) in dst.iter_mut().zip(&found) {
            let state = match item.state {
                ReticleState::Unknown => 0.,
                ReticleState::Miss => 1.,
                ReticleState::Hit => 2.,
                ReticleState::Red => 3.,
            };
            *slot = [item.cx as f64, item.cy as f64, item.score, state];
        }
    }
    found.len() as i32
}

/// # Safety
/// Pass null or an exclusively owned handle from maapetit_reticle_new_v1 once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_reticle_free_v1(detector: *mut ReticleDetector) {
    if !detector.is_null() {
        // SAFETY: sole ownership transfers back from the caller.
        drop(unsafe { Box::from_raw(detector) });
    }
}

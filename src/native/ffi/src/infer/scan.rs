//! A paired scan completes before either session or the input can be reused.
use super::{Engine, ImageModel, record};
use petit_hud::{AREA, Tensor, VIEW_BYTES};
use petit_infer::Output;
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    time::Instant,
};

const UNAVAILABLE: i32 = -2;

fn segment(
    model: &mut ImageModel,
    view: &[u8; VIEW_BYTES],
    mask: &mut [u8; AREA],
    start: Instant,
) -> Option<[u64; 4]> {
    let now = || start.elapsed().as_nanos() as u64;
    let queued = now();
    let input: &mut Tensor = model
        .session
        .input_mut()?
        .as_chunks_mut::<AREA>()
        .0
        .try_into()
        .ok()?;
    petit_hud::preprocess_shore(view, input);
    let prepared = now();
    let scores = model.run()?;
    let inferred = now();
    petit_hud::shore_mask(scores.as_chunks::<AREA>().0.try_into().ok()?, mask);
    Some([queued, prepared, inferred, now()])
}

/// # Safety
/// Two distinct exclusive live sessions, one readable BGRA view, disjoint
/// writable mask and capacity rows of six floats. Optional times points to
/// five writable u64 values. Typed pointers must be aligned.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_coastal_pair_v1(
    fish: *mut ImageModel,
    coast: *mut ImageModel,
    data: *const u8,
    len: u32,
    out: *mut f32,
    capacity: u32,
    mask: *mut u8,
    mask_len: u32,
    times: *mut u64,
) -> i32 {
    if fish.is_null()
        || coast.is_null()
        || fish == coast
        || data.is_null()
        || len as usize != VIEW_BYTES
        || (capacity != 0 && out.is_null())
        || mask.is_null()
        || mask_len as usize != AREA
    {
        return -1;
    }
    // SAFETY: sizes checked above, distinct buffers and sessions by contract.
    let (fish, coast, view, mask) = unsafe {
        (
            &mut *fish,
            &mut *coast,
            &*data.cast::<[u8; VIEW_BYTES]>(),
            &mut *mask.cast::<[u8; AREA]>(),
        )
    };
    let Engine::Detector(detector) = &mut fish.session else {
        return UNAVAILABLE;
    };
    if !detector.is_accelerated() || !matches!(coast.session, Engine::Nnapi(_)) {
        return UNAVAILABLE;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let start = Instant::now();
        if petit_hud::fish_rgb(view, detector.input_mut()).is_none() {
            return -1;
        }
        let ready = Instant::now();
        let mut resolved = None;
        let Some((shore, scores)) = detector.run_during(
            Output::BoxesAbove(petit_hud::FISH_SCORE_FLOOR),
            || segment(coast, view, mask, start),
            |ok| resolved = Some((Instant::now(), ok)),
        ) else {
            return UNAVAILABLE;
        };
        let (Some(stages), Some((end, ok))) = (shore, resolved) else {
            return -1;
        };
        if let Some(costs) = &mut fish.profile {
            if ok {
                record(costs, 3, "NNAPI_overlap", "NNAPI_overlap", end - ready);
                record(costs, 1, "Decode", "Decode", end.elapsed());
            } else {
                record(costs, 2, "CPU_fallback", "CPU_fallback", end.elapsed());
            }
        }
        if !times.is_null() {
            // SAFETY: the host supplies five disjoint, aligned u64 slots.
            unsafe {
                times.copy_from_nonoverlapping(stages.as_ptr(), stages.len());
                times.add(4).write((end - start).as_nanos() as u64);
            }
        }
        // SAFETY: scores live through this call, out follows the same row contract.
        unsafe {
            crate::detection::maapetit_fish_boxes_v1(
                scores.as_ptr(),
                scores.len() as u32,
                out,
                capacity,
            )
        }
    }))
    .unwrap_or(-1)
}

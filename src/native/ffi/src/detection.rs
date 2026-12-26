use petit_hud::{FishOutput, Label, ReticleState};
use std::{panic::catch_unwind, slice};

/// Returns the required row count, or -1 on error. Short buffers are untouched.
///
/// # Safety
/// Provide len readable floats and capacity writable rows of six floats
/// (x, y, w, h, score, gold), aligned and disjoint for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_fish_boxes_v1(
    input: *const f32,
    len: u32,
    out: *mut f32,
    capacity: u32,
) -> i32 {
    if len as usize != size_of::<FishOutput>() / size_of::<f32>()
        || input.is_null()
        || (capacity != 0 && out.is_null())
    {
        return -1;
    }
    // SAFETY: checked model length and caller-provided readable storage.
    let output = unsafe { &*input.cast::<FishOutput>() };
    let Ok(boxes) = catch_unwind(|| petit_hud::detect_fish(output)) else {
        return -1;
    };
    if !boxes.is_empty() && boxes.len() <= capacity as usize {
        // SAFETY: at most one row per anchor, within the caller's capacity.
        let rows = unsafe { slice::from_raw_parts_mut(out.cast::<[f32; 6]>(), boxes.len()) };
        for (row, b) in rows.iter_mut().zip(&boxes) {
            let [x, y, w, h] = b.bounds;
            *row = [x, y, w, h, b.score, f32::from(b.gold)];
        }
    }
    boxes.len() as i32
}

pub(crate) const FACING_LEFT: u32 = 256;
pub(crate) const FACING_RIGHT: u32 = 512;

/// Heading flags for one tightly cropped non-gold fish, zero if uncertain.
///
/// # Safety
/// Supply at least len bytes of readable packed BGRA.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_fish_heading_v1(
    bgra: *const u8,
    len: u32,
    width: u32,
    height: u32,
) -> u32 {
    if bgra.is_null() || len > 1280 * 720 * 4 {
        return 0;
    }
    // SAFETY: the caller supplies len bytes for the duration of this call.
    let pixels = unsafe { slice::from_raw_parts(bgra, len as usize) };
    match petit_hud::fish_heading(pixels, width as usize, height as usize) {
        Some(petit_hud::Heading::Left) => FACING_LEFT,
        Some(petit_hud::Heading::Right) => FACING_RIGHT,
        None => 0,
    }
}

/// Proposal and result use candidate state codes. Zero result rejects the
/// proposal. Labels follow reticle_cls order. Invalid codes return -1.
#[unsafe(no_mangle)]
pub extern "C" fn maapetit_reticle_decide_v1(state: i32, label: i32, confidence: f64) -> i32 {
    let state = match state {
        0 => ReticleState::Unknown,
        1 => ReticleState::Miss,
        2 => ReticleState::Hit,
        3 => ReticleState::Red,
        _ => return -1,
    };
    let label = match label {
        0 => Label::None,
        1 => Label::Miss,
        2 => Label::Solid,
        3 => Label::Red,
        _ => return -1,
    };
    match petit_hud::classify_reticle(state, label, confidence) {
        None => 0,
        Some(ReticleState::Miss) => 1,
        Some(ReticleState::Hit) => 2,
        Some(ReticleState::Red) => 3,
        Some(ReticleState::Unknown) => -1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_buffers_report_rows_without_partial_writes() {
        let mut input = [0.; 6 * 5040];
        for (plane, pair) in input.as_chunks_mut::<5040>().0.iter_mut().zip([
            [320., 120.],
            [222., 222.],
            [3., 4.],
            [6., 7.],
            [0., 0.8],
            [0.4, 0.],
        ]) {
            plane[..2].copy_from_slice(&pair);
        }
        let mut rows = [[-1.; 6]; 2];
        // SAFETY: both arrays cover all advertised elements for each call.
        let run = |rows: &mut [[f32; 6]]| unsafe {
            maapetit_fish_boxes_v1(
                input.as_ptr(),
                input.len() as u32,
                rows.as_mut_ptr().cast(),
                rows.len() as u32,
            )
        };
        assert_eq!(run(&mut rows[..1]), 2);
        assert_eq!(rows, [[-1.; 6]; 2]);
        assert_eq!(run(&mut rows), 2);
        assert_eq!(rows[0], [637., 414., 6., 12., 0.4, 1.]);
        assert_eq!(rows[1], [236., 413., 8., 14., 0.8, 0.]);
    }
}

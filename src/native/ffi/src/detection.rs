use petit_hud::{
    detection::{self, FishOutput, Label},
    reticle::State,
};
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
    let Ok(boxes) = catch_unwind(|| detection::fish(output)) else {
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

#[unsafe(no_mangle)]
pub extern "C" fn maapetit_fish_overlaps_v1(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    ox: f32,
    oy: f32,
    ow: f32,
    oh: f32,
) -> i32 {
    i32::from(detection::overlaps([x, y, w, h], [ox, oy, ow, oh]))
}

/// Proposal and result use candidate state codes. Zero result rejects the
/// proposal. Labels follow reticle_cls order. Invalid codes return -1.
#[unsafe(no_mangle)]
pub extern "C" fn maapetit_reticle_decide_v1(state: i32, label: i32, confidence: f64) -> i32 {
    let state = match state {
        0 => State::Unknown,
        1 => State::Miss,
        2 => State::Hit,
        3 => State::Red,
        _ => return -1,
    };
    let label = match label {
        0 => Label::None,
        1 => Label::Miss,
        2 => Label::Solid,
        3 => Label::Red,
        _ => return -1,
    };
    match detection::reticle(state, label, confidence) {
        None => 0,
        Some(State::Miss) => 1,
        Some(State::Hit) => 2,
        Some(State::Red) => 3,
        Some(State::Unknown) => -1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_buffers_report_rows_without_partial_writes() {
        let mut input = [0.; 6 * 5040];
        for (plane, pair) in input.chunks_exact_mut(5040).zip([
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

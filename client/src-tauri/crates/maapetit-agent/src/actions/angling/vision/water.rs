use crate::actions::template::hsv;
use image::GrayImage;
use imageproc::{
    distance_transform::Norm,
    morphology::{close, open},
    region_labelling::{connected_components, Connectivity},
};
use petit_hud::{Tensor, AREA};

pub(super) fn coast(logits: &Tensor) -> Vec<u8> {
    let mut mask = vec![0; AREA];
    petit_hud::desktop_shore_mask(
        logits,
        mask.as_mut_slice()
            .try_into()
            .expect("fixed coast mask length"),
    );
    mask
}

/// The network mask is enlarged with nearest-neighbour sampling. Every
/// fourth network row covers three desktop rows, the others cover four.
pub(super) fn open_sea(mask: &[u8]) -> bool {
    let mut pixels = 0;
    for (row, cells) in mask.as_chunks::<320>().0.iter().enumerate() {
        let height = if row % 4 == 3 { 3 } else { 4 };
        pixels += cells.iter().filter(|&&c| c == 1).count() * 4 * height;
        if pixels >= 8000 {
            return true;
        }
    }
    false
}

/// Compare the water in each half of the desktop's 110..600 band.
/// Weight partial rows exactly as nearest-neighbour enlargement does.
fn halves(mask: &[u8]) -> [usize; 2] {
    let mut area = [0usize; 2];
    for (row, cells) in mask
        .as_chunks::<320>()
        .0
        .iter()
        .enumerate()
        .take(160)
        .skip(29)
    {
        let top = (row * 15).div_ceil(4).max(110);
        let height = ((row + 1) * 15).div_ceil(4) - top;
        for (count, half) in area.iter_mut().zip(cells.as_chunks::<160>().0) {
            *count += half.iter().filter(|&&c| c == 1).count() * height * 4;
        }
    }
    area
}

pub(super) fn ocean_ratio(mask: &[u8]) -> f64 {
    let [left, right] = halves(mask);
    (left + right) as f64 / (1280. * 490.)
}

pub(super) fn ocean_left(mask: &[u8]) -> Option<bool> {
    let area = halves(mask);
    (area[0].max(area[1]) * 25 >= 640 * 490).then_some(area[0] >= area[1])
}

/// Test the same 22 px near-shore buffer as a 3×3 L2 distance transform.
/// Only the nearest pixel of each water cell can matter. The shortest
/// route costs 0.955 per straight step and 1.3693 per diagonal step.
pub(super) fn near_sea(mask: &[u8], [x, y]: [f64; 2]) -> bool {
    let x = (x.round_ties_even() as usize).min(1279);
    let y = (y.round_ties_even() as usize).min(719);
    let rows = y.saturating_sub(23) * 4 / 15..=(y + 23).min(719) * 4 / 15;
    let cols = x.saturating_sub(23) / 4..=(x + 23).min(1279) / 4;
    for row in rows {
        let top = (row * 15).div_ceil(4);
        let bottom = ((row + 1) * 15).div_ceil(4) - 1;
        let dy = y.abs_diff(y.clamp(top, bottom));
        for col in cols.clone() {
            if mask[row * 320 + col] == 1 {
                let dx = x.abs_diff(x.clamp(4 * col, 4 * col + 3));
                if 9550 * dx.abs_diff(dy) + 13693 * dx.min(dy) <= 220_000 {
                    return true;
                }
            }
        }
    }
    false
}

fn components(mask: &mut GrayImage, foreground: u8, min_size: usize) {
    let labels = connected_components(mask, Connectivity::Eight, image::Luma([255 - foreground]));
    let mut counts = vec![(0usize, false); 1];
    for (x, y, label) in labels.enumerate_pixels() {
        let id = label[0] as usize;
        if id == 0 {
            continue;
        }
        if id >= counts.len() {
            counts.resize(id + 1, (0, false));
        }
        counts[id].0 += 1;
        counts[id].1 |= x == 0 || x == 319 || y == 0 || y == 191;
    }
    for (p, &id) in mask.iter_mut().zip(labels.as_raw()) {
        let (size, edge) = counts[id as usize];
        if id != 0 && size < min_size && (foreground != 0 || !edge) {
            *p = 255 - foreground;
        }
    }
}

pub(super) fn bazaar<const CHANNELS: usize>(view: &[u8]) -> Vec<u8> {
    // Each 320×192 model cell covers 15 reference pixels. Use the canal
    // and periwinkle deck bands, then remove small disconnected regions.
    let mut canal = GrayImage::new(320, 192);
    let mut deck = GrayImage::new(320, 192);
    let pixels = view.as_chunks::<CHANNELS>().0;
    for y in 0..192 {
        let row = (2 * y + 1) * 720 / 384;
        for x in 0..320 {
            let pixel = pixels[row * 1280 + 4 * x + 2];
            let [b, g, r] = [pixel[0], pixel[1], pixel[2]].map(i32::from);
            let [h, s, v] = hsv(r, g, b);
            let i = y * 320 + x;
            if row >= 72 && (92..=110).contains(&h) && s >= 190 && r <= 22 && v >= 48 {
                canal.as_mut()[i] = 255;
            } else if row >= 85
                && (112..=123).contains(&h)
                && (68..=208).contains(&s)
                && v >= 142
                && r >= 48
            {
                deck.as_mut()[i] = 255;
            }
        }
    }
    let mut canal = open(&canal, Norm::L1, 1);
    components(&mut canal, 255, 367);
    let mut canal = close(&canal, Norm::L2, 3);
    // Shadows and rings make small enclosed holes inside the canal.
    components(&mut canal, 0, 1467);
    let mut deck = close(&deck, Norm::L2, 2);
    components(&mut deck, 255, 667);
    canal
        .iter()
        .zip(deck.iter())
        .map(|(&w, &d)| if d != 0 { 2 } else { u8::from(w != 0) })
        .collect()
}

pub(super) fn at(mask: &[u8], x: f32, y: f32) -> u8 {
    mask[(y * 192. / 720.) as usize * 320 + (x / 4.) as usize]
}

/// Reject a target in a second pond across a land bridge, or behind a
/// peninsula longer than the cast can cross.
pub(super) fn same_pond(mask: &[u8], x: f32, y: f32) -> bool {
    let (dx, dy) = (x - 640., y - 450.);
    let distance = dx.hypot(dy);
    if distance < 60. {
        return true;
    }
    let mut first = None;
    let mut phase = 0;
    let mut run = 0;
    for i in 0..32 {
        let t = 0.06 + 0.9 * i as f32 / 31.;
        let x = ((640. + dx * t) / 4.).round_ties_even() as usize;
        let y = ((450. + dy * t) * 192. / 720.).round_ties_even() as usize;
        let wet = (y.saturating_sub(2)..=(y + 2).min(191)).any(|row| {
            mask[row * 320 + x.saturating_sub(2)..=row * 320 + (x + 2).min(319)].contains(&1)
        });
        if wet {
            first.get_or_insert(t);
        }
        if wet == (phase != 1) {
            run += 1;
            if run >= [2, 3, 2][phase] {
                phase += 1;
                if phase == 3 {
                    return false;
                }
                run = 0;
            }
        } else {
            run = 0;
        }
    }
    first.is_some_and(|t| t * distance <= 180.)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ocean_side_ignores_hud_piers_and_the_bottom_of_the_frame() {
        let mut mask = vec![0; AREA];
        mask[..29 * 320].fill(1);
        mask[160 * 320..].fill(1);
        assert_eq!(ocean_left(&mask), None);
        assert_eq!(ocean_ratio(&mask), 0.);
        for row in mask.as_chunks_mut::<320>().0.iter_mut().skip(30).take(100) {
            row[..160].fill(2);
            row[160..].fill(1);
        }
        assert_eq!(ocean_left(&mask), Some(false));
        mask.fill(1);
        assert_eq!(ocean_left(&mask), Some(true));
        mask[29 * 320] = 0;
        assert_eq!(ocean_left(&mask), Some(false));
        // Network row 29 covers 109..113 and only three rows enter the band.
        assert_eq!(ocean_ratio(&mask), (1280. * 490. - 12.) / (1280. * 490.));
    }

    #[test]
    fn nearshore_buffer_uses_desktop_distance_and_ignores_piers() {
        let mut mask = vec![0; AREA];
        mask[3 * 320 + 50] = 1; // x 200..203, y 12..14
        assert!(!open_sea(&mask));
        assert!(near_sea(&mask, [226., 14.]));
        assert!(!near_sea(&mask, [227., 14.]));
        assert!(near_sea(&mask, [219., 30.]));
        assert!(!near_sea(&mask, [219., 31.]));
        mask.fill(2);
        assert!(!near_sea(&mask, [203., 14.]));
        assert!(!open_sea(&mask));
        mask[..320].fill(1);
        mask[320..500].fill(1);
        assert!(open_sea(&mask));
        mask[499] = 2;
        assert!(!open_sea(&mask));
        mask[191 * 320 + 319] = 1;
        assert!(near_sea(&mask, [1279.5, 719.5]));
    }
    #[test]
    fn reject_crossing_islands_and_wide_banks() {
        let mut mask = vec![1; AREA];
        assert!(same_pond(&mask, 1080., 450.));
        for row in mask.as_chunks_mut::<320>().0 {
            row[190..218].fill(0);
        }
        assert!(!same_pond(&mask, 1080., 450.));
        assert!(same_pond(&mask, 730., 450.));
        for row in mask.as_chunks_mut::<320>().0 {
            row[160..218].fill(0);
        }
        assert!(!same_pond(&mask, 1080., 450.));
    }
    #[test]
    fn canal_keeps_fish_holes_but_excludes_bridge_deck() {
        let mut image = vec![[0u8; 4]; 1280 * 720];
        for y in 130..430 {
            image[y * 1280 + 120..y * 1280 + 1160].fill([190, 120, 10, 255]);
            image[y * 1280 + 800..y * 1280 + 930].fill([200, 90, 90, 255]);
        }
        for y in 290..320 {
            image[y * 1280 + 515..y * 1280 + 565].fill([10; 4]);
        }
        let mask = bazaar::<4>(image.as_flattened());
        assert_eq!(at(&mask, 540., 305.), 1);
        assert_eq!(at(&mask, 880., 305.), 2);
        assert_eq!(at(&mask, 100., 305.), 0);
    }
}

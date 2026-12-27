//! Segmentation and geometry of the desktop model's 320x192 semantic map.
const WIDTH: usize = 320;
const HEIGHT: usize = 192;
pub const AREA: usize = WIDTH * HEIGHT;
pub const VIEW_BYTES: usize = 1280 * 720 * 4;
pub type Tensor = [[f32; AREA]; 3];

// Each output row spans 15 quarter-rows, and each column spans four pixels.
pub(super) const OVERLAP: [&[u8]; 4] = [
    &[4, 4, 4, 3],
    &[1, 4, 4, 4, 2],
    &[2, 4, 4, 4, 1],
    &[3, 4, 4, 4],
];

/// INTER_AREA in byte space, then planar RGB. Preserve ties-to-even.
pub fn preprocess(view: &[u8; VIEW_BYTES], out: &mut Tensor) {
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        // SAFETY: checked NEON support above.
        unsafe {
            crate::planar::shore(view, out);
        }
        return;
    }
    scalar_preprocess(view, out);
}

pub(super) fn scalar_preprocess(view: &[u8; VIEW_BYTES], [red, green, blue]: &mut Tensor) {
    let (rows, _) = view.as_chunks::<{ 1280 * 4 }>();
    for y in 0..HEIGHT {
        let top = y * 15 / 4;
        let mut sums = [[0.0_f32; 3]; WIDTH];
        for (row, &quarters) in rows[top..].iter().zip(OVERLAP[y % 4]) {
            let weight = f32::from(quarters) / 15.0 * 0.25;
            for (sum, pixels) in sums.iter_mut().zip(row.as_chunks::<16>().0) {
                for c in 0..3 {
                    let total = u16::from(pixels[c])
                        + u16::from(pixels[c + 4])
                        + u16::from(pixels[c + 8])
                        + u16::from(pixels[c + 12]);
                    sum[c] += f32::from(total) * weight;
                }
            }
        }
        for (x, [b, g, r]) in sums.into_iter().enumerate() {
            let i = y * WIDTH + x;
            red[i] = r.round_ties_even() / 255.0;
            green[i] = g.round_ties_even() / 255.0;
            blue[i] = b.round_ties_even() / 255.0;
        }
    }
}

fn classify(land: f32, sea: f32, pier: f32) -> u8 {
    if pier > land && pier > sea {
        2
    } else if sea > land {
        1
    } else {
        0
    }
}

/// Keep the touch detector's argmax and its tie-breaking order.
pub fn mask(input: &Tensor, out: &mut [u8; AREA]) {
    open(input, out, classify);
}

/// Desktop AI requires a softmax probability of at least one half.
/// A narrow plurality at a sand/pier/water junction is not a shore.
pub fn desktop_mask(input: &Tensor, out: &mut [u8; AREA]) {
    open(input, out, |land, sea, pier| {
        let (label, best, other) = if sea >= pier {
            (1, sea, pier)
        } else {
            (2, pier, sea)
        };
        if best < land {
            return 0;
        }
        // If both alternatives contribute at most half the winning
        // weight, the threshold holds without calculating exponentials.
        if best - land.max(other) >= std::f32::consts::LN_2
            || (land - best).exp() + (other - best).exp() <= 1.
        {
            label
        } else {
            0
        }
    });
}

/// Open sea and pier independently with OpenCV's 3x3 ellipse (a cross).
/// A surviving center paints its entire cross. These crosses are subsets
/// of the original class, so different labels can never overwrite each other.
fn open([land, sea, pier]: &Tensor, out: &mut [u8; AREA], classify: impl Fn(f32, f32, f32) -> u8) {
    let mut rows = [[0_u8; WIDTH]; 3];
    out.fill(0);
    // Keep one row of lookahead. Clip the cross at the image edges.
    for next in 0..=HEIGHT {
        if next < HEIGHT {
            for (x, label) in rows[next % 3].iter_mut().enumerate() {
                let i = next * WIDTH + x;
                *label = classify(land[i], sea[i], pier[i]);
            }
        }
        let Some(y) = next.checked_sub(1) else {
            continue;
        };
        let above = y.saturating_sub(1);
        let below = next.min(HEIGHT - 1);
        let line = &rows[y % 3];
        for (x, &label) in line.iter().enumerate() {
            let left = x.saturating_sub(1);
            let right = (x + 1).min(WIDTH - 1);
            if label != 0
                && line[left] == label
                && line[right] == label
                && rows[above % 3][x] == label
                && rows[below % 3][x] == label
            {
                out[above * WIDTH + x] = label;
                out[y * WIDTH + left..=y * WIDTH + right].fill(label);
                out[below * WIDTH + x] = label;
            }
        }
    }
}

pub struct Coast {
    pub normal: [f32; 2],
    pub distance: f32,
    /// Deck centroid projected along the leftward shoreline tangent.
    pub pier_offset: Option<f32>,
}

pub fn measure(mask: &[u8]) -> Option<Coast> {
    boundaries(mask).0
}

/// Local boundary of the combined water and deck, relative to the avatar.
/// A ramp can completely obscure the sea while its edge remains visible.
pub struct Edge {
    pub normal: [f32; 2],
    pub distance: f32,
}

pub fn boundaries(mask: &[u8]) -> (Option<Coast>, Option<Edge>) {
    shoreline(mask, None)
}

/// The distant strip above a ramp can be grass misclassified as ocean.
/// Check it in the original 1280x576 BGRA capture before steering.
pub fn touch_boundaries(mask: &[u8], pixels: &[u8]) -> (Option<Coast>, Option<Edge>) {
    let image = (pixels.len() == 1280 * 576 * 4).then_some(pixels.as_chunks::<4>().0);
    let pair = shoreline(mask, image);
    if pair.0.is_none() && pair.1.is_none() && mask.len() == AREA {
        return (None, image.and_then(outer_edge));
    }
    pair
}

/// A pier can fill the model's 16:9 crop even while the sea is still
/// visible in the uncropped corner. Use a one-sided strip for a bounded
/// detour only. A color sample alone must never make a cast possible.
fn outer_edge(image: &[[u8; 4]]) -> Option<Edge> {
    let side = |right: bool| {
        let mut count = 0;
        let mut rows = 0;
        let (mut x, mut y) = (0, 0);
        // Work below the top icon bar and above the joystick and rod.
        for row in 14..50 {
            let start = count;
            for col in 0..44 {
                let u = if right { 319 - col } else { col };
                let [b, g, r, _] = image[(4 * row + 2) * 1280 + 4 * u + 2].map(i16::from);
                if b >= 102 && g >= 55 && r <= 46 && b + 8 >= g && g - r >= 44 && b - r >= 64 {
                    count += 1;
                    x += u;
                    y += row;
                }
            }
            rows += i32::from(count - start >= 8);
        }
        (count, rows, x, y)
    };
    let left = side(false);
    let right = side(true);
    let (best, other) = if left.0 > right.0 {
        (left, right)
    } else {
        (right, left)
    };
    let (count, rows, x, y) = best;
    if count < 300 || rows < 18 || count < 3 * other.0 {
        return None;
    }
    // Player is at (640,336) in the full-width frame. Keep the same
    // geometry as the 320x192 label map (3.2x3 source pixels per cell).
    let dx = (x as f32 / count as f32 + 0.5 - 160.) * 1.25;
    let dy = (y as f32 / count as f32 + 0.5 - 84.) * 4. / 3.;
    let len = dx.hypot(dy);
    Some(Edge {
        normal: [dx / len, dy / len],
        distance: len / HEIGHT as f32,
    })
}

fn shoreline(mask: &[u8], image: Option<&[[u8; 4]]>) -> (Option<Coast>, Option<Edge>) {
    if mask.len() != AREA {
        return (None, None);
    }
    let (mut dx_sum, mut dy_sum, mut nearby, mut deck, mut gap) = (0, 0, 0, 0, 20000);
    let (mut nx, mut ny, mut ocean, mut land, mut pier) = (0., 0., 0, 0, 0);
    let (mut visible_pier, mut px, mut py) = (0, 0., 0.);
    let mut closest = 20000;
    for y in (6_i32..186).step_by(2) {
        for x in (22_i32..298).step_by(2) {
            let (dx, dy) = (x - 160, y - 112);
            let d = dx * dx + dy * dy;
            if d > 110 * 110 {
                continue;
            }
            let label = mask[(y * 320 + x) as usize];
            if d <= 82 * 82 && matches!(label, 1 | 2) {
                nearby += 1;
                deck += i32::from(label == 2);
                gap = gap.min(d);
                dx_sum += dx;
                dy_sum += dy;
            }
            match label {
                1 => {
                    ocean += 1;
                    nx += dx as f32;
                    ny += dy as f32;
                    closest = closest.min(d);
                }
                2 => {
                    visible_pier += 1;
                    px += dx as f32;
                    py += dy as f32;
                    if d < 64 * 64 {
                        pier += 1;
                    } else {
                        land += 1;
                    }
                }
                _ => land += 1,
            }
        }
    }
    // Reject small patches and views from the middle of the deck. The
    // open water at the far corners must not pull the tangent off the ramp.
    let edge_len = (dx_sum as f32).hypot(dy_sum as f32);
    let edge = (deck >= 230 && land >= 350 && edge_len > 18. * nearby as f32).then(|| Edge {
        normal: [dx_sum as f32 / edge_len, dy_sum as f32 / edge_len],
        distance: (gap as f32).sqrt() / HEIGHT as f32,
    });
    let len = nx.hypot(ny);
    if land < 350 {
        return (None, edge);
    }
    if ocean < 175 {
        // Walking around a long ramp can leave the sea in the upper
        // corner, entirely outside the local steering disk.
        let distant = if edge.is_none() && closest > 64 * 64 {
            distant_coast(mask, image)
        } else {
            None
        };
        return (distant, edge);
    }
    if len < 12. * ocean as f32 {
        return (None, edge);
    }
    (
        Some(Coast {
            normal: [nx / len, ny / len],
            distance: (closest as f32).sqrt() / 192.,
            // Near a pier entrance the deck can obscure most of the sea
            // before it reaches the avatar's immediate surroundings.
            pier_offset: (pier > 390 || (visible_pier > 900 && ocean < 350))
                .then(|| (px * ny - py * nx) / (len * visible_pier as f32 * 192.)),
        }),
        edge,
    )
}

/// Only accept a substantial, one-sided stretch of distant water. Do not
/// infer a coast from isolated specks, opposing corners or an old bearing.
fn distant_coast(mask: &[u8], image: Option<&[[u8; 4]]>) -> Option<Coast> {
    let (mut grass, mut blue) = (0, 0);
    let (mut x, mut y, mut count, mut closest) = (0, 0, 0, i32::MAX);
    for row in (0_i32..186).step_by(2) {
        for col in (22_i32..298).step_by(2) {
            if mask[row as usize * WIDTH + col as usize] == 1 {
                let (dx, dy) = (col - 160, row - 112);
                x += dx;
                y += dy;
                count += 1;
                if let Some(image) = image {
                    // The model sees the center 1024x576. Sample the center
                    // of the same cell without constructing another view.
                    let u = 128 + (col as usize * 16 + 8) / 5;
                    let v = 3 * row as usize + 1;
                    let [b, g, r, _] = image[v * 1280 + u].map(i16::from);
                    grass += i32::from(g - b >= 18 && g - r >= 24);
                    blue += i32::from(b + 10 >= g && b - r >= 32 && g - r >= 15);
                }
                closest = closest.min(dx * dx + dy * dy);
            }
        }
    }
    let len = (x as f32).hypot(y as f32);
    // Keep the original area requirement for neutral lighting. The narrow
    // view just past a deck needs corroborating blue pixels, and a green
    // majority vetoes even a large mask.
    let enough = count >= 175 || (count >= 100 && blue * 4 >= count * 3);
    (enough && grass * 2 < count && len > 86. * count as f32).then(|| Coast {
        normal: [x as f32 / len, y as f32 / len],
        distance: (closest as f32).sqrt() / HEIGHT as f32,
        pier_offset: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn area_resize_splits_a_source_row_before_rgb_normalization() {
        let mut view = vec![0; VIEW_BYTES];
        let offset = 3 * 1280 * 4;
        for pixel in view[offset..offset + 16].as_chunks_mut::<4>().0 {
            pixel.copy_from_slice(&[30, 60, 128, 255]);
        }
        let mut input = vec![0.; 3 * AREA];
        let tensor: &mut Tensor = input.as_chunks_mut::<AREA>().0.try_into().unwrap();
        preprocess(view.as_slice().try_into().unwrap(), tensor);
        assert_eq!(tensor[0][0], 26. / 255.);
        assert_eq!(tensor[0][WIDTH], 9. / 255.);
        assert_eq!(tensor[1][0], 12. / 255.);
        assert_eq!(tensor[2][0], 6. / 255.);
    }

    #[test]
    fn tied_logits_prefer_land_then_sea() {
        assert_eq!(classify(1., 1., 1.), 0);
        assert_eq!(classify(1., 0., 1.), 0);
        assert_eq!(classify(0., 1., 1.), 1);
    }

    #[test]
    fn a_weak_plurality_between_pier_and_sea_is_uncertain_on_desktop() {
        let mut logits = vec![0.; AREA * 3];
        let t: &mut Tensor = logits.as_chunks_mut::<AREA>().0.try_into().unwrap();
        let [_, sea, pier] = t;
        sea.fill(0.3);
        pier.fill(0.2);
        sea[..8 * WIDTH].fill(1.4);
        pier[12 * WIDTH..15 * WIDTH].fill(0.9);
        // A stronger pier prediction can pass with a margin smaller
        // than ln(2) when land is sufficiently unlikely.
        let mut out = [0; AREA];
        desktop_mask(t, &mut out);
        assert_eq!([out[0], out[10 * WIDTH], out[13 * WIDTH]], [1, 0, 2]);
        mask(t, &mut out);
        assert_eq!(out[10 * WIDTH], 1);
    }

    #[test]
    fn opening_clips_at_edges_and_keeps_classes_separate() {
        let mut logits = vec![0.; 3 * AREA];
        let last = AREA - 1;
        for i in [0, 1, WIDTH, 5 * WIDTH + 5] {
            logits[AREA + i] = 1.;
        }
        for i in [
            last,
            last - 1,
            last - WIDTH,
            5 * WIDTH + 4,
            5 * WIDTH + 6,
            4 * WIDTH + 5,
            6 * WIDTH + 5,
        ] {
            logits[2 * AREA + i] = 1.;
        }
        let mut out = [255; AREA];
        mask(logits.as_chunks::<AREA>().0.try_into().unwrap(), &mut out);
        assert_eq!(out.iter().filter(|&&v| v != 0).count(), 6);
        assert_eq!([out[0], out[1], out[WIDTH]], [1; 3]);
        assert_eq!([out[last], out[last - 1], out[last - WIDTH]], [2; 3]);
    }

    #[test]
    fn mirroring_a_narrow_channel_reverses_the_pier_offset() {
        let mut mask = vec![0; 320 * 192];
        let rows = mask.as_chunks_mut::<320>().0;
        for row in &mut rows[..20] {
            row[116..204].fill(1);
        }
        for row in &mut rows[40..160] {
            row[..96].fill(2);
        }
        assert!(measure(&mask).unwrap().pier_offset.unwrap() > 0.3);
        for row in mask.as_chunks_mut::<320>().0 {
            row.reverse();
        }
        assert!(measure(&mask).unwrap().pier_offset.unwrap() < -0.3);
    }

    #[test]
    fn a_ramp_can_hide_the_sea_without_hiding_its_local_edge() {
        let mut mask = vec![0; AREA];
        let rows = mask.as_chunks_mut::<WIDTH>().0;
        for row in &mut rows[..116] {
            row[45..136].fill(2);
        }
        let (coast, edge) = boundaries(&mask);
        assert!(coast.is_none());
        let edge = edge.unwrap();
        assert!(edge.normal[0] < -0.7 && edge.normal[1] < 0.);
        assert!((0.12..0.15).contains(&edge.distance));
        mask.fill(2);
        assert!(boundaries(&mask).1.is_none());
        mask.fill(0);
        mask[..WIDTH * 82].fill(1);
        mask[WIDTH * 82..WIDTH * 84].fill(2);
        assert!(boundaries(&mask).1.is_none());
    }

    #[test]
    fn a_distant_corner_can_guide_us_back_after_passing_a_long_ramp() {
        let mut mask = vec![0; AREA];
        for row in &mut mask.as_chunks_mut::<WIDTH>().0[6..40] {
            row[30..90].fill(1);
        }
        let coast = measure(&mask).unwrap();
        assert!(coast.normal[0] < -0.6 && coast.normal[1] < -0.6);
        assert!(coast.distance > 0.5);
        // After a camera turn a distant sea can shrink to a narrow
        // horizontal strip, just 200 samples along the top edge.
        mask.fill(0);
        for row in &mut mask.as_chunks_mut::<WIDTH>().0[0..8] {
            row[110..210].fill(1);
        }
        let straight = measure(&mask).unwrap();
        assert!(straight.normal[1] < -0.99 && straight.distance > 0.5);
        mask.fill(0);
        for row in &mut mask.as_chunks_mut::<WIDTH>().0[6..40] {
            row[30..90].fill(0);
            row[30..40].fill(1);
        }
        assert!(measure(&mask).is_none());
    }

    #[test]
    fn a_one_sided_sea_outside_the_model_crop_can_guide_a_detour_only() {
        let mask = [0; AREA];
        let mut view = vec![0; 1280 * 576 * 4];
        let fill = |frame: &mut [u8], right: bool, color: [u8; 4]| {
            for row in &mut frame.as_chunks_mut::<5120>().0[64..168] {
                let x = if right { 1184 } else { 0 };
                row.as_chunks_mut::<4>().0[x..x + 96].fill(color);
            }
        };
        fill(&mut view, true, [90, 125, 30, 255]);
        assert!(touch_boundaries(&mask, &view).1.is_none());
        fill(&mut view, true, [130, 97, 7, 255]);
        let (coast, edge) = touch_boundaries(&mask, &view);
        assert!(coast.is_none());
        let edge = edge.unwrap();
        assert!(edge.normal[0] > 0.85 && edge.normal[1] < 0.);
        fill(&mut view, false, [130, 97, 7, 255]);
        assert!(touch_boundaries(&mask, &view).1.is_none());
    }

    #[test]
    fn distinguish_a_strip_beyond_a_ramp_from_grass_during_a_sweep() {
        let mut mask = vec![0; AREA];
        for row in &mut mask.as_chunks_mut::<WIDTH>().0[..10] {
            row[154..176].fill(1);
            row[202..224].fill(1);
        }
        let mut frame = vec![0; 1280 * 576 * 4];
        let paint = |pixels: &mut [u8], color: [u8; 4]| {
            pixels.as_chunks_mut::<{ 1280 * 4 }>().0[..72]
                .iter_mut()
                .for_each(|row| row.as_chunks_mut::<4>().0.fill(color));
        };
        assert!(measure(&mask).is_none());
        assert!(touch_boundaries(&mask, &frame).0.is_none());
        paint(&mut frame, [138, 102, 28, 255]);
        let coast = touch_boundaries(&mask, &frame).0.unwrap();
        assert!(coast.normal[0] > 0. && coast.normal[1] < -0.85);
        assert!(coast.distance > 0.5);
        mask.fill(0);
        for row in &mut mask.as_chunks_mut::<WIDTH>().0[..16] {
            row[82..140].fill(1);
        }
        assert!(measure(&mask).is_some());
        paint(&mut frame, [87, 122, 36, 255]);
        assert!(touch_boundaries(&mask, &frame).0.is_none());
        // A low-saturation sunset by itself is not evidence of grass.
        paint(&mut frame, [146, 145, 161, 255]);
        assert!(touch_boundaries(&mask, &frame).0.is_some());
    }

    #[test]
    fn offshore_direction_and_distance_require_a_boundary() {
        let mut mask = vec![0; 320 * 192];
        assert!(measure(&mask).is_none());
        mask[..320 * 84].fill(1);
        let shore = measure(&mask).unwrap();
        assert!(shore.normal[1] < -0.99);
        assert!((0.14..0.17).contains(&shore.distance));
        mask.fill(1);
        assert!(measure(&mask).is_none());
    }
}

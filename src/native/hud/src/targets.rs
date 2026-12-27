//! Convert detections in the 1280x720 model viewport to reachable open-water
//! targets. The detector orders sightings by distance to the player.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutOfReach {
    Invalid,
    Above,
    Below,
    Distant,
    Land,
    Pier,
}

/// The first failed check in the touch adapter's targeting order.
pub fn water_target(mask: &[u8], [x, y]: [f32; 2]) -> Result<[f32; 2], OutOfReach> {
    if mask.len() != 320 * 192 || !(0.0..1280.).contains(&x) || !(0.0..720.).contains(&y) {
        return Err(OutOfReach::Invalid);
    }
    if y < 90. {
        return Err(OutOfReach::Above);
    }
    if y > 410. {
        return Err(OutOfReach::Below);
    }
    if (x - 640.).hypot(y - 420.) > 445. {
        return Err(OutOfReach::Distant);
    }
    let cell = (y * 192. / 720.) as usize * 320 + (x / 4.) as usize;
    match mask[cell] {
        1 => Ok([x / 1280., y / 720.]),
        2 => Err(OutOfReach::Pier),
        0 => Err(OutOfReach::Land),
        _ => Err(OutOfReach::Invalid),
    }
}

/// Test the same 22 px near-shore buffer as a 3×3 L2 distance transform.
/// Only the nearest pixel of each water cell can matter. The shortest
/// route costs 0.955 per straight step and 1.3693 per diagonal step.
pub fn near_sea(mask: &[u8], [x, y]: [f64; 2]) -> bool {
    if mask.len() != crate::AREA || !(0.0..1280.).contains(&x) || !(0.0..720.).contains(&y) {
        return false;
    }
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

pub fn reachable<'a>(
    mask: &'a [u8],
    centers: &'a [[f32; 2]],
) -> impl Iterator<Item = [f32; 2]> + 'a {
    centers
        .iter()
        .filter_map(move |&center| water_target(mask, center).ok())
}

#[cfg(test)]
mod tests {
    #[test]
    fn nearshore_buffer_uses_desktop_distance_and_ignores_piers() {
        use super::near_sea;
        let mut mask = vec![0; crate::AREA];
        mask[3 * 320 + 50] = 1; // x 200..203, y 12..14
        assert!(near_sea(&mask, [226., 14.]));
        assert!(!near_sea(&mask, [227., 14.]));
        assert!(near_sea(&mask, [219., 30.]));
        assert!(!near_sea(&mask, [219., 31.]));
        mask.fill(2);
        assert!(!near_sea(&mask, [203., 14.]));
        mask[191 * 320 + 319] = 1;
        assert!(near_sea(&mask, [1279.5, 719.5]));
        assert!(!near_sea(&mask, [1280., 719.5]));
    }

    #[test]
    fn skip_pier_land_and_unreachable_candidates() {
        let mut mask = vec![1; 320 * 192];
        mask[96 * 320 + 160] = 2;
        mask[96 * 320 + 161] = 0;
        let centers = [
            [640., 360.],
            [644., 360.],
            [0., 360.],
            [640., 89.],
            [640., 411.],
            [800., 360.],
        ];
        use super::{OutOfReach::*, water_target};
        let reasons: Vec<_> = centers
            .iter()
            .filter_map(|&p| water_target(&mask, p).err())
            .collect();
        assert_eq!(reasons, [Pier, Land, Distant, Above, Below]);
        assert_eq!(water_target(&mask, [640., 90.]), Ok([0.5, 0.125]));
        assert_eq!(water_target(&mask, [640., f32::NAN]), Err(Invalid));
        assert_eq!(super::reachable(&mask, &centers).next(), Some([0.625, 0.5]));
    }
}

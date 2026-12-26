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

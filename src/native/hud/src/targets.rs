//! Convert detections in the 1280x720 model viewport to reachable open-water
//! targets. The detector orders sightings by distance to the player.
pub fn reachable<'a>(
    mask: &'a [u8],
    centers: &'a [[f32; 2]],
) -> impl Iterator<Item = [f32; 2]> + 'a {
    centers.iter().filter_map(move |&[x, y]| {
        if mask.len() != 320 * 192 {
            return None;
        }
        if !(0.0..1280.).contains(&x)
            || !(90.0..=410.).contains(&y)
            || (x - 640.).hypot(y - 420.) > 445.
        {
            return None;
        }
        let cell = (y * 192. / 720.) as usize * 320 + (x / 4.) as usize;
        (mask[cell] == 1).then_some([x / 1280., y / 720.])
    })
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
        assert_eq!(super::reachable(&mask, &centers).next(), Some([0.625, 0.5]));
    }
}

//! Drag calibration for the default 2400×1080 touch layout.
pub const ROD_BUTTON: [i32; 2] = [2135, 790];

pub type Center = [f64; 2];

fn in_view([x, y]: Center) -> bool {
    (0.0..1280.0).contains(&x) && (0.0..720.0).contains(&y)
}

fn nearest_offset(ring: Center, fish: &[Center]) -> Option<Center> {
    if !in_view(ring) {
        return None;
    }
    fish.iter()
        .copied()
        .filter(|&center| in_view(center))
        .map(|[x, y]| [x - ring[0], y - ring[1]])
        .min_by(|a, b| {
            let distance = |p: &Center| p[0] * p[0] + p[1] * p[1];
            distance(a).total_cmp(&distance(b))
        })
}

/// A solid reticle can still graze a moving school. Correct visible offsets
/// before release. When the fish is occluded the reticle remains the only cue.
pub fn aligned(ring: Center, fish: &[Center]) -> bool {
    in_view(ring)
        && nearest_offset(ring, fish).is_none_or(|[dx, dy]| dx.abs() <= 32. && dy.abs() <= 70.)
}

/// Match the closest fish in the 1280×720 model view to the reticle, then
/// apply the calibrated drag in physical touch coordinates. Keep the last
/// point when either detection is missing, so release preserves the aim.
pub fn drag(point: [i32; 2], ring: Center, fish: &[Center]) -> Option<[i32; 2]> {
    let [dx, dy] = nearest_offset(ring, fish)?;
    Some([
        (f64::from(point[0]) + dx * 0.59)
            .round()
            .clamp(1910., 2350.) as i32,
        (f64::from(point[1]) + dy * 0.61).round().clamp(530., 971.) as i32,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grazing_hits_from_field_runs_need_correction() {
        assert!(!aligned([571., 280.], &[[611., 206.]]));
        assert!(!aligned([630., 230.], &[[565., 256.]]));
        assert!(aligned([630., 230.], &[[629., 164.]]));
        assert!(aligned([630., 230.], &[]));
    }

    #[test]
    fn nearest_fish_reproduces_the_field_drag() {
        let point = [2135, 790];
        let ring = [803., 348.];
        assert_eq!(
            drag(point, ring, &[[f64::NAN, 10.], [100., 230.], [646., 200.]]),
            Some([2042, 700])
        );
        assert_eq!(drag(point, ring, &[[5., 1.]]), Some([1910, 578]));
        assert_eq!(drag(point, ring, &[]), None);
    }
}

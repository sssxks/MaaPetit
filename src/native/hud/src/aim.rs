//! Drag calibration for the default 2400×1080 touch layout.
pub const ROD_BUTTON: [i32; 2] = [2135, 790];

pub type Center = [f64; 2];

fn in_view([x, y]: Center) -> bool {
    (0.0..1280.0).contains(&x) && (0.0..720.0).contains(&y)
}

fn nearest(
    ring: Center,
    targets: impl Iterator<Item = (Center, [f64; 2])>,
) -> Option<(Center, [f64; 2])> {
    if !in_view(ring) {
        return None;
    }
    targets
        .filter(|&(center, _)| in_view(center))
        .map(|([x, y], size)| ([x - ring[0], y - ring[1]], size))
        .min_by(|(a, _), (b, _)| {
            let distance = |p: &Center| p[0] * p[0] + p[1] * p[1];
            distance(a).total_cmp(&distance(b))
        })
}

fn points(fish: &[Center]) -> impl Iterator<Item = (Center, [f64; 2])> {
    fish.iter().map(|&center| (center, [0.; 2]))
}

fn centered([dx, dy]: Center) -> bool {
    dx.abs() <= 32. && dy.abs() <= 70.
}

/// A solid reticle can still graze a moving school. Correct visible offsets
/// before release. When the fish is occluded the reticle remains the only cue.
pub fn aligned(ring: Center, fish: &[Center]) -> bool {
    in_view(ring) && nearest(ring, points(fish)).is_none_or(|(offset, _)| centered(offset))
}

/// Called only for a solid reticle. A large moving shadow can cross the
/// reticle between two adjustments. Accept its central ellipse now, while
/// keeping both the cap on grazing hits and the old tolerance for small fish.
pub fn aligned_boxes(ring: Center, fish: &[[f64; 4]]) -> bool {
    let boxes = fish.iter().map(|&[x, y, w, h]| ([x, y], [w, h]));
    in_view(ring)
        && nearest(ring, boxes).is_none_or(|([dx, dy], [w, h])| {
            let rx = (0.36 * w).clamp(32., 54.);
            let ry = (0.85 * h).clamp(70., 85.);
            centered([dx, dy]) || (dx / rx).powi(2) + (dy / ry).powi(2) <= 1.
        })
}

/// Match the closest fish in the 1280×720 model view to the reticle, then
/// apply the calibrated drag in physical touch coordinates. Keep the last
/// point when either detection is missing, so release preserves the aim.
pub fn drag(point: [i32; 2], ring: Center, fish: &[Center]) -> Option<[i32; 2]> {
    aim_offset(ring, fish).map(|offset| drag_offset(point, offset))
}

pub fn aim_offset(ring: Center, fish: &[Center]) -> Option<Center> {
    Some(nearest(ring, points(fish))?.0)
}

pub fn drag_offset(point: [i32; 2], [dx, dy]: Center) -> [i32; 2] {
    [
        (f64::from(point[0]) + dx * 0.59)
            .round()
            .clamp(1910., 2350.) as i32,
        (f64::from(point[1]) + dy * 0.61).round().clamp(530., 971.) as i32,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn take_a_solid_hit_before_a_large_shadow_swims_out_of_reach() {
        assert!(aligned_boxes([466., 393.], &[[459., 464.5, 172., 105.]]));
        assert!(aligned_boxes([435., 337.], &[[395.5, 379., 151., 86.]]));
        assert!(!aligned_boxes([435., 337.], &[[395.5, 379., 61., 60.]]));
        assert!(!aligned_boxes([365., 411.], &[[245., 579., 188., 140.]]));
        assert!(aligned_boxes([365., 411.], &[]));
        assert!(!aligned_boxes([f64::NAN, 411.], &[]));
    }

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

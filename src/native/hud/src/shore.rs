//! Geometry of the desktop model's 320x192 semantic map.
pub struct Coast {
    pub normal: [f32; 2],
    pub distance: f32,
    pub pier: bool,
}

pub fn measure(mask: &[u8]) -> Option<Coast> {
    if mask.len() != 320 * 192 {
        return None;
    }
    let (mut nx, mut ny, mut ocean, mut land, mut pier) = (0., 0., 0, 0, 0);
    let mut closest = 20000;
    for y in (6_i32..186).step_by(2) {
        for x in (22_i32..298).step_by(2) {
            let (dx, dy) = (x - 160, y - 112);
            let d = dx * dx + dy * dy;
            if d > 110 * 110 {
                continue;
            }
            match mask[(y * 320 + x) as usize] {
                1 => {
                    ocean += 1;
                    nx += dx as f32;
                    ny += dy as f32;
                    closest = closest.min(d);
                }
                2 if d < 64 * 64 => pier += 1,
                _ => land += 1,
            }
        }
    }
    let len = nx.hypot(ny);
    if ocean < 175 || land < 350 || len < 12. * ocean as f32 {
        return None;
    }
    Some(Coast {
        normal: [nx / len, ny / len],
        distance: (closest as f32).sqrt() / 192.,
        pier: pier > 390,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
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

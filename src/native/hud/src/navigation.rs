//! Mobile navigation calibrated for the 2400×1080 landscape HUD.

pub const STICK: [i32; 2] = [440, 780];
/// Full deflection without touching the keyboard button. A down-left drag
/// ending at (314, 966) opened chat when the game sampled a new pointer.
pub const STICK_RADIUS: i32 = 155;

/// Physical touch coordinates and timings in milliseconds.
/// Skip dispatch when duration is zero (invalid input).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gesture {
    pub from: [i32; 2],
    pub to: [i32; 2],
    pub duration: u32,
    pub hold: u32,
    pub settle: u32,
}

impl Gesture {
    fn idle(at: [i32; 2]) -> Self {
        Self {
            from: at,
            to: at,
            duration: 0,
            hold: 0,
            settle: 0,
        }
    }
}

/// Tap the equipped food once. No inventory or purchase interaction.
pub fn eat() -> Gesture {
    let button = [2175, 390];
    Gesture {
        from: button,
        to: button,
        duration: 60,
        hold: 0,
        settle: 3000,
    }
}

/// Walk along a finite, nonzero screen-space vector (positive y points down).
pub fn walk([x, y]: [f32; 2], short: bool) -> Gesture {
    let length = f64::from(x).hypot(f64::from(y));
    if !length.is_finite() || length == 0. {
        return Gesture::idle(STICK);
    }
    // The original controller multiplies in float before dividing by the double length.
    let offset = |v: f32| {
        let scaled = STICK_RADIUS as f32 * v;
        if scaled.is_finite() {
            f64::from(scaled) / length
        } else {
            f64::from(STICK_RADIUS) * f64::from(v) / length
        }
    };
    Gesture {
        from: STICK,
        to: [
            (f64::from(STICK[0]) + offset(x)) as i32,
            (f64::from(STICK[1]) + offset(y)) as i32,
        ],
        duration: 180,
        hold: if short { 650 } else { 1430 },
        settle: 360,
    }
}

/// Pan the camera, clipping the swipe to the physical screen.
pub fn turn(degrees: f32) -> Gesture {
    let from = [1340, 480];
    if !degrees.is_finite() {
        return Gesture::idle(from);
    }
    // Java Math.round(float) breaks ties toward positive infinity.
    let dx = (f64::from(degrees * 6.6) + 0.5)
        .floor()
        .clamp(-1340., 1059.);
    Gesture {
        from,
        to: [1340 + dx as i32, 480],
        duration: 430,
        hold: 0,
        settle: 1100,
    }
}

/// Align avatar yaw before casting at a point normalized to the 1280×720 model view.
pub fn face([x, y]: [f32; 2]) -> Gesture {
    if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
        return Gesture::idle(STICK);
    }
    let dx = f64::from((x - 0.5) * 1280.);
    let dy = f64::from((y * 720. - 420.).min(-120.));
    let scale = 210. / dx.hypot(dy);
    Gesture {
        from: STICK,
        to: [(440. + dx * scale) as i32, (780. + dy * scale) as i32],
        duration: 130,
        // On outer targets a turn alone leaves the reticle pinned at the
        // casting limit. Add at most one short step before the fresh aim frame.
        hold: 280 + ((dx.hypot(dy) - 320.).clamp(0., 120.) * 2.5) as u32,
        settle: 550,
    }
}

/// A fully pushed mobile joystick has a light, opaque thumb outside the
/// resting knob. Probe its travel ring on a 4 px grid in the 1280×576 HUD.
/// Count enough pixels to tolerate surf, changes in angle and the translucent rim.
pub fn joystick_active(bgra: &[u8]) -> bool {
    if bgra.len() != 1280 * 576 * 4 {
        return false;
    }
    let pixels = bgra.as_chunks::<4>().0;
    let mut light = 0;
    for y in (316_i32..=516).step_by(4) {
        for x in (112_i32..=312).step_by(4) {
            let radius = (x - 212).pow(2) + (y - 416).pow(2);
            if !(48 * 48..=102 * 102).contains(&radius) {
                continue;
            }
            let [b, g, r, _] = pixels[(y * 1280 + x) as usize];
            if r >= 180 && g >= 165 && b >= 128 {
                light += 1;
                if light >= 32 {
                    return true;
                }
            }
        }
    }
    false
}

#[derive(Default)]
pub struct Terrain {
    last: Option<[u8; 16 * 8]>,
}

impl Terrain {
    /// Observe packed 1280×576 BGRA. Invalid frames leave the baseline intact.
    /// Pass walked=false on the initial scan, since the first difference is zero.
    pub fn stalled(&mut self, bgra: &[u8], walked: bool) -> bool {
        if bgra.len() != 1280 * 576 * 4 {
            return false;
        }
        self.observe(walked, |x, y| {
            let [b, g, r, _] = bgra.as_chunks::<4>().0[y * 1280 + x];
            [b, g, r]
        })
    }

    /// Desktop screenshots are 1280×720 BGR with the same center crop as
    /// desktop_view. Transform only the sampled coordinates.
    pub fn stalled_desktop(&mut self, bgr: &[u8], walked: bool) -> bool {
        if bgr.len() != 1280 * 720 * 3 {
            return false;
        }
        self.observe(walked, |x, y| {
            let x = (x - 128) * 5 / 4;
            bgr.as_chunks::<3>().0[y * 5 / 4 * 1280 + x]
        })
    }

    fn observe(&mut self, walked: bool, pixel: impl Fn(usize, usize) -> [u8; 3]) -> bool {
        // Sample below the horizon, away from the controls.
        let samples = std::array::from_fn(|i| {
            let x = 308 + i % 16 * 43;
            let y = 316 + i / 16 * 30;
            let [b, g, r] = pixel(x, y);
            ((u16::from(r) + 2 * u16::from(g) + u16::from(b)) / 4) as u8
        });
        let previous = self.last.replace(samples);
        if !walked {
            return false;
        }
        let Some(previous) = previous else {
            return true;
        };
        // A moving surf band can dominate the mean even when the avatar
        // has stayed put for minutes. Also count nearly unchanged terrain.
        let mut diff = 0;
        let mut stable = 0;
        for (a, b) in previous.into_iter().zip(samples) {
            let delta = a.abs_diff(b);
            diff += usize::from(delta);
            stable += usize::from(delta <= 2);
        }
        diff < 4 * samples.len() || stable * 5 >= samples.len() * 3
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_stall_ignores_hud_and_invalid_observations() {
        let mut terrain = Terrain::default();
        let mut frame = vec![0; 1280 * 720 * 3];
        assert!(!terrain.stalled_desktop(&frame, false));
        frame[..1280 * 300 * 3].fill(255);
        assert!(terrain.stalled_desktop(&frame, true));
        frame[1280 * 400 * 3..].fill(10);
        assert!(!terrain.stalled_desktop(&frame[3..], true));
        assert!(!terrain.stalled_desktop(&frame, true));
        assert!(terrain.stalled_desktop(&frame, true));
    }

    #[test]
    fn joystick_truncates_after_adding_the_origin() {
        assert_eq!(
            walk([-1., 1.], true),
            Gesture {
                from: [440, 780],
                to: [330, 889],
                duration: 180,
                hold: 650,
                settle: 360,
            }
        );
        assert_eq!(walk([3., -4.], false).to, [533, 656]);
        assert_eq!(walk([0., 1.], false).hold, 1430);
        assert_eq!(walk([f32::MAX, 0.], false).to, [595, 780]);
    }

    #[test]
    fn down_left_at_the_pier_clears_chat_in_both_hud_layouts() {
        for direction in [[-126., 186.], [-115., 193.], [-167., 195.]] {
            let [x, y] = walk(direction, false).to;
            for key in [273, 317] {
                assert!((key - x).pow(2) + (975 - y).pow(2) > 60 * 60);
            }
        }
    }

    #[test]
    fn camera_rounds_half_pixels_like_java() {
        assert_eq!(
            turn(-2.5),
            Gesture {
                from: [1340, 480],
                to: [1324, 480],
                duration: 430,
                hold: 0,
                settle: 1100,
            }
        );
        assert_eq!(turn(2.5).to, [1357, 480]);
        assert_eq!(turn(f32::MAX).to, [2399, 480]);
        assert_eq!(turn(-f32::MAX).to, [0, 480]);
    }

    #[test]
    fn distant_targets_get_one_bounded_approach() {
        let close = face([670. / 1280., 180. / 720.]);
        let far = face([876. / 1280., 115. / 720.]);
        assert_eq!(close.hold, 280);
        assert!((400..=580).contains(&far.hold));
        assert_eq!(face([0., 0.]).hold, 580);
    }

    #[test]
    fn facing_keeps_a_minimum_forward_component() {
        assert_eq!(
            face([0.5, 1.]),
            Gesture {
                from: [440, 780],
                to: [440, 570],
                duration: 130,
                hold: 280,
                settle: 550,
            }
        );
        assert_eq!(face([0.625, 0.5]).to, [608, 654]);
        assert_eq!(face([0.625, 0.]).to, [514, 583]);
    }

    #[test]
    fn invalid_inputs_skip_dispatch() {
        for gesture in [
            walk([0., 0.], false),
            walk([f32::NAN, 1.], true),
            turn(f32::INFINITY),
            face([0., f32::NAN]),
            face([1.1, 0.]),
        ] {
            assert_eq!(gesture.duration, 0);
            assert_eq!(gesture.from, gesture.to);
        }
    }

    #[test]
    fn bright_animated_surf_does_not_hide_stationary_ground() {
        let mut t = Terrain::default();
        assert!(!t.observe(false, |_, _| [73; 3]));
        // Waves and the avatar move through six of the sixteen columns.
        assert!(t.observe(true, |x, _| if x < 308 + 6 * 43 {
            [184; 3]
        } else {
            [75; 3]
        }));
        assert!(!t.observe(true, |x, y| [(x + y) as u8; 3]));
    }

    #[test]
    fn terrain_updates_even_without_walking_and_uses_a_strict_threshold() {
        let mut terrain = Terrain::default();
        let mut frame = vec![0; 1280 * 576 * 4];
        assert!(terrain.stalled(&frame, true));
        frame.fill(255);
        assert!(!terrain.stalled(&frame, false));
        assert!(!terrain.stalled(&frame[..frame.len() - 1], true));
        assert!(terrain.stalled(&frame, true));
        for pixel in frame.as_chunks_mut::<4>().0 {
            pixel.copy_from_slice(&[255, 247, 255, 0]);
        }
        assert!(!terrain.stalled(&frame, true));
        frame.fill(255);
        // Last grid point differs by three instead of four.
        frame[(526 * 1280 + 953) * 4 + 1] = 253;
        assert!(terrain.stalled(&frame, true));
    }
}

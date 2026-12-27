//! Fishing cues on the mobile BGRA and desktop BGR HUDs.
mod equipment;

pub use equipment::{ToolCue, tool_cue};

type Pixel = [u8; 4];
const WIDTH: usize = 1280;
const HEIGHT: usize = 576;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Observation {
    pub bite: bool,
    pub red: bool,
    pub reel: bool,
    /// A bright reflection fills the hollow of a possible crank. Never
    /// treat this as a positive wheel detection or a reason to press.
    pub reel_glare: bool,
    /// The cast action and equipment selector are both visible.
    pub ready: bool,
    /// Curved rod present without the equipment selector or a reel.
    pub line_out: bool,
}

/// Accepts tightly packed, top-down BGRA. Alpha is ignored.
pub fn observe(bgra: &[u8]) -> Option<Observation> {
    read(bgra, None)
}

/// The ready-state check only touches the two right-hand controls.
/// Scanning for targets needs no hook or line search once this succeeds.
pub fn rod_ready(bgra: &[u8]) -> bool {
    if bgra.len() != WIDTH * HEIGHT * 4 {
        return false;
    }
    let pixels = bgra.as_chunks::<4>().0;
    ready(pixels) || ready(&pixels[23..])
}

/// Best partial match in the same pass that looks for the hook. Counts
/// are diagnostic only. Neither a partial match nor a dip starts reeling.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct HookSample {
    pub x: usize,
    pub y: usize,
    pub size: usize,
    pub shank: usize,
    pub background: usize,
}

impl HookSample {
    pub fn score(self) -> usize {
        self.shank.min(10) + self.background.min(8)
    }
}

pub fn observe_hook(bgra: &[u8], elapsed_ms: u64) -> Option<(Observation, HookSample)> {
    let mut best = HookSample::default();
    let hud = read(bgra, Some(&mut best))?;
    // The gold Planetmaker button outlives the rod transition by a few
    // frames. Do not let it win the entire cast's one diagnostic crop.
    // A complete hook is still reported on every frame, including release.
    if !hud.bite && (!hud.line_out || elapsed_ms < 700) {
        best = HookSample::default();
    }
    Some((hud, best))
}

fn read(bgra: &[u8], best: Option<&mut HookSample>) -> Option<Observation> {
    if bgra.len() != WIDTH * HEIGHT * 4 {
        return None;
    }
    let (pixels, _) = bgra.as_chunks::<4>();
    // On the Civi 3 the game shifts both right-hand controls by 23 px
    // after a landscape layout change. The central scene stays fixed.
    let shifted = &pixels[23..];
    let wheel = wheel(pixels).max(wheel(shifted));
    let reel = wheel == Wheel::Visible;
    let ready = rod_ready(bgra);
    Some(Observation {
        bite: hook(pixels, 32..528, &[20, 18, 16, 14, 12, 22], best),
        red: red_line(pixels),
        reel,
        ready,
        reel_glare: wheel == Wheel::Obscured && !ready,
        line_out: !ready && !reel && (line_out(pixels) || line_out(shifted)),
    })
}

fn white([b, g, r, _]: Pixel) -> bool {
    r >= 190 && g >= 185 && b >= 165 && r.abs_diff(b) <= 55
}

fn white_count(frame: &[Pixel], points: &[(usize, usize)]) -> usize {
    points
        .iter()
        .filter(|&&(x, y)| white(frame[y * WIDTH + x]))
        .count()
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Wheel {
    Missing,
    Obscured,
    Visible,
}

fn wheel(frame: &[Pixel]) -> Wheel {
    // The crank rotates across the hollow center. Only the rim stays fixed.
    let rim = [
        (1136, 400),
        (1144, 400),
        (1120, 408),
        (1156, 408),
        (1116, 420),
        (1120, 432),
        (1136, 436),
        (1152, 436),
        (1128, 404),
        (1148, 404),
        (1160, 418),
        (1158, 428),
    ];
    let center = [
        (1130, 416),
        (1148, 416),
        (1138, 422),
        (1130, 428),
        (1148, 428),
    ];
    if white_count(frame, &rim) < 10 {
        Wheel::Missing
    } else if white_count(frame, &center) <= 2 {
        Wheel::Visible
    } else {
        Wheel::Obscured
    }
}

fn rod(frame: &[Pixel]) -> usize {
    let rod = [
        (1120, 452),
        (1124, 440),
        (1128, 428),
        (1140, 420),
        (1152, 412),
    ];
    white_count(frame, &rod)
}

fn selector(frame: &[Pixel]) -> usize {
    white_count(frame, &[(1135, 286), (1162, 258), (1190, 286), (1162, 312)])
}

fn ready(frame: &[Pixel]) -> bool {
    // The shovel fills four of the five rod samples too. The curve of
    // the rod leaves clear space on both sides, even on a bright beach.
    let gaps = [
        (1143, 452),
        (1147, 440),
        (1151, 428),
        (1122, 428),
        (1132, 419),
        (1147, 420),
        (1138, 438),
        (1127, 449),
    ];
    rod(frame) >= 4 && selector(frame) >= 3 && white_count(frame, &gaps) <= 1
}

fn line_out(frame: &[Pixel]) -> bool {
    // Require the complete curve and dark space beside it before retracting.
    rod(frame) == 5
        && selector(frame) == 0
        && white_count(frame, &[(1143, 452), (1147, 440), (1151, 428)]) == 0
}

/// The quick-food HUD slides a few pixels during its reveal. Look for the
/// isolated orange zero, including its hollow center and empty space to the
/// left. A trailing zero in a two-digit stamina count is not exhaustion.
pub fn exhausted(bgra: &[u8]) -> bool {
    if bgra.len() != WIDTH * HEIGHT * 4 {
        return false;
    }
    let frame = bgra.as_chunks::<4>().0;
    let orange = |x: usize, y: usize| {
        let [b, g, r, _] = frame[y * WIDTH + x];
        r >= 140 && r.saturating_sub(g) > 58 && g.saturating_sub(b) > 20
    };
    (1102..=1108).chain(1125..=1131).any(|x| {
        let stroke = |left, right, y| (left..=right).any(|col| orange(col, y));
        [205, 208, 211].into_iter().all(|y| {
            stroke(x - 5, x - 3, y)
                && stroke(x + 3, x + 5, y)
                && !stroke(x - 1, x + 1, y)
                && !stroke(x - 18, x - 7, y)
        }) && stroke(x - 1, x + 1, 202)
            && stroke(x - 1, x + 1, 214)
    })
}

fn gold<const N: usize>(pixel: [u8; N]) -> bool {
    let [b, g, r] = [pixel[0], pixel[1], pixel[2]];
    r >= 205 && g >= 165 && r > g && r - g <= 58 && g.saturating_sub(b) >= 68
}

fn bronze<const N: usize>(pixel: [u8; N]) -> bool {
    let [b, g, r] = [pixel[0], pixel[1], pixel[2]];
    (82..=163).contains(&r) && (60..=138).contains(&g) && r > g && g > b
}

/// A reference-size, top-down BGR capture borrowed from the desktop controller.
pub struct DesktopFishing<'a>(&'a [[u8; 3]]);

impl<'a> DesktopFishing<'a> {
    pub fn new(bgr: &'a [u8]) -> Option<Self> {
        (bgr.len() == WIDTH * 720 * 3).then_some(Self(bgr.as_chunks::<3>().0))
    }

    pub fn red_line(&self) -> bool {
        scan_line(self.0, 100..580)
    }
}

fn hook<const N: usize>(
    frame: &[[u8; N]],
    rows: std::ops::Range<usize>,
    sizes: &[usize],
    mut best: Option<&mut HookSample>,
) -> bool {
    // Sample the eye, shank and bend of fishing/bite_icon.png, and the gold
    // negative space around them. Coordinates are relative to its 21 × 22 crop.
    const HOOK: [(usize, usize); 12] = [
        (11, 2),
        (14, 0),
        (17, 3),
        (14, 5),
        (13, 8),
        (13, 12),
        (12, 16),
        (10, 19),
        (7, 19),
        (4, 18),
        (3, 15),
        (5, 11),
    ];
    const GOLD: [(usize, usize); 10] = [
        (2, 2),
        (6, 5),
        (8, 9),
        (8, 13),
        (8, 15),
        (18, 8),
        (18, 13),
        (17, 18),
        (1, 8),
        (1, 20),
    ];

    for y in rows.start..=rows.end - 12 {
        for x in 80..=1200 - 12 {
            let origin = y * WIDTH + x;
            if !gold(frame[origin]) {
                continue;
            }
            for &size in sizes {
                if x + size > 1200 || y + size > rows.end {
                    continue;
                }
                let sample = |(u, v): (usize, usize)| {
                    frame[origin + (v * size + 10) / 21 * WIDTH + (u * size + 10) / 21]
                };
                if !bronze(sample((11, 2))) || !gold(sample((18, 8))) {
                    continue;
                }
                let shank = HOOK.iter().filter(|&&p| bronze(sample(p))).count();
                if shank < 6 || (shank < 10 && best.is_none()) {
                    continue;
                }
                let background = GOLD.iter().filter(|&&p| gold(sample(p))).count();
                if let Some(prior) = best.as_deref_mut() {
                    let patch = HookSample {
                        x,
                        y,
                        size,
                        shank,
                        background,
                    };
                    if patch.score() > prior.score() {
                        *prior = patch;
                    }
                }
                if shank >= 10 && background >= 8 {
                    return true;
                }
            }
        }
    }
    false
}

fn danger<const N: usize>(pixel: [u8; N]) -> bool {
    let [b, g, r] = [pixel[0], pixel[1], pixel[2]];
    // Desktop vivid, antialiased and cool water-blended HSV bands. Only
    // red and nearby magenta can pass, so skip general HSV conversion.
    if r < 140 || r.saturating_sub(g) < 48 {
        return false;
    }
    let [b, g, r] = [b, g, r].map(i32::from);
    let value = r.max(b);
    let delta = value - g.min(b);
    let saturation = (delta * 255 + value / 2) / value;
    let hue = if b > r {
        120 + (30 * (r - g) + delta / 2) / delta
    } else {
        (30.0 * (g - b) as f32 / delta as f32).round() as i32
    };
    match hue {
        146..=165 => value >= 165 && saturation >= 85 && r - g >= 50,
        -14..=-1 => saturation >= 110 || (value >= 165 && saturation >= 75),
        0..=2 => (value >= 150 && saturation >= 130) || (value >= 180 && saturation >= 95),
        3..=8 => value >= 180 && saturation >= 185,
        _ => false,
    }
}

fn ridge<const N: usize>(frame: &[[u8; N]], index: usize, stride: usize) -> bool {
    let center = frame[index];
    if !danger(center) {
        return false;
    }
    let redness = |p: [u8; N]| i16::from(p[2]) - i16::from(p[0].max(p[1]));
    let limit = redness(center) - 28;
    redness(frame[index - 5 * stride]) <= limit && redness(frame[index + 5 * stride]) <= limit
}

fn red_line(frame: &[Pixel]) -> bool {
    scan_line(frame, 80..464)
}

fn scan_line<const N: usize>(frame: &[[u8; N]], rows: std::ops::Range<usize>) -> bool {
    // Sweep both major axes. Pair ridge pixels 64 px apart and verify
    // support along the segment, tolerating AA and small gaps in the line.
    for (major, minor, along, across) in [
        (80..1200, rows.clone(), 1, WIDTH),
        (rows, 80..1200, WIDTH, 1),
    ] {
        for start in (major.start..major.end - 64).step_by(8) {
            let base = start * along;
            for a in minor.clone() {
                if !ridge(frame, base + a * across, across) {
                    continue;
                }
                let lo = minor.start.max(a.saturating_sub(64));
                let hi = minor.end.min(a + 65);
                for b in lo..hi {
                    if !ridge(frame, base + 64 * along + b * across, across) {
                        continue;
                    }
                    if supported(frame, base, along, across, a, b) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn supported<const N: usize>(
    frame: &[[u8; N]],
    base: usize,
    along: usize,
    across: usize,
    a: usize,
    b: usize,
) -> bool {
    let mut misses = 0;
    for step in 1..16 {
        let offset = (a * (16 - step) + b * step + 8) / 16;
        let index = base + step * 4 * along + offset * across;
        if ![index, index - across, index + across]
            .into_iter()
            .any(|i| ridge(frame, i, across))
        {
            misses += 1;
            if misses > 3 {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn red_requires_a_thin_continuous_ridge() {
        let mut frame = vec![[0; 4]; WIDTH * HEIGHT];
        let red = [45, 45, 255, 0];
        for y in 100..300 {
            frame[y * WIDTH + 100..y * WIDTH + 300].fill(red);
        }
        assert!(!red_line(&frame));
        for y in 100..300 {
            frame[y * WIDTH + 600 - y / 2] = red;
        }
        assert!(red_line(&frame));
    }

    #[test]
    fn a_partial_shank_is_only_diagnostic_until_the_full_hook_appears() {
        let mut frame = vec![[0; 4]; WIDTH * HEIGHT];
        for y in 128..148 {
            frame[y * WIDTH + 632..y * WIDTH + 652].fill([65, 188, 229, 255]);
        }
        // Positions on a 20 px hook. Preserve the background across
        // the two frames, changing only the bottom of the bend.
        for (i, (x, y)) in [
            (10, 2),
            (13, 0),
            (16, 3),
            (13, 5),
            (12, 8),
            (12, 11),
            (11, 15),
            (10, 18),
            (7, 18),
            (4, 17),
            (3, 14),
            (5, 10),
        ]
        .into_iter()
        .enumerate()
        {
            frame[(128 + y) * WIDTH + 632 + x] = [38, 95, 130, 255];
            if i == 7 || i == 11 {
                let empty = observe_hook(frame.as_flattened(), 2100).unwrap();
                assert!(!empty.0.line_out);
                assert_eq!(empty.1.score() == 0, i == 7);
                for (x, y) in [
                    (1120, 452),
                    (1124, 440),
                    (1128, 428),
                    (1140, 420),
                    (1152, 412),
                ] {
                    frame[y * WIDTH + x] = [255; 4];
                }
                let raw = frame.as_flattened();
                let (hud, patch) = observe_hook(raw, 700).unwrap();
                let (early, transient) = observe_hook(raw, 76).unwrap();
                assert_eq!(early, hud);
                assert_eq!(
                    transient,
                    if hud.bite {
                        patch
                    } else {
                        HookSample::default()
                    }
                );
                assert_eq!(Some(hud), observe(raw));
                assert_eq!(hud.bite, i == 11);
                assert_eq!(patch.score(), if i == 7 { 16 } else { 18 });
                assert_eq!([patch.x, patch.y, patch.size], [632, 128, 20]);
                frame[452 * WIDTH + 1120] = [0; 4];
            }
        }
    }

    #[test]
    fn gold_alone_is_not_a_hook() {
        let mut frame = vec![[0; 4]; WIDTH * HEIGHT];
        for y in 180..220 {
            frame[y * WIDTH + 660..y * WIDTH + 700].fill([105, 213, 243, 255]);
        }
        let pixels = frame.as_flattened();
        assert!(!observe(pixels).unwrap().bite);
        assert_eq!(
            observe_hook(pixels, 2100),
            observe(pixels).map(|h| (h, HookSample::default()))
        );
    }
}

#[cfg(test)]
mod stamina_tests {
    use super::*;

    #[test]
    fn exhaustion_requires_a_single_hollow_digit() {
        let mut pixels = vec![0u8; WIDTH * HEIGHT * 4];
        let set = |p: &mut [u8], x, y| {
            let index: usize = (y * WIDTH + x) * 4;
            p[index..index + 4].copy_from_slice(&[42, 98, 191, 255]);
        };
        for x in [1101, 1109] {
            for y in 204..=212 {
                set(&mut pixels, x, y);
            }
        }
        assert!(!exhausted(&pixels));
        for y in [202, 214] {
            set(&mut pixels, 1105, y);
        }
        assert!(exhausted(&pixels));
        set(&mut pixels, 1093, 208);
        assert!(!exhausted(&pixels));
    }
}

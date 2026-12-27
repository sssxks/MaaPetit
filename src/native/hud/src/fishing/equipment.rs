use super::{HEIGHT, Pixel, WIDTH, white};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolCue {
    Unknown,
    /// The world HUD is visible but its selector is covered. Wait only.
    Covered,
    Other,
    RodInMenu,
}

/// Positive evidence for a tool change on the mobile HUD. A covered
/// selector, an unfamiliar action and a closed menu authorize no taps.
pub fn tool_cue(bgra: &[u8]) -> ToolCue {
    if bgra.len() != WIDTH * HEIGHT * 4 {
        return ToolCue::Unknown;
    }
    let frame = bgra.as_chunks::<4>().0;
    for offset in [0, 23] {
        let view = &frame[offset..];
        if rod_in_menu(view) {
            return ToolCue::RodInMenu;
        }
        if other_tool(view) {
            return ToolCue::Other;
        }
    }
    for offset in [0, 23] {
        if !selector_visible(&frame[offset..]) && world_controls(frame, offset) {
            return ToolCue::Covered;
        }
    }
    ToolCue::Unknown
}

fn cream([b, g, r, _]: Pixel) -> bool {
    r.abs_diff(231) <= 15 && g.abs_diff(226) <= 15 && b.abs_diff(204) <= 16
}

fn world_controls(frame: &[Pixel], offset: usize) -> bool {
    // The controls move outwards on both edges together. Check both
    // camera and keyboard, independently of system UI style and language.
    let light = |[b, g, r, _]: Pixel| {
        r.abs_diff(235) <= 16 && g.abs_diff(231) <= 16 && b.abs_diff(214) <= 16
    };
    let icon = |x| silhouette::<4>(frame, x - offset, 510, 7, light);
    // The camera's narrow rim crosses up to six tile thresholds when
    // the display compositor, rather than the app, downsamples it.
    (icon(99) ^ 0x003c_665a_663c_4000).count_ones() <= 8
        && (icon(152) ^ 0x003c_ff83_c3c3_7e00).count_ones() <= 4
}

fn selector_visible(frame: &[Pixel]) -> bool {
    [(1135, 286), (1162, 258), (1190, 286), (1162, 312)]
        .iter()
        .all(|&(x, y)| cream(frame[y * WIDTH + x]))
}

fn other_tool(frame: &[Pixel]) -> bool {
    if !selector_visible(frame) {
        return false;
    }
    // 8×8 silhouette of the white action, one bit per 8×8 tile with
    // at least 36% coverage. Row-major, top left is the low bit.
    const TOOLS: [u64; 6] = [
        0x4020_1109_060f_1e08, // insect net
        0x0010_7038_1c1f_1e18, // shellfish tongs
        0x0080_cc66_3e0e_1c10, // mattock
        0x3f1f_3c3c_3820_6060, // shovel
        0x001c_3e3e_7b81_0000, // watering bucket
        0x0644_48e8_fc7e_1e08, // paint roller
    ];
    let action = silhouette::<8>(frame, 1106, 389, 24, white);
    if TOOLS.iter().any(|bits| (action ^ bits).count_ones() <= 4) {
        return true;
    }
    // Empty hands have no action button. Require the light palm on
    // the selector itself, including the notch between thumb and fingers.
    let palm = silhouette::<5>(frame, 1142, 267, 13, |[b, g, r, _]| {
        r >= 246 && g >= 245 && (220..=245).contains(&b)
    });
    (palm ^ 0x0000_3eff_f820_0000).count_ones() <= 3
}

fn silhouette<const TILE: usize>(
    frame: &[Pixel],
    left: usize,
    top: usize,
    minimum: usize,
    matches: impl Fn(Pixel) -> bool,
) -> u64 {
    let mut icon = 0_u64;
    for i in 0..64 {
        let start = (top + i / 8 * TILE) * WIDTH + left + i % 8 * TILE;
        let mut count = 0;
        for y in 0..TILE {
            let row = start + y * WIDTH;
            count += frame[row..row + TILE]
                .iter()
                .filter(|&&p| matches(p))
                .count();
        }
        if count >= minimum {
            icon |= 1 << i;
        }
    }
    icon
}

fn rod_in_menu(frame: &[Pixel]) -> bool {
    // Two cream rows separated by a gap. Match the rod and its line
    // at the left of the first row, independently of the text and tick.
    let at = |x: usize, y: usize| frame[y * WIDTH + x];
    if ![(1044, 29), (1100, 62), (1024, 69), (1100, 91), (1044, 127)]
        .iter()
        .all(|&(x, y)| cream(at(x, y)))
        || cream(at(1033, 78)) && cream(at(1100, 80))
    {
        return false;
    }
    let ink = |[b, g, r, _]: Pixel| {
        (72..=171).contains(&r) && r.saturating_sub(g) > 7 && g.saturating_sub(b) > 9
    };
    let rod = [
        (997, 57),
        (999, 52),
        (1000, 49),
        (1005, 43),
        (1008, 40),
        (1011, 37),
        (1016, 34),
        (1020, 28),
    ];
    rod.iter().filter(|&&(x, y)| ink(at(x, y))).count() >= 6
        && [(988, 51), (1015, 49), (1019, 58), (1003, 63)]
            .iter()
            .all(|&(x, y)| !ink(at(x, y)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_world_controls_must_match_the_missing_selector_layout() {
        let mut frame = vec![[0; 4]; WIDTH * HEIGHT];
        // Tiles observed on the 1280×576 display mirror while changing volume.
        for (left, bits, expected) in [
            (76, 0x007e_665a_663e_5800_u64, ToolCue::Unknown),
            (129, 0x007c_ffc3_c3c3_7e00, ToolCue::Covered),
        ] {
            for i in 0..64 {
                if bits & (1 << i) != 0 {
                    for y in 0..4 {
                        let start = (510 + i / 8 * 4 + y) * WIDTH + left + i % 8 * 4;
                        frame[start..start + 4].fill([214, 231, 235, 255]);
                    }
                }
            }
            assert_eq!(tool_cue(frame.as_flattened()), expected);
        }
        // An intact selector with an unfamiliar tool still times out.
        for (x, y) in [(1135, 286), (1162, 258), (1190, 286), (1162, 312)] {
            frame[y * WIDTH + x + 23] = [200, 229, 233, 255];
        }
        assert_eq!(tool_cue(frame.as_flattened()), ToolCue::Unknown);
    }

    #[test]
    fn a_covered_selector_or_unknown_silhouette_cannot_open_the_menu() {
        let mut pixels = vec![[0; 4]; WIDTH * HEIGHT];
        let mut draw = |bits: u64, shift: usize, visible: bool| {
            pixels.fill([0; 4]);
            if visible {
                for (x, y) in [(1135, 286), (1162, 258), (1190, 286), (1162, 312)] {
                    pixels[y * WIDTH + x + shift] = [200, 229, 233, 255];
                }
            }
            for y in 0..64 {
                for x in 0..64 {
                    if bits & (1 << (y / 8 * 8 + x / 8)) != 0 {
                        pixels[(389 + y) * WIDTH + 1106 + x + shift] = [255; 4];
                    }
                }
            }
            let cue = tool_cue(pixels.as_flattened());
            assert!(!super::super::ready(&pixels[shift..]));
            cue
        };
        let shovel = 0x3f1f_3c3c_3820_6060;
        assert_eq!(draw(shovel, 0, true), ToolCue::Other);
        assert_eq!(draw(shovel, 23, true), ToolCue::Other);
        assert_eq!(draw(shovel, 0, false), ToolCue::Unknown);
        assert_eq!(draw(u64::MAX, 0, true), ToolCue::Unknown);
        assert_eq!(draw(0, 0, true), ToolCue::Unknown);
    }
}

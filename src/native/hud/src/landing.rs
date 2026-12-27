//! Post-catch presentation on the mobile 1280×576 view. Detect the
//! dialogue itself, independently of the animation and UI language.

const WIDTH: usize = 1280;
type Pixel = [u8; 4];

fn paper([b, g, r, _]: Pixel) -> bool {
    r.abs_diff(233) < 14 && g.abs_diff(228) < 14 && b.abs_diff(208) < 15
}

fn arrow([b, g, r, _]: Pixel) -> bool {
    r >= 244 && g >= 238 && (196..=232).contains(&b)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LandingPrompt {
    Highlighted,
    Plain,
}

/// Cream dialogue panel with a tapered edge, a centered advance arrow,
/// brown text and the highlighted fish name. No HUD disappearance or
/// single color alone is evidence of this prompt.
pub fn landing_prompt(bgra: &[u8]) -> Option<LandingPrompt> {
    if bgra.len() != WIDTH * 576 * 4 {
        return None;
    }
    let rows = bgra.as_chunks::<4>().0.as_chunks::<WIDTH>().0;
    if !(550..=562).any(|y| {
        rows[y][635..645].iter().filter(|&&p| arrow(p)).count() >= 8
            && rows[y + 5][638..642].iter().all(|&p| arrow(p))
            && [632, 648].into_iter().all(|x| !arrow(rows[y + 5][x]))
    }) {
        return None;
    }
    let is_margin = |x: usize| (430..515).step_by(6).filter(|&y| paper(rows[y][x])).count() >= 11;
    if !is_margin(373) || !is_margin(907) || is_margin(322) || is_margin(958) {
        return None;
    }
    let (mut cream, mut brown, mut teal) = (0, 0, 0);
    for row in rows[404..540].iter().step_by(2) {
        for &p @ [b, g, r, _] in row[390..890].iter().step_by(2) {
            if paper(p) {
                cream += 1;
            } else if r.abs_diff(164) < 21 && g.abs_diff(147) < 21 && b.abs_diff(104) < 24 {
                brown += 1;
            } else if r < 127 && b.abs_diff(186) < 29 && g.abs_diff(178) < 28 {
                teal += 1;
            }
        }
    }
    if cream < 11900 || brown < 45 {
        return None;
    }
    match teal {
        15.. => Some(LandingPrompt::Highlighted),
        0 => Some(LandingPrompt::Plain),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn require_the_arrow_and_distinguish_highlighted_and_plain_captions() {
        let mut frame = vec![0; WIDTH * 576 * 4];
        let rect = |data: &mut [u8], x, y, w, h, color: Pixel| {
            for line in &mut data.as_chunks_mut::<4>().0.as_chunks_mut::<WIDTH>().0[y..y + h] {
                line[x..x + w].fill(color);
            }
        };
        rect(&mut frame, 352, 381, 576, 174, [208, 228, 233, 255]);
        rect(&mut frame, 475, 475, 250, 8, [104, 147, 164, 255]);
        rect(&mut frame, 635, 558, 10, 7, [217, 250, 255, 255]);
        assert_eq!(landing_prompt(&frame), Some(LandingPrompt::Plain));
        rect(&mut frame, 496, 510, 80, 12, [186, 178, 83, 255]);
        assert_eq!(landing_prompt(&frame), Some(LandingPrompt::Highlighted));
        rect(&mut frame, 635, 558, 10, 7, [0; 4]);
        assert_eq!(landing_prompt(&frame), None);
        rect(&mut frame, 0, 380, 1280, 190, [217, 250, 255, 255]);
        assert_eq!(landing_prompt(&frame), None);
    }
}

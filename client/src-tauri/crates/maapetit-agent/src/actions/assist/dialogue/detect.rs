use petit_flower::{components, Bounds};
use std::path::Path;

pub(super) use super::super::template::Pixels;
use super::super::template::Template;
const WIDTH: usize = 1280;

fn deviation([b, g, r]: [u8; 3]) -> u8 {
    b.abs_diff(212).max(g.abs_diff(234)).max(r.abs_diff(236))
}

fn bubble(pixels: &Pixels) -> bool {
    let mut cream = 0;
    let mut ink = 0;
    for y in 535..680 {
        for &px @ [b, g, r] in &pixels[y * WIDTH + 360..y * WIDTH + 920] {
            if (190..=238).contains(&b)
                && (215..=252).contains(&g)
                && (220..=254).contains(&r)
                && r >= b + 10
            {
                cream += 1;
            }
            if deviation(px) > 35 {
                ink += 1;
            }
        }
    }
    cream * 100 >= 62 * 560 * 145 && ink * 1000 >= 3 * 560 * 145
}

pub(in crate::actions) struct Detector {
    quote: Template,
    arrows: [Template; 2],
    dots: Template,
    interact: Template,
    tab: Template,
    mask: Vec<bool>,
    pub(super) options: Vec<Bounds>,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(in crate::actions) enum State {
    None,
    Exiting,
    Typing,
    Waiting,
    Advance,
    Choice,
}

impl Detector {
    pub(super) fn advance_line(&mut self, pixels: &Pixels) -> Option<super::Line> {
        (self.observe(pixels) == State::Advance).then(|| super::Line::read(pixels))
    }
    pub(in crate::actions) fn load(root: &Path) -> Option<Self> {
        let load = |name: &str| Template::load(&root.join(name));
        Some(Self {
            quote: load("dialogue/bubble_quote.png")?,
            arrows: [
                load("dialogue/continue_cream.png")?,
                load("dialogue/continue_gold.png")?,
            ],
            dots: load("dialogue/continue_dots.png")?,
            interact: load("exploration/interact_f.png")?,
            tab: load("fishing/tool_tab.png")?,
            mask: vec![false; 420 * 430],
            options: Vec::new(),
        })
    }
    pub(in crate::actions) fn observe(&mut self, pixels: &Pixels) -> State {
        self.options.clear();
        if pixels.len() != 1280 * 720 || !bubble(pixels) {
            return State::None;
        }
        if !self.quote.found(pixels, [890, 512, 52, 42], 0.95, 0.88) {
            return State::None;
        }
        if self.interact.found(pixels, [820, 220, 70, 300], 0.80, 0.84)
            || self.tab.found(pixels, [1160, 535, 110, 95], 0.75, 0.75)
        {
            return State::Exiting;
        }
        choices(pixels, &mut self.mask, &mut self.options);
        if !self.options.is_empty() {
            return State::Choice;
        }
        if self.waiting(pixels) {
            return State::Waiting;
        }
        if self
            .arrows
            .iter()
            .any(|t| t.found(pixels, [615, 682, 50, 36], 0.91, 0.72))
        {
            return State::Advance;
        }
        State::Typing
    }

    fn waiting(&mut self, pixels: &Pixels) -> bool {
        let mask = &mut self.mask[..62 * 22];
        for (i, m) in mask.iter_mut().enumerate() {
            *m = deviation(pixels[(666 + i / 62) * WIDTH + 610 + i % 62]) > 25;
        }
        let mut count = 0;
        let (mut top, mut bottom) = (usize::MAX, 0);
        for b in components(mask, 62) {
            if !(8..=18).contains(&b.width) || !(8..=18).contains(&b.height) {
                continue;
            }
            let area = (b.y..b.y + b.height)
                .map(|y| {
                    let s = (666 + y) * WIDTH + 610 + b.x;
                    pixels[s..s + b.width]
                        .iter()
                        .filter(|&&p| deviation(p) > 25)
                        .count()
                })
                .sum::<usize>();
            if area >= 50 {
                count += 1;
                top = top.min(b.y);
                bottom = bottom.max(b.y);
            }
        }
        (count >= 3 && bottom - top <= 4) || self.dots.found(pixels, [605, 662, 70, 33], 0.91, 0.75)
    }
}

fn choices(pixels: &Pixels, mask: &mut [bool], out: &mut Vec<Bounds>) {
    for (gold, base, delta) in [(true, [106, 211, 244], 4), (false, [42, 46, 53], 5)] {
        let filled = |px: [u8; 3]| (0..3).all(|i| px[i].abs_diff(base[i]) <= delta);
        for (y, row) in mask.as_chunks_mut::<420>().0.iter_mut().enumerate() {
            let start = (60 + y) * WIDTH + 820;
            let mut count = 0;
            for (m, &p) in row.iter_mut().zip(&pixels[start..start + 420]) {
                *m = filled(p);
                count += usize::from(*m);
            }
            // Scenery can bridge adjacent pills through a thin strip.
            if count < 32 {
                row.fill(false);
            }
        }
        let first = out.len();
        for mut bounds in components(mask, 420) {
            if bounds.width < 85 || !(30..=96).contains(&bounds.height) {
                continue;
            }
            bounds.x += 820;
            bounds.y += 60;
            let (mut fill, mut text) = (0, 0);
            for y in bounds.y..bounds.y + bounds.height {
                let start = y * WIDTH + bounds.x;
                for &px @ [b, g, r] in &pixels[start..start + bounds.width] {
                    fill += usize::from(filled(px));
                    text += usize::from(if gold {
                        b < 120 && g < 120 && r < 130
                    } else {
                        b > 190 && g > 190 && r > 190
                    });
                }
            }
            let area = bounds.width * bounds.height;
            if fill * 2 >= area && text * 1000 >= area * 15 {
                out.push(bounds);
            }
        }
        out[first..].sort_unstable_by_key(|b| b.y);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn stamp(pixels: &mut Pixels, root: &Path, name: &str, x: usize, y: usize) {
        for (dx, dy, color) in image::open(root.join(name))
            .unwrap()
            .into_rgba8()
            .enumerate_pixels()
        {
            let [r, g, b, a] = color.0;
            if a > 0 {
                pixels[(y + dy as usize) * WIDTH + x + dx as usize] = [b, g, r];
            }
        }
    }
    fn fill(pixels: &mut Pixels, [x, y, w, h]: [usize; 4], color: [u8; 3]) {
        for y in y..y + h {
            pixels[y * WIDTH + x..y * WIDTH + x + w].fill(color);
        }
    }
    #[test]
    fn replay_dialogue_phases_and_gold_priority() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../resource/image");
        let mut detector = Detector::load(&root).unwrap();
        let mut pixels = vec![[0; 3]; 1280 * 720];
        fill(&mut pixels, [360, 535, 560, 153], [212, 234, 236]);
        fill(&mut pixels, [400, 575, 100, 10], [30; 3]);
        assert_eq!(detector.observe(&pixels), State::None);
        stamp(&mut pixels, &root, "dialogue/bubble_quote.png", 900, 520);
        assert_eq!(detector.observe(&pixels), State::Typing);
        assert!(detector.advance_line(&pixels).is_none());
        let mut arrow = pixels.clone();
        stamp(&mut arrow, &root, "dialogue/continue_cream.png", 630, 689);
        assert_eq!(detector.observe(&arrow), State::Advance);
        assert!(detector.advance_line(&arrow).is_some());
        for x in [612, 635, 655] {
            fill(&mut pixels, [x, 668, 10, 10], [48; 3]);
        }
        assert_eq!(detector.observe(&pixels), State::Waiting);
        fill(&mut pixels, [900, 100, 150, 40], [42, 46, 53]);
        fill(&mut pixels, [950, 110, 60, 6], [245; 3]);
        fill(&mut pixels, [900, 200, 150, 40], [106, 211, 244]);
        fill(&mut pixels, [950, 210, 60, 6], [30; 3]);
        assert_eq!(detector.observe(&pixels), State::Choice);
        stamp(&mut pixels, &root, "dialogue/continue_cream.png", 630, 689);
        assert!(
            detector.advance_line(&pixels).is_none(),
            "an arrow behind menu options cannot authorize a landing skip"
        );
        assert_eq!(
            detector.options.iter().map(|p| p.y).collect::<Vec<_>>(),
            [200, 100]
        );
        stamp(&mut pixels, &root, "exploration/interact_f.png", 836, 245);
        assert_eq!(detector.observe(&pixels), State::Exiting);
    }
}

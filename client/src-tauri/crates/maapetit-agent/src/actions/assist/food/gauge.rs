//! Recorded 12 × 16 HUD silhouettes from stamina/portable.py.
//! A missing or ambiguous digit never indicates either zero or recovery.
use super::super::super::template::hsv;
use super::super::{regions::regions, template::Pixels};
use image::{GrayImage, Luma};
// The 11 × 16 glyph from exploration/food_zero_mask.png has a wider counter
// than the portable reference. Normalize both with the same nearest sampler.
const HUD_ZERO: [u16; 16] = [
    0x070, 0x0fc, 0x1fe, 0x387, 0xf03, 0xf03, 0xf07, 0xf03, 0xf03, 0xf03, 0xf03, 0x307, 0x38e,
    0x3fe, 0x0fc, 0x070,
];
const DIGITS: [[u16; 16]; 10] = [
    [
        0x0f0, 0x3f8, 0x7fc, 0x79e, 0xf1e, 0xe0e, 0xe0e, 0xe0f, 0xe0f, 0xe0e, 0xe0e, 0xe0e, 0xf1e,
        0x7fc, 0x3fc, 0x1f8,
    ],
    [
        0x01e, 0x03f, 0xfff, 0xfff, 0x03f, 0x03f, 0x01f, 0x01f, 0x01f, 0x01f, 0x01f, 0x01f, 0x01f,
        0x01f, 0x01f, 0x01e,
    ],
    [
        0x1fc, 0xffe, 0xffe, 0xf1f, 0x00f, 0x00f, 0x00f, 0x00e, 0x01e, 0x03c, 0x078, 0x1f0, 0x3e0,
        0xfff, 0xfff, 0xfff,
    ],
    [
        0x3f8, 0xffc, 0x7fe, 0x61e, 0x00e, 0x01e, 0x03c, 0x0f8, 0x0fc, 0x0fe, 0x00f, 0x00f, 0x40f,
        0x7ff, 0xffe, 0x7fc,
    ],
    [
        0x01e, 0x03e, 0x03e, 0x07e, 0x0fe, 0x0fe, 0x1ce, 0x3ce, 0x38e, 0x70e, 0xfff, 0xfff, 0xfff,
        0x01e, 0x00e, 0x00e,
    ],
    [
        0xffe, 0xffe, 0xffe, 0xf80, 0xf80, 0xf80, 0xffc, 0xffe, 0xffe, 0x00f, 0x00f, 0x00f, 0x00f,
        0xf3f, 0xffe, 0xffc,
    ],
    [
        0x00e, 0x07e, 0x0fe, 0x1e0, 0x3c0, 0x380, 0x3bc, 0xffe, 0xfff, 0xf8f, 0xf87, 0xf87, 0x387,
        0x3ff, 0x1fe, 0x0fc,
    ],
    [
        0xfff, 0xfff, 0xfff, 0x00f, 0x00e, 0x01e, 0x01e, 0x03c, 0x03c, 0x038, 0x078, 0x078, 0x0f0,
        0x0f0, 0x0e0, 0x1e0,
    ],
    [
        0x0f8, 0x1fe, 0x3fe, 0x38f, 0x387, 0x38f, 0x3de, 0x1fc, 0x1fe, 0x38f, 0xf07, 0xf07, 0xf07,
        0xfdf, 0x3fe, 0x1fc,
    ],
    [
        0x0f0, 0x3fc, 0x3fe, 0xf8e, 0xf0f, 0xf07, 0xf0f, 0xfdf, 0x3ff, 0x3ff, 0x00e, 0x00e, 0x01c,
        0x07c, 0x3f8, 0x3e0,
    ],
];

fn orange([b, g, r]: [u8; 3]) -> bool {
    let [h, s, v] = hsv(r.into(), g.into(), b.into());
    (2..=22).contains(&h) && s >= 95 && v >= 100 && r.saturating_sub(g) >= 43
}

pub(super) fn digit(pixels: &Pixels, (x, y): (usize, usize)) -> Option<u8> {
    let pixel = |dx: u32, dy: u32| pixels[(y - 51 + dy as usize) * 1280 + x - 87 + dx as usize];
    let mask = GrayImage::from_fn(39, 39, |dx, dy| {
        let p = pixel(dx, dy);
        let hi = *p.iter().max().unwrap();
        let lo = *p.iter().min().unwrap();
        let white = hi >= 180 && u16::from(hi - lo) * 255 <= u16::from(hi) * 88;
        Luma([u8::from(orange(p) || white)])
    });
    let components = regions(&mask);
    let mut result = None;
    for r in components {
        let w = r.max_x - r.min_x + 1;
        let h = r.max_y - r.min_y + 1;
        if !(4..=16).contains(&w)
            || !(13..=20).contains(&h)
            || !(35..=155).contains(&r.count)
            || !(21..=30).contains(&(r.min_x + w.div_ceil(2)))
            || !(18..=25).contains(&(r.min_y + h / 2))
        {
            continue;
        }
        let mut others = 0;
        let mut colored = 0;
        for row in r.min_y..=r.max_y {
            for col in 0..39 {
                if !(r.min_x..=r.max_x).contains(&col) {
                    others += u32::from(mask[(col, row)][0]);
                } else {
                    colored += u32::from(orange(pixel(col, row)));
                }
            }
        }
        if others > 8 || result.is_some() {
            return None;
        }
        let sample: [u16; 16] = std::array::from_fn(|row| {
            (0..12).fold(0, |bits, col| {
                bits << 1
                    | u16::from(mask[(r.min_x + col * w / 12, r.min_y + row as u32 * h / 16)][0])
            })
        });
        let similarity = |glyph: [u16; 16]| {
            let mut both = 0;
            let mut either = 0;
            for (a, b) in sample.into_iter().zip(glyph) {
                both += (a & b).count_ones();
                either += (a | b).count_ones();
            }
            both as f64 / either as f64
        };
        let mut scores = std::array::from_fn::<_, 10, _>(|i| (similarity(DIGITS[i]), i as u8));
        scores[0].0 = scores[0].0.max(similarity(HUD_ZERO));
        scores.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
        let (score, digit) = scores[0];
        if score < 0.69 || score - scores[1].0 < 0.055 {
            return None;
        }
        if digit == 0 {
            if colored * 4 < r.count * 3 || sample[5..11].iter().any(|row| row & 0x0f0 != 0) {
                return None;
            }
            // An open curve or missing side is not a zero.
            if !sample[4..12]
                .iter()
                .all(|row| row & 0xf00 != 0 && row & 0x00f != 0)
                || !sample[1..3]
                    .iter()
                    .chain(&sample[13..15])
                    .all(|row| row & 0x0f0 != 0)
            {
                return None;
            }
        }
        result = Some(digit);
    }
    result
}

#[test]
fn only_an_orange_zero_can_trigger_eating() {
    for (n, rows) in DIGITS.iter().enumerate() {
        for ink in [[45, 125, 240], [230, 230, 230]] {
            let mut pixels = vec![[74, 90, 80]; 1280 * 720];
            for (y, row) in rows.iter().enumerate() {
                for x in 0..12 {
                    if row & (0x800 >> x) != 0 {
                        pixels[(564 + y) * 1280 + 1025 + x] = ink;
                    }
                }
            }
            let value = digit(&pixels, (1091, 601));
            assert_eq!(
                value == Some(0),
                n == 0 && ink[0] == 45,
                "digit {n} {ink:?}"
            );
            if n == 5 {
                assert_eq!(value, Some(5))
            }
        }
    }
}

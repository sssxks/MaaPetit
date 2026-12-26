use super::{cv::Cv, pixels::Pixels};
use crate::actions::template::hsv;
use std::path::Path;

// Cooking accepts either (prompt AND matching title) or the title alone.
// Both paths require the same gold-ink test. Only load complete language pairs.
struct Title {
    gray: Vec<u8>,
    w: usize,
    h: usize,
    strips: Vec<(i32, usize, Vec<u8>)>,
}
pub(super) struct Rewards(Vec<Title>);
impl Rewards {
    pub fn load(root: &Path) -> Self {
        Self(
            ["", "_en"]
                .into_iter()
                .filter_map(|lang| {
                    let load = |name: &str| {
                        image::open(root.join(format!("cooking/cook_reward_{name}{lang}.png"))).ok()
                    };
                    load("continue")?;
                    let image = load("title")?.to_rgb8();
                    let (w, h) = (image.width() as usize, image.height() as usize);
                    if !(60..=240).contains(&w) || h > 85 {
                        return None;
                    }
                    // libpng's fixed-point grayscale conversion on decode.
                    let gray: Vec<_> = image
                        .pixels()
                        .map(|p| {
                            ((p[0] as u32 * 9797 + p[1] as u32 * 19234 + p[2] as u32 * 3737) >> 15)
                                as u8
                        })
                        .collect();
                    let (a, b) = (w / 3, 2 * w / 3);
                    let strips = [(0, a + 1), (a - 1, b + 1), (b - 1, w)]
                        .into_iter()
                        .map(|(l, r)| {
                            let data = gray
                                .chunks_exact(w)
                                .flat_map(|row| row[l..r].iter().copied())
                                .collect();
                            (l as i32, r - l, data)
                        })
                        .collect();
                    Some(Title { gray, w, h, strips })
                })
                .collect(),
        )
    }
    pub fn visible(&self, cv: &Cv, f: &Pixels) -> bool {
        let gray = cv.gray(&f.crop([520, 130, 240, 85]), 240);
        self.0.iter().any(|t| {
            let gold = |x: i32, y: i32| {
                f.ratio([520 + x, 130 + y, t.w as i32, t.h as i32], |[b, g, r]| {
                    let [h, s, v] = hsv(r, g, b);
                    (14..=38).contains(&h) && s >= 60 && v >= 150
                }) >= 0.08
            };
            let (score, x, y) = cv.best(&gray, 240, &t.gray, t.w, 1);
            if score >= 0.72 && gold(x as i32, y as i32) {
                return true;
            }
            let mut hits = Vec::<(i32, i32)>::new();
            for (offset, w, strip) in &t.strips {
                let (score, x, y) = cv.best(&gray, 240, strip, *w, 1);
                if score < 0.80 {
                    continue;
                }
                let (x, y) = (x as i32 - offset, y as i32);
                for &(a, b) in &hits {
                    if (a - x).abs() <= 3
                        && (b - y).abs() <= 3
                        && gold(
                            a.clamp(0, 240 - t.w as i32),
                            ((b + y) / 2).min(85 - t.h as i32),
                        )
                    {
                        return true;
                    }
                }
                hits.push((x, y));
            }
            false
        }) || f.reward_banner()
    }
}

use super::{
    super::{
        claim::{center, Point, Screen},
        cv::{Cv, AREA, LINEAR},
        vision::TextHit,
        zh,
    },
    associate::crop,
    desktop::{Host, Key, Result},
    runtime::{Image, Run},
    tongs::hsv,
};
use std::path::Path;
struct Badge {
    w: usize,
    variants: Vec<Vec<u8>>,
}
impl Badge {
    fn load(cv: &Cv, path: &Path) -> Option<Self> {
        let image = image::open(path).ok()?.into_luma8();
        let w = image.width() as usize;
        let variants = [1., 0.90, 1.06]
            .into_iter()
            .map(|s| {
                cv.resize(
                    &image,
                    w,
                    1,
                    (w, (image.height() as f64 * s).round_ties_even() as usize),
                    if s < 1. { AREA } else { LINEAR },
                )
            })
            .collect();
        Some(Self { w, variants })
    }
    fn visible(&self, cv: &Cv, bgr: &[u8], [l, t, w, h]: [i32; 4], orange: bool) -> bool {
        let gray = cv.gray(&crop(bgr, l, t, w, h), w as usize);
        self.variants.iter().any(|tpl| {
            let th = tpl.len() / self.w;
            if self.w > w as usize || th > h as usize {
                return false;
            }
            let (score, x, y) = cv.best(&gray, w as usize, tpl, self.w, 1);
            if score < 0.84 {
                return false;
            }
            if !orange {
                return true;
            }
            let mut n = 0;
            for j in y..y + th {
                for i in x..x + self.w {
                    if matches!(
                        hsv(bgr, l as usize + i, t as usize + j),
                        [3..=26, 115..=255, 160..=255]
                    ) {
                        n += 1
                    }
                }
            }
            n * 10 >= 3 * tpl.len()
        })
    }
}
pub(super) struct Bag {
    tab: Badge,
    slot: Badge,
    remove: Badge,
}
impl Bag {
    pub fn load(cv: &Cv, root: &Path) -> Option<Self> {
        let badge = |k: &str| Badge::load(cv, &root.join(format!("food_bag_{k}.png")));
        Some(Self {
            tab: badge("tab")?,
            slot: badge("slot")?,
            remove: badge("remove")?,
        })
    }
    pub fn visible(&self, cv: &Cv, bgr: &[u8]) -> bool {
        self.tab.visible(cv, bgr, [1160, 148, 112, 135], false)
            && (self.slot.visible(cv, bgr, [70, 528, 327, 148], false)
                || self.remove.visible(cv, bgr, [105, 510, 283, 133], true))
    }
}
#[derive(Default)]
pub(super) struct BagGuard {
    pub hits: u8,
    pub presses: u8,
    retry: f64,
}
impl BagGuard {
    pub fn close(&mut self, visible: bool, now: f64) -> bool {
        if !visible || now < self.retry || self.presses >= 2 {
            self.hits = 0;
            return false;
        }
        self.hits += 1;
        if self.hits < 3 {
            return false;
        }
        self.hits = 0;
        self.presses += 1;
        self.retry = now + 1.;
        true
    }
}
const CHOICES: [i32; 4] = [820, 260, 420, 250];
const MODAL: [i32; 4] = [260, 200, 760, 380];
fn has(s: &str, keys: &[&str]) -> bool {
    keys.iter().any(|k| s.contains(k))
}
fn classify(text: &str) -> Option<bool> {
    if has(
        text,
        &[
            "难得烹饪",
            "難得烹飪",
            "奇迹般的美味",
            "奇蹟般的美味",
            "miracle of flavor",
            "exceptionally prepared",
        ],
    ) {
        Some(true)
    } else if has(
        text,
        &[
            "不是很饿",
            "還不是很餓",
            "似乎還是很飽",
            "还是很饱",
            "即便再吃",
            "无法增加力气",
            "無法增加體力",
            "需要吃饭吗",
            "需要吃飯嗎",
            "无法恢复",
            "无法完全恢复",
            "不会恢复",
            "溢出",
            "继续食用",
            "繼續食用",
            "确定食用",
            "確定食用",
            "是否食用",
            "确认食用",
            "饱食度已满",
            "体力已满",
            "力气已满",
            "还没消化完",
            "還沒消化完",
            "still full",
            "won't increase my strength",
            "wont increase my strength",
            "very hungry",
            "still want to eat",
            "eat more",
            "still digesting",
        ],
    ) {
        Some(false)
    } else {
        None
    }
}
fn button(hits: &[TextHit], miracle: bool) -> Option<Point> {
    hits.iter()
        .find(|h| {
            let s = zh::normalize(h.text.trim()).to_lowercase();
            if !miracle {
                return has(&s, &["取消", "cancel"]);
            }
            s.chars().count() <= 12
                && !has(
                    &s,
                    &[
                        "吗", "嗎", "?", "？", "美味", "奇迹", "奇蹟", "烹饪", "烹飪", "购买",
                        "消耗", "取消", "cancel", "purchase",
                    ],
                )
                && has(
                    &s,
                    &[
                        "继续食用",
                        "繼續食用",
                        "eat more",
                        "确定",
                        "確定",
                        "确认",
                        "確認",
                        "confirm",
                    ],
                )
        })
        .map(|h| center(h.rect))
}
impl<H: Host> Run<H> {
    pub fn food_dialog(&mut self, f: &Image<H>, retry: u8) -> Result<Option<bool>> {
        let choices = f.read(CHOICES)?;
        let bubble = f.read([360, 535, 560, 145])?;
        let modal = f.read(MODAL)?;
        let lines = choices
            .iter()
            .chain(&bubble)
            .chain(&modal)
            .map(|h| zh::normalize(h.text.trim()).to_lowercase())
            .collect::<Vec<_>>();
        let text = lines.join(" ") + &lines.concat();
        let Some(miracle) = classify(&text) else {
            return Ok(None);
        };
        if has(&text, &["购买", "充值", "purchase", "buy now"]) || miracle && retry >= 2 {
            return Ok(None);
        }
        let mut point = button(&choices, miracle)
            .or_else(|| button(if miracle { &modal } else { &bubble }, miracle));
        if point.is_none() && retry == 0 {
            self.io.wait(0.4)?;
            let fresh = self.capture()?;
            point = button(&fresh.read(CHOICES)?, miracle);
            if miracle && point.is_none() {
                point = button(&fresh.read(MODAL)?, true)
            }
        }
        if let Some(mut p) = point.filter(|_| retry < 2) {
            for _ in 0..2 {
                if p.0 <= 925 {
                    break;
                }
                self.io.wait(0.25)?;
                let fresh = self.capture()?;
                let Some(next) = button(&fresh.read(CHOICES)?, miracle) else {
                    break;
                };
                let dx = (next.0 - p.0).abs();
                p = next;
                if dx <= 6 {
                    break;
                }
            }
            if retry > 0 {
                self.io.alt_click(p)?
            } else {
                self.io.point(p, true)?
            }
        } else if !miracle {
            self.tap(Key::Menu, 0.)?
        } else {
            return Ok(None);
        }
        self.io.wait(0.35)?;
        self.io.log(if miracle {
            "检测到奇迹美味料理的食用确认框，已自动确认食用。"
        } else {
            "检测到「还不是很饿」的进食确认框，已自动取消并继续。"
        });
        Ok(Some(miracle))
    }
}
#[test]
fn bag_requires_three_fresh_frames_per_escape() {
    let mut b = BagGuard::default();
    for t in [0., 0.18, 0.36, 0.54, 1.35, 1.36, 1.54, 1.72, 3., 4., 5.] {
        assert_eq!(b.close(true, t), t == 0.36 || t == 1.72)
    }
}
#[test]
fn positive_button_alone_never_authorizes_food_confirmation() {
    assert_eq!(classify("确定"), None);
    assert_eq!(classify("继续食用"), Some(false));
    assert_eq!(classify("继续食用 奇迹般的美味"), Some(true))
}

use super::{
    super::cv::{Cv, AREA},
    lane::{self, part, valid},
    motion::Walk,
    sand::{grid, opened, SIZE},
    shore::components,
    Detection,
};
#[derive(Clone, Copy, Debug)]
pub(super) struct Hint {
    pub score: f64,
    pub yaw: f64,
    pub label: &'static str,
}
fn pink(cv: &Cv, frame: &[u8], m: &[u8], ocean: &[u8]) -> Vec<u8> {
    let lab = cv.lab(&cv.resize(frame, 1280, 3, (320, 192), AREA), 320);
    grid(|i| {
        m[i] == 0
            && ocean[i] == 0
            && matches!(lab[3 * i..3 * i + 3], [115..=198, 140..=158, 100..=120])
    })
}
pub(super) fn hint(
    cv: &Cv,
    m: &[u8],
    f: &[u8],
    sea: &[u8],
    ocean: &[u8],
    pier: &[u8],
    dry: bool,
) -> Option<Hint> {
    let deep = grid(|i| m[i] == 1 || sea[i] != 0);
    if lane::seagrass(m) || part(&deep, [116, 118, 204, 155], |v| v != 0) > 0.30 {
        return None;
    }
    let mut nd = 0;
    let mut other = 0;
    let mut total = 0;
    for i in (0..SIZE).filter(|&i| valid(i)) {
        nd += deep[i] as usize;
        total += 1;
        other += usize::from(m[i] == 0)
    }
    let allow = nd >= 120 || other * 10 < 7 * total;
    let sunset = pink(cv, f, m, ocean);
    let mut best: Option<Hint> = None;
    for (sand, label, min, weight) in [(true, "沙滩", 800, 1.), (false, "海面", 350, 3.)] {
        if !sand && dry {
            break;
        }
        let candidate = grid(|i| {
            valid(i)
                && i < 140 * 320
                && !(i >= 72 * 320 && (138..182).contains(&(i % 320)))
                && pier[i] == 0
                && if sand {
                    m[i] == 3 && deep[i] == 0 || sunset[i] != 0
                } else {
                    deep[i] != 0 || allow && m[i] == 2
                }
        });
        components(opened(&candidate), 320, |g| {
            if g.len() < min {
                return;
            }
            let (mut left, mut top, mut right, mut bottom, mut sum) = (320, 192, 0, 0, 0);
            for &i in g {
                let (x, y) = (i % 320, i / 320);
                left = left.min(x);
                top = top.min(y);
                right = right.max(x);
                bottom = bottom.max(y);
                sum += x
            }
            let (w, h) = (right + 1 - left, bottom + 1 - top);
            if w < 20 || h < 12 || g.len() * 100 < 35 * w * h {
                return;
            }
            let yaw = (sum as f64 / g.len() as f64 - 160.)
                .atan2(225.)
                .to_degrees();
            let score = g.len() as f64 * weight / (1. + yaw.abs() / 25.);
            if best.is_none_or(|b| score > b.score) {
                best = Some(Hint { score, yaw, label })
            }
        })
    }
    best
}
pub(super) fn rejoin(m: &[u8], ocean: &[u8], side: i8) -> i32 {
    let wet = grid(|i| matches!(m[i], 1 | 2) || ocean[i] != 0);
    let wing = |x| part(&wet, [x, 79, x + 97, 138], |v| v != 0);
    let (l, r) = if side < 0 {
        (wing(30), wing(193))
    } else {
        (wing(193), wing(30))
    };
    let ahead = part(&wet, [133, 82, 187, 114], |v| v != 0);
    if l > 0.14 && l > r + 0.08 && r < 0.45 && ahead < 0.52 {
        0
    } else if ahead >= 0.52 && l >= r - 0.15 {
        -18 * side as i32
    } else {
        24 * side as i32
    }
}
fn ratio(mask: &[u8], r: [usize; 4]) -> f64 {
    part(mask, r, |v| v != 0)
}
fn rows(m: &[u8], [l, t, r, b]: [usize; 4], min: f64) -> usize {
    (t..b).filter(|&y| ratio(m, [l, y, r, y + 1]) > min).count()
}
pub(super) fn step(
    cv: &Cv,
    m: &[u8],
    frame: Option<&[u8]>,
    ocean: &[u8],
    pier: &[u8],
    reefs: &[Detection],
    side: i8,
) -> Walk {
    let mut blocked = grid(|i| m[i] == 1 || pier[i] != 0 || ocean[i] != 0);
    for d in reefs {
        let [l, t, r, b] = d.rect;
        let x = ((l / 4.) as usize).saturating_sub(5);
        let end = (r as usize / 4 + 6).min(320);
        if end > x {
            for row in ((t / 3.75) as usize).saturating_sub(3)..((b / 3.75) as usize + 4).min(192) {
                blocked[row * 320 + x..row * 320 + end].fill(1)
            }
        }
    }
    let sand = grid(|i| blocked[i] == 0 && m[i] == 3);
    let pass = grid(|i| blocked[i] == 0 && m[i] >= 2);
    if rows(&sand, [110, 28, 210, 82], 0.65) >= 12
        && ratio(&blocked, [115, 105, 205, 150]) == 0.
        && rows(&blocked, [118, 86, 202, 105], 0.65) == 0
        && [115, 182]
            .into_iter()
            .all(|x| ratio(&pass, [x, 105, x + 23, 150]) >= 0.85)
    {
        return Walk::FORWARD;
    }
    let landmark = if let Some(f) = frame {
        let sunset = pink(cv, f, m, ocean);
        grid(|i| sand[i] != 0 || sunset[i] != 0 && blocked[i] == 0)
    } else {
        sand.clone()
    };
    let mut best = (0., Walk::STOP);
    let mut far = best;
    for (forward, strafe, lane, region) in [
        (0, -1, [69, 116, 139, 160], [36, 102, 136, 161]),
        (0, 1, [181, 116, 251, 160], [184, 102, 284, 161]),
        (1, -1, [91, 93, 139, 138], [48, 65, 138, 128]),
        (1, 1, [181, 93, 229, 138], [182, 65, 272, 128]),
        (1, 0, [118, 86, 202, 122], [110, 59, 210, 118]),
    ] {
        let keys = Walk {
            forward,
            side: strafe,
        };
        let [l, t, r, b] = lane;
        let [u, _, z, _] = region;
        let obstacles = ratio(&blocked, lane);
        if obstacles > 0.035
            || ratio(&pass, lane) < 0.55
            || rows(&blocked, lane, 0.65) > 0
            || (l..r).any(|x| ratio(&blocked, [x, t, x + 1, b]) > 0.65)
        {
            continue;
        }
        let area = ratio(&sand, region);
        if area < 0.12 {
            if part(m, lane, |v| v == 2) < 0.55 {
                continue;
            }
            if forward == 0 {
                if obstacles > 0.
                    || ratio(&pass, lane) < 0.85
                    || rows(&blocked, [u, 86, z, 116], 0.85) > 0
                {
                    continue;
                }
            } else if ratio(&blocked, [l, 86, r, t]) > 0. {
                continue;
            }
            let band = [u, 18, z, 81];
            let fraction = ratio(&landmark, band);
            if fraction * ((z - u) * 63) as f64 >= 600. && rows(&landmark, band, 0.48) >= 6 {
                let score = fraction
                    + if forward == 0 {
                        0.
                    } else if strafe == 0 {
                        2.
                    } else {
                        1.
                    };
                if score > far.0 {
                    far = (score, keys)
                }
            }
        } else {
            let mut score = area + 0.6 * ratio(&sand, lane);
            if side != 0 && strafe == -side {
                score += 0.06
            }
            if strafe == 0 {
                score += 0.16
            }
            if score > best.0 {
                best = (score, keys)
            }
        }
    }
    if best.1 == Walk::STOP {
        far.1
    } else {
        best.1
    }
}

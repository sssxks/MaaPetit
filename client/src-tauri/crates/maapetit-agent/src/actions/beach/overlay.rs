use super::super::{assist::regions::regions, claim::Screen, cv::Cv};
use image::{GrayImage, Luma};
use petit_hud::bgr_to_hsv as hsv;
type Pixels = [[u8; 3]];
pub(super) fn map(cv: &Cv, bgr: &[u8]) -> bool {
    let p = bgr.as_chunks::<3>().0;
    const W: usize = 806 - 473;
    const H: usize = 705 - 655;
    let near = |[b, g, r]: [u8; 3]| {
        b.abs_diff(59) <= 8 && g.abs_diff(64) <= 8 && r.abs_diff(65) <= 8 && r >= b
    };
    let (mut dark, mut count, mut sum, mut sq) = (0, 0, 0., 0.);
    for row in 655..705 {
        for &pixel in &p[row * 1280 + 473..row * 1280 + 806] {
            let [_, s, v] = hsv(pixel);
            dark += usize::from(s <= 55 && (25..=88).contains(&v));
            if near(pixel) {
                let z = v as f64;
                sum += z;
                sq += z * z;
                count += 1;
            }
        }
    }
    let n = count as f64;
    if dark * 100 < 68 * W * H || count * 100 < 72 * W * H || sq / n - (sum / n).powi(2) > 12.25 {
        return false;
    }
    let mut patch = Vec::with_capacity(W * H * 3);
    for row in 655..705 {
        patch.extend_from_slice(&bgr[3 * (row * 1280 + 473)..][..W * 3]);
    }
    let gray = cv.gray(&patch, W);
    let mut smooth = 0;
    for (i, &pixel) in patch.as_chunks::<3>().0.iter().enumerate() {
        if !near(pixel) {
            continue;
        }
        let (x, y) = (i % W, i / W);
        let lap = [
            if x == 0 { i + 1 } else { i - 1 },
            if x == W - 1 { i - 1 } else { i + 1 },
            if y == 0 { i + W } else { i - W },
            if y == H - 1 { i - W } else { i + W },
        ]
        .map(|k| gray[k] as i32)
        .iter()
        .sum::<i32>()
            - 4 * gray[i] as i32;
        smooth += usize::from(lap.abs() <= 2);
    }
    smooth * 100 >= count * 85
}
fn mask(p: &Pixels, [x, y, w, h]: [usize; 4], test: impl Fn([u8; 3]) -> bool) -> GrayImage {
    GrayImage::from_fn(w as u32, h as u32, |i, j| {
        Luma([test(hsv(p[(y + j as usize) * 1280 + x + i as usize])) as u8])
    })
}
fn median(mut v: Vec<u8>) -> f64 {
    if v.is_empty() {
        return 255.;
    }
    let n = v.len();
    let (left, m, _) = v.select_nth_unstable(n / 2);
    if n % 2 == 1 {
        *m as f64
    } else {
        (*m as f64 + *left.iter().max().unwrap() as f64) * 0.5
    }
}
fn light(p: &Pixels, x: usize, y: usize, w: usize, h: usize) -> f64 {
    median(
        (y..(y + h).min(720))
            .flat_map(|j| {
                p[j * 1280 + x..][..w]
                    .iter()
                    .map(|a| *a.iter().max().unwrap())
            })
            .collect(),
    )
}
fn pill(p: &Pixels) -> Option<(i32, i32)> {
    let m = mask(p, [440, 500, 400, 160], |[_, s, v]| s <= 60 && v >= 200);
    if m.iter().filter(|&&v| v != 0).take(5000).count() < 5000 {
        return None;
    }
    let mut best = None;
    let mut score = 0.;
    for r in regions(&m) {
        let (w, h) = (
            (r.max_x - r.min_x + 1) as usize,
            (r.max_y - r.min_y + 1) as usize,
        );
        if !(140..=300).contains(&w)
            || !(28..=80).contains(&h)
            || r.count < 5000
            || !(2.2..=7.).contains(&(w as f64 / h as f64))
        {
            continue;
        }
        let (x, y) = (440 + r.min_x as usize, 500 + r.min_y as usize);
        if (x + w / 2).abs_diff(640) > 70 {
            continue;
        }
        let v = light(p, x, y, w, h);
        if v >= 200.
            && v * r.count as f64 > score
            && [
                light(p, x - 110, y, 90, h),
                light(p, x + w + 20, y, 90, h),
                light(p, x, y - 70, w, 55),
                light(p, x, y + h + 15, w, 55),
            ]
            .into_iter()
            .all(|z| z <= 115.)
        {
            score = v * r.count as f64;
            best = Some(((x + w / 2) as i32, (y + h / 2) as i32));
        }
    }
    best
}
fn stars(p: &Pixels) -> bool {
    let m = mask(p, [530, 120, 220, 136], |[h, s, v]| {
        (18..=34).contains(&h) && s >= 140 && v >= 180
    });
    if m.iter().filter(|&&v| v != 0).take(1800).count() < 1800 {
        return false;
    }
    let color = |x: usize, y: usize| hsv(p[(y + 120) * 1280 + x + 530]);
    if median(
        m.iter()
            .enumerate()
            .filter_map(|(i, &v)| (v == 0).then(|| color(i % 220, i / 220)[2]))
            .collect(),
    ) > 135.
    {
        return false;
    }
    for r in regions(&m) {
        let (w, h) = (r.max_x - r.min_x + 1, r.max_y - r.min_y + 1);
        if !(72..=170).contains(&w) || !(40..=106).contains(&h) || !(1800..=9000).contains(&r.count)
        {
            continue;
        }
        if (r.min_x == 0 || r.max_x == 219) && (r.min_y == 0 || r.max_y == 135 || w <= 110) {
            continue;
        }
        let (mut hue, mut value, mut upper) = (vec![], vec![], 0);
        for y in r.min_y..=r.max_y {
            for x in r.min_x..=r.max_x {
                if m[(x, y)][0] > 0 {
                    let [c, _, v] = color(x as usize, y as usize);
                    hue.push(c);
                    value.push(v);
                    upper += u32::from(y - r.min_y < h / 5);
                }
            }
        }
        if r.count * 4 >= 3 * w * h && upper * 10 >= 9 * w * (h / 5) {
            continue;
        }
        if median(hue) >= 21.5 && median(value) >= 215. {
            return true;
        }
    }
    false
}
fn summary(p: &Pixels) -> bool {
    let sample =
        |x: usize, y: usize, w: usize, h: usize, step: usize, test: fn([u8; 3]) -> bool| {
            let mut n = 0;
            for j in (y..y + h).step_by(step) {
                n += p[j * 1280 + x..][..w]
                    .iter()
                    .step_by(step)
                    .filter(|&&v| test(v))
                    .count()
            }
            n as f64 / (w.div_ceil(step) * h.div_ceil(step)) as f64
        };
    if sample(500, 245, 515, 250, 4, |p| {
        let [_, s, v] = hsv(p);
        s <= 75 && v >= 150
    }) < 0.62
        || sample(460, 125, 490, 65, 3, |p| {
            let [_, s, v] = hsv(p);
            p[0].saturating_sub(p[2]) >= 12 && s >= 60 && (20..=170).contains(&v)
        }) < 0.55
    {
        return false;
    }
    let m = mask(p, [1010, 78, 114, 130], |[_, s, v]| s <= 85 && v >= 155);
    regions(&m).iter().any(|r| {
        let (w, h) = (r.max_x - r.min_x + 1, r.max_y - r.min_y + 1);
        if !(10..=38).contains(&w)
            || !(10..=38).contains(&h)
            || !(60..=850).contains(&r.count)
            || !(0.58..=1.72).contains(&(w as f64 / h as f64))
        {
            return false;
        }
        let x = 1010 + (r.x_sum as f64 / r.count as f64).round_ties_even() as usize;
        sample(x - 6, 245, 38, 250, 3, |p| {
            p[0].saturating_sub(p[2]) >= 10 && (18..=190).contains(p.iter().max().unwrap())
        }) >= 0.55
    })
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Cue {
    Summary,
    Stars,
    Guide((i32, i32)),
}
pub(super) fn cue(bgr: &[u8]) -> Option<Cue> {
    let p = bgr.as_chunks::<3>().0;
    if summary(p) {
        Some(Cue::Summary)
    } else if stars(p) {
        Some(Cue::Stars)
    } else {
        pill(p).map(Cue::Guide)
    }
}
pub(super) fn confirm(f: &impl Screen, c: Cue) -> super::desktop::Result<bool> {
    let read = |roi| -> super::desktop::Result<String> {
        Ok(f.read(roi)?
            .iter()
            .flat_map(|h| h.text.chars())
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
            .to_lowercase())
    };
    if c == Cue::Stars {
        let title = read([386, 309, 508, 104])?;
        if !title.contains("yourenowfriends") && !title.contains("youarenowfriends") {
            return Ok(false);
        }
        let footer = read([365, 550, 550, 148])?;
        return Ok(footer.contains("clickanywheretoclose") || footer.contains("tapanywheretoclose"));
    }
    let mut s = read([120, 90, 1040, 480])? + &read([300, 540, 680, 180])?;
    if c == Cue::Summary {
        s += &read([190, 80, 450, 155])?;
    }
    Ok([
        "好友互动总结",
        "难忘的互动记录",
        "更多卫星待解锁",
        "学会了",
        "知道了",
        "明白了",
        "好的",
        "gotit",
        "确定",
        "确认",
        "购买",
        "消耗",
        "退出",
        "取消",
        "传送",
        "食用",
        "充值",
        "领取",
        "继续",
        "confirm",
        "cancel",
        "purchase",
    ]
    .iter()
    .any(|k| s.contains(k)))
}

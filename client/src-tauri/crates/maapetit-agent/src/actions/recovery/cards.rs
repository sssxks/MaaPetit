//! A row is actionable only after the game visibly selects it.
use super::{center, colors, Screen, TextHit};

const TOP: i32 = 96;
const HEIGHT: usize = 548;
pub(super) const PITCH: i32 = 94;
pub(super) type Page = Vec<TextHit>;

pub(super) fn banner(hit: &TextHit) -> bool {
    (90..=122).contains(&center(hit.rect).1)
        && (hit.text.contains("友呼列表") || hit.text.contains("置顶显示"))
}

// A repeated status (e.g. 在线) cannot identify an overlapping row.
pub(super) fn shift(before: &[TextHit], after: &[TextHit]) -> Option<i32> {
    let mut deltas = Vec::new();
    for old in before {
        if banner(old) || before.iter().filter(|h| h.text == old.text).count() != 1 {
            continue;
        }
        let mut matches = after.iter().filter(|h| h.text == old.text);
        if let Some(new) = matches.next() {
            if matches.next().is_none() && !banner(new) {
                deltas.push(center(old.rect).1 - center(new.rect).1);
            }
        }
    }
    if deltas.is_empty() {
        return None;
    }
    deltas.sort_unstable();
    let n = deltas.len();
    let sum = deltas[(n - 1) / 2] + deltas[n / 2];
    let measured = (f64::from(sum) / 2.).round_ties_even() as i32;
    if !(-6..=4 * PITCH + 10).contains(&measured)
        || deltas
            .iter()
            .filter(|&&d| (d - measured).abs() <= 6)
            .count()
            * 2
            <= n
    {
        return None;
    }
    Some(if measured.abs() <= 6 { 0 } else { measured })
}

pub(super) fn visitors(frame: &impl Screen) -> bool {
    let gold = |x| {
        colors(frame, [x, 25, 144, 30])
            .filter(|[h, s, v]| (12..=42).contains(h) && *s >= 80 && *v >= 130)
            .count()
    };
    gold(66) > 2376 && gold(268) < 864
}

pub(super) fn selected(frame: &impl Screen) -> Option<i32> {
    // A zero border makes all eight neighbours addressable for interior pixels.
    const STRIDE: usize = 30;
    let mut mask = [false; (HEIGHT + 2) * STRIDE];
    for (i, [h, s, v]) in colors(frame, [12, TOP, 28, HEIGHT as i32]).enumerate() {
        mask[(1 + i / 28) * STRIDE + 1 + i % 28] = (12..=40).contains(&h) && s >= 90 && v >= 140;
    }
    let mut pending = Vec::new();
    let mut marker = None;
    for i in 0..mask.len() {
        if !mask[i] {
            continue;
        }
        pending.push(i);
        mask[i] = false;
        let (mut left, mut right, top, mut bottom) =
            (i % STRIDE, i % STRIDE, i / STRIDE, i / STRIDE);
        let mut count = 0;
        while let Some(p) = pending.pop() {
            left = left.min(p % STRIDE);
            right = right.max(p % STRIDE);
            bottom = bottom.max(p / STRIDE);
            count += 1;
            for row in [p - STRIDE, p, p + STRIDE] {
                for q in [row - 1, row, row + 1] {
                    if std::mem::take(&mut mask[q]) {
                        pending.push(q);
                    }
                }
            }
        }
        let height = bottom + 1 - top;
        if (6..=24).contains(&(right + 1 - left))
            && (11..=30).contains(&height)
            && (55..=480).contains(&count)
        {
            if marker.is_some() {
                return None;
            }
            marker = Some(TOP + (top - 1 + height / 2) as i32);
        }
    }
    marker.or_else(|| background(frame.pixels()))
}

fn background(pixels: &[u8]) -> Option<i32> {
    let mut light = [false; HEIGHT];
    for (flag, row) in light
        .iter_mut()
        .zip(pixels.as_chunks::<3840>().0.iter().skip(TOP as usize))
    {
        *flag = row[130 * 3..325 * 3]
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|&&[b, g, r]| {
                (b > 145 && g > 140 && r > 72)
                    || (b.min(g).min(r) > 135 && u16::from(b) + u16::from(g) + u16::from(r) > 510)
            })
            .count()
            > 93;
    }
    // Equivalent to closing with a 9x1 kernel, including truncated edge windows.
    let mut dilated = [false; HEIGHT];
    for (y, flag) in dilated.iter_mut().enumerate() {
        *flag = light[y.saturating_sub(4)..(y + 5).min(HEIGHT)].contains(&true);
    }
    let mut start = None;
    let mut found = None;
    for y in 0..=HEIGHT {
        if y < HEIGHT && !dilated[y.saturating_sub(4)..(y + 5).min(HEIGHT)].contains(&false) {
            start.get_or_insert(y);
        } else if let Some(a) = start.take() {
            if (46..=102).contains(&(y - a)) {
                if found.is_some() {
                    return None;
                }
                found = Some(TOP + ((a + y) / 2) as i32);
            }
        }
    }
    found
}

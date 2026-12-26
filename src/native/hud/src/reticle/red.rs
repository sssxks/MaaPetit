//! Desktop invalid-cast markers. A dotted rim and its center can be
//! disconnected. Dilate to join the rim, then count original pixels in the
//! entire box, including any detached center.
use super::{Candidate, Detector, H, W, next_red, red_candidate};

const RIM: [usize; 9] = [0, 3, 3, 4, 4, 4, 3, 3, 0];

fn expand(mask: &[bool], out: &mut [u8]) {
    out.fill(0);
    // A horizontal run dilates to one interval on each of nine rows.
    for (y, line) in mask.as_chunks::<W>().0.iter().enumerate() {
        let mut at = 0;
        while let Some(dx) = next_red(&line[at..]) {
            let start = at + dx;
            at = start + line[start..].iter().take_while(|&&v| v).count();
            for (j, r) in RIM.into_iter().enumerate() {
                let row = (y + j).wrapping_sub(4);
                if row < H {
                    out[row * W + start.saturating_sub(r)..row * W + (at + r).min(W)].fill(1);
                }
            }
        }
    }
}

// Consume each complete horizontal span once. Enqueue only the first
// pixel, then visit both adjacent rows with one pixel of diagonal margin.
fn bounds(dilated: &mut [u8], queue: &mut [u32], first: usize) -> [usize; 4] {
    let (mut x0, mut y0) = (W, H);
    let (mut x1, mut y1) = (0, 0);
    queue[0] = first as u32;
    let (mut head, mut tail) = (0, 1);
    while head < tail {
        let p = queue[head] as usize;
        head += 1;
        if dilated[p] == 0 {
            continue;
        }
        let y = p / W;
        let mut left = p % W;
        let mut right = left + 1;
        let row = &mut dilated[y * W..][..W];
        while left != 0 && row[left - 1] != 0 {
            left -= 1;
        }
        while right < W && row[right] != 0 {
            right += 1;
        }
        row[left..right].fill(0);
        x0 = x0.min(left);
        x1 = x1.max(right);
        y0 = y0.min(y);
        y1 = y1.max(y + 1);
        for k in [y.wrapping_sub(1), y + 1] {
            if k >= H {
                continue;
            }
            let mut connected = false;
            for x in left.saturating_sub(1)..(right + 1).min(W) {
                let p = k * W + x;
                if dilated[p] == 1 && !connected {
                    queue[tail] = p as u32;
                    tail += 1;
                    dilated[p] = 2;
                }
                connected = dilated[p] != 0;
            }
        }
    }
    [x0, y0, x1 - x0, y1 - y0]
}

impl Detector {
    pub(super) fn desktop_red(&mut self, out: &mut Vec<Candidate>) -> bool {
        if self.red.iter().filter(|&&p| p).count() < 90 {
            return false;
        }
        let mut oversized = false;
        expand(&self.red, &mut self.highpass);
        let mut offset = 0;
        while let Some(i) = next_red(&self.highpass[offset..]) {
            let i = offset + i;
            offset = i + 1;
            let [left, top, w, h] = bounds(&mut self.highpass, &mut self.scratch, i);
            if w > 130 || h > 115 {
                oversized = true;
                continue;
            }
            if w < 42 || h < 32 || !(0.85..=1.68).contains(&(w as f64 / h as f64)) {
                continue;
            }
            let pixels = self.red.as_chunks::<W>().0[top..top + h]
                .iter()
                .map(|row| row[left..left + w].iter().filter(|&&p| p).count())
                .sum::<usize>();
            if pixels > 2200 {
                oversized = true;
                continue;
            }
            if pixels < 90 || !(0.032..=0.34).contains(&(pixels as f64 / (w * h) as f64)) {
                continue;
            }
            let cx = left as f64 + w as f64 * 0.5;
            let cy = top as f64 + h as f64 * 0.5;
            if let Some(r) = red_candidate(
                |i| self.red[i],
                &self.directions,
                cx,
                cy,
                w as f64,
                h as f64,
            ) {
                out.push(r);
            }
        }
        oversized
    }
}

// A large orange surface may swallow the crimson outline. Open red
// prominence with a 15×15 ellipse, then keep only locally raised strokes.
// The classifier subsequently has to confirm each proposed invalid cast.
impl Detector {
    pub(super) fn warm_red(&mut self, pixels: &[[u8; 4]], out: &mut Vec<Candidate>) {
        self.opened.resize(W * H, 0);
        for (&[b, g, r, _], p) in pixels.iter().zip(&mut self.highpass) {
            *p = r.saturating_sub(g.max(b));
        }
        ellipse::<true>(&self.highpass, &mut self.opened);
        ellipse::<false>(&self.opened, &mut self.highpass);
        for (i, &[b, g, r, _]) in pixels.iter().enumerate() {
            let d = u32::from(r.saturating_sub(g.min(b)));
            self.red[i] = r >= 130
                && r.saturating_sub(g.max(b)).saturating_sub(self.highpass[i]) >= 22
                && 255 * d + u32::from(r) / 2 >= 100 * u32::from(r)
                && 60 * u32::from(g.abs_diff(b)) <= 21 * d;
        }
        for (y, line) in self.red.as_chunks_mut::<W>().0.iter_mut().enumerate() {
            super::clear_hud(y, line);
        }
        self.desktop_red(out);
    }
}

fn combine<const ERODE: bool>(dst: &mut [u8], src: &[u8]) {
    for (a, &b) in dst.iter_mut().zip(src) {
        *a = if ERODE { (*a).min(b) } else { (*a).max(b) };
    }
}

// The horizontal radii at |dy|=0..7 are 7,7,7,6,6,5,4,0. Accumulate
// horizontal extremes once and reuse them for both halves of the ellipse.
fn ellipse<const ERODE: bool>(src: &[u8], dst: &mut [u8]) {
    dst.fill(if ERODE { 255 } else { 0 });
    for (y, src) in src.as_chunks::<W>().0.iter().enumerate() {
        let mut span = *src;
        let mut offer = |dy: usize, row: &[u8; W]| {
            if y + dy < H {
                combine::<ERODE>(&mut dst[(y + dy) * W..][..W], row);
            }
            if dy != 0 && y >= dy {
                combine::<ERODE>(&mut dst[(y - dy) * W..][..W], row);
            }
        };
        offer(7, &span);
        for dx in 1..=7 {
            combine::<ERODE>(&mut span[dx..], &src[..W - dx]);
            combine::<ERODE>(&mut span[..W - dx], &src[dx..]);
            match dx {
                4 => offer(6, &span),
                5 => offer(5, &span),
                6 => {
                    offer(3, &span);
                    offer(4, &span);
                }
                7 => {
                    offer(0, &span);
                    offer(1, &span);
                    offer(2, &span);
                }
                _ => {}
            }
        }
    }
}

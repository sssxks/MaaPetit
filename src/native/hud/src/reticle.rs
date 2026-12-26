//! CPU reticle proposals for the 1280×720 desktop viewport.

use std::f64::consts::PI;

mod red;
mod scale;

#[cfg(target_arch = "aarch64")]
mod color;
#[cfg(target_arch = "aarch64")]
mod dot;
#[cfg(target_arch = "x86_64")]
mod x86;

const W: usize = 1280;
const H: usize = 720;
const HALF: usize = W / 2;
const SCALES: [f64; 6] = [0.80, 0.88, 0.96, 1.0, 1.08, 1.16];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Unknown,
    Miss,
    Hit,
    Red,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Candidate {
    pub cx: i32,
    pub cy: i32,
    pub score: f64,
    pub state: State,
}

struct Template {
    width: usize,
    height: usize,
    offset: usize,
    radii: std::ops::Range<usize>,
    weights: Vec<u8>,
    mean: f64,
    norm: f64,
}

impl Template {
    fn new(pattern: &[u8; 30 * 36], scale: f64) -> Self {
        let scaled = |n: usize| (n as f64 * scale).round_ties_even() as usize;
        let width = scaled(30);
        let height = scaled(36);
        let mut weights = Vec::with_capacity(width * height);
        for row in 0..height {
            let y = ((row as f64 + 0.5) * 36.0 / height as f64 - 0.5).max(0.0);
            let top = y as usize;
            let dy = y.fract();
            for col in 0..width {
                let x = ((col as f64 + 0.5) * 30.0 / width as f64 - 0.5).max(0.0);
                let left = x as usize;
                let dx = x.fract();
                let sample = |row: usize| {
                    let line = &pattern[row * 30..];
                    f64::from(line[left]) * (1.0 - dx) + f64::from(line[(left + 1).min(29)]) * dx
                };
                let value = (10.0 * (sample(top) * (1.0 - dy) + sample((top + 1).min(35)) * dy))
                    .round() as u8;
                weights.push(value);
            }
        }
        Self::from_weights(scale, weights)
    }

    fn from_weights(scale: f64, weights: Vec<u8>) -> Self {
        let scaled = |n: usize| (n as f64 * scale).round_ties_even() as usize;
        let width = scaled(30);
        let height = scaled(36);
        assert_eq!(weights.len(), width * height);
        let sum: u32 = weights.iter().copied().map(u32::from).sum();
        let squares: u32 = weights.iter().map(|&v| u32::from(v).pow(2)).sum();
        let mean = f64::from(sum) / weights.len() as f64;
        Self {
            width,
            height,
            offset: scaled(8),
            radii: scaled(48)..scaled(72),
            weights,
            mean,
            norm: f64::from(squares) - mean * f64::from(sum),
        }
    }

    fn moments(&self, hp: &[u8], start: usize) -> (u32, u32, u32) {
        let (mut sum, mut squares, mut dot) = (0, 0, 0);
        for (row, weights) in hp[start..]
            .chunks(W)
            .zip(self.weights.chunks_exact(self.width))
        {
            for (&v, &weight) in row[..self.width].iter().zip(weights) {
                let v = u32::from(v);
                sum += v;
                squares += v * v;
                dot += v * u32::from(weight);
            }
        }
        (sum, squares, dot)
    }

    fn correlation(&self, hp: &[u8], center: usize) -> f64 {
        let start = center - self.height / 2 * W - self.width / 2;
        #[cfg(target_arch = "aarch64")]
        let (sum, squares, dot) = if std::arch::is_aarch64_feature_detected!("dotprod") {
            // SAFETY: the running processor advertises the Arm dot product extension.
            unsafe { dot::moments(self, hp, start) }
        } else {
            self.moments(hp, start)
        };
        #[cfg(not(target_arch = "aarch64"))]
        let (sum, squares, dot) = self.moments(hp, start);
        self.score(sum, squares, dot)
    }

    fn score(&self, sum: u32, squares: u32, dot: u32) -> f64 {
        let sum = f64::from(sum);
        let variance = f64::from(squares) - sum * sum / self.weights.len() as f64;
        if variance > 0.0 {
            (f64::from(dot) - self.mean * sum) / (variance * self.norm).sqrt()
        } else {
            0.0
        }
    }
}

pub struct Detector {
    templates: Vec<Template>,
    desktop: bool,
    opened: Vec<u8>,
    gaussian: [f32; 21],
    directions: [(f64, f64); 72],
    highpass: Vec<u8>,
    scratch: Vec<u32>,
    small: Vec<f32>,
    blurred: Vec<f32>,
    ring: Vec<f32>,
    red: Vec<bool>,
}

const TOP: usize = 90;

fn clear_hud<T: Copy + Default>(y: usize, line: &mut [T]) {
    if y < TOP {
        line.fill(T::default());
    }
    if y >= 633 {
        line[..192].fill(T::default());
    }
    if y >= 515 {
        line[1150..].fill(T::default());
    }
}

fn point(x: f64, y: f64) -> usize {
    (y.round_ties_even() as usize).min(H - 1) * W + (x.round_ties_even() as usize).min(W - 1)
}

// Reflect without repeating the border pixel on both passes.
// Keep the same tap order for each pixel. Accumulating a whole row per
// tap leaves contiguous, independent lanes for the compiler to vectorize.
#[cfg_attr(target_arch = "x86_64", inline(always))]
fn blur(src: &[f32], dst: &mut [f32], step: usize, kernel: &[f32; 21]) {
    const PAD: usize = 10;
    let mut padded = [0.; HALF + 2 * PAD];
    let rows = src.as_chunks::<HALF>().0;
    for (y, out) in dst.as_chunks_mut::<HALF>().0.iter_mut().enumerate() {
        if step == 1 {
            let line = &rows[y];
            padded[PAD..PAD + HALF].copy_from_slice(line);
            for k in 0..PAD {
                padded[PAD - 1 - k] = line[k + 1];
                padded[HALF + PAD + k] = line[HALF - 2 - k];
            }
        }
        out.fill(0.);
        for (k, &weight) in kernel.iter().enumerate() {
            let line = if step == 1 {
                &padded[k..k + HALF]
            } else {
                let p = (y + k).abs_diff(PAD);
                &rows[if p >= rows.len() {
                    2 * rows.len() - 2 - p
                } else {
                    p
                }]
            };
            for (value, &v) in out.iter_mut().zip(line) {
                *value += v * weight;
            }
        }
    }
}

impl Detector {
    /// Each template is 30×36 tightly packed grayscale bytes.
    pub fn new(miss: &[u8], hit: &[u8]) -> Option<Self> {
        let mut templates = Vec::with_capacity(2 * SCALES.len());
        for raw in [miss, hit] {
            let raw: &[u8; 30 * 36] = raw.try_into().ok()?;
            let pattern = raw.map(|v| v.saturating_add(5).div_euclid(11).min(15));
            templates.extend(SCALES.map(|scale| Template::new(&pattern, scale)));
        }
        Some(Self::build(templates, false))
    }

    /// Reference desktop templates retain their original precision and
    /// match faint edges while the zoom is in progress.
    pub fn desktop(miss: &[u8], hit: &[u8]) -> Option<Self> {
        let mut templates = Vec::with_capacity(2 * SCALES.len());
        for raw in [miss, hit] {
            let raw = raw.try_into().ok()?;
            templates.extend(SCALES.map(|scale| {
                let width = (30. * scale).round_ties_even() as usize;
                let height = (36. * scale).round_ties_even() as usize;
                Template::from_weights(scale, scale::resize(raw, width, height))
            }));
        }
        Some(Self::build(templates, true))
    }

    fn build(templates: Vec<Template>, desktop: bool) -> Self {
        let gaussian = std::array::from_fn(|i| {
            let x = i as f64 - 10.0;
            (-x * x / 12.5).exp() as f32
        });
        let sum: f32 = gaussian.iter().sum();
        Self {
            templates,
            desktop,
            opened: Vec::new(),
            gaussian: gaussian.map(|v| v / sum),
            directions: std::array::from_fn(|i| {
                let angle = i as f64 * PI / 36.0;
                (angle.cos(), angle.sin())
            }),
            highpass: vec![0; W * H],
            scratch: vec![0; W * H],
            small: vec![0.0; W * H / 4],
            blurred: vec![0.0; W * H / 4],
            ring: vec![0.0; W * H],
            red: vec![false; W * H],
        }
    }

    /// White proposal first, then red fallbacks in scan order. Invalid frame lengths yield no proposals.
    pub fn candidates(&mut self, bgra: &[u8]) -> Vec<Candidate> {
        let mut out = Vec::new();
        if bgra.len() != W * H * 4 {
            return out;
        }
        let pixels = bgra.as_chunks::<4>().0;
        self.prepare(pixels);
        if let Some(white) = self.white_candidate(pixels) {
            out.push(white);
        }
        if self.desktop {
            if self.desktop_red(&mut out) {
                self.warm_red(pixels, &mut out);
            }
        } else {
            self.red_candidates(&mut out);
        }
        out
    }

    fn extract(&mut self, pixels: &[[u8; 4]]) {
        for (i, &[b, g, r, _]) in pixels.iter().enumerate() {
            let (x, y) = (i % W, i / W);
            let v = r.max(g).max(b);
            let delta = u32::from(v - r.min(g).min(b));
            let value = u32::from(v);
            let s = (255 * delta + value / 2) / value.max(1);
            self.red[i] =
                v == r && v >= 150 && s >= 120 && 60 * u32::from(g.abs_diff(b)) <= 17 * delta;
            self.ring[i] = (f32::from(v) - 0.35 * s as f32).max(0.0);
            let white = (f32::from(v) - 0.45 * s as f32).max(0.0);
            let small = &mut self.small[y / 2 * HALF + x / 2];
            if (x | y) & 1 == 0 {
                *small = white * 0.25;
            } else {
                *small += white * 0.25;
            }
            self.scratch[i] = (white * 100.0).round() as u32;
        }
        for (y, line) in self.red.as_chunks_mut::<W>().0.iter_mut().enumerate() {
            clear_hud(y, line);
        }
    }

    fn prepare(&mut self, pixels: &[[u8; 4]]) {
        #[cfg(target_arch = "aarch64")]
        if std::arch::is_aarch64_feature_detected!("neon") {
            // SAFETY: the running CPU advertises Advanced SIMD.
            unsafe { color::extract(self, pixels) };
        } else {
            self.extract(pixels);
        }
        #[cfg(target_arch = "x86_64")]
        if is_x86_feature_detected!("avx2") {
            // SAFETY: runtime check above.
            unsafe { x86::extract(self, pixels) };
            if is_x86_feature_detected!("avx512f") {
                // SAFETY: both AVX2 and AVX-512F checked above.
                return unsafe { x86::filter_wide(self) };
            }
            // SAFETY: AVX2 checked above.
            return unsafe { x86::filter(self) };
        } else {
            self.extract(pixels);
        }
        #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
        self.extract(pixels);
        self.filter(|_, _, _, _| false);
    }

    #[cfg_attr(target_arch = "x86_64", inline(always))]
    fn filter(
        &mut self,
        write_interior: impl Fn(&mut [u8; W], &[u32; W], &[f32; HALF], &[f32; HALF]) -> bool,
    ) {
        blur(&self.small, &mut self.blurred, 1, &self.gaussian);
        blur(&self.blurred, &mut self.small, HALF, &self.gaussian);
        let neighbor = |y: usize| {
            if y.is_multiple_of(2) {
                (y / 2).saturating_sub(1)
            } else {
                (y / 2 + 1).min(H / 2 - 1)
            }
        };
        let rows = self.small.as_chunks::<HALF>().0;
        let white = self.scratch.as_chunks::<W>().0;
        for (y, line) in self.highpass.as_chunks_mut::<W>().0.iter_mut().enumerate() {
            if y < TOP {
                line.fill(0);
                continue;
            }
            let a = &rows[y / 2];
            let b = &rows[neighbor(y)];
            let white = &white[y];
            let response = |x: usize, i: usize, j: usize| {
                let bg = (9.0 * a[i] + 3.0 * (a[j] + b[i]) + b[j]) / 16.0;
                (white[x] as f32 / 100.0 - bg) as u8
            };
            line[0] = response(0, 0, 0);
            line[1] = response(1, 0, 1);
            if !write_interior(line, white, a, b) {
                for i in 1..HALF - 1 {
                    line[i * 2] = response(i * 2, i, i - 1);
                    line[i * 2 + 1] = response(i * 2 + 1, i, i + 1);
                }
            }
            line[W - 2] = response(W - 2, HALF - 1, HALF - 2);
            line[W - 1] = response(W - 1, HALF - 1, HALF - 1);
            clear_hud(y, line);
        }
    }

    fn white_candidate(&self, pixels: &[[u8; 4]]) -> Option<Candidate> {
        if self.desktop {
            self.white_peak::<true>(pixels)
        } else {
            self.white_peak::<false>(pixels)
        }
    }

    fn white_peak<const DESKTOP: bool>(&self, pixels: &[[u8; 4]]) -> Option<Candidate> {
        let hp = &self.highpass;
        let mut best = None;
        // During zoom the center icon is often still translucent, even
        // when the dashed perimeter is already visible.
        let mut score = if DESKTOP { 0.56 } else { 0.48 };
        let minimum = if DESKTOP { 8 } else { 24 };
        for y in TOP..H - 21 {
            // The desktop marker can lose its left edge over a shadow.
            // Seed those windows from the right (6..=12 px away); touch
            // searches from the left (7..=13 px). Visit overlaps only once.
            let mut next = 18;
            let line = &hp[y * W..(y + 1) * W];
            #[cfg(target_arch = "x86_64")]
            let edges = x86::edges(line, minimum);
            #[cfg(not(target_arch = "x86_64"))]
            let edges = (0..W).filter(|&x| line[x] >= minimum);
            for edge in edges {
                let start = if !DESKTOP {
                    edge + 7
                } else {
                    edge.saturating_sub(12)
                };
                let end = (start + 7).min(W - 18);
                for x in next.max(start)..end {
                    let i = y * W + x;
                    if hp[i] > 20 {
                        continue;
                    }
                    if !DESKTOP {
                        if !hp[i + 6..i + 13].iter().any(|&v| v >= 24)
                            || !(10..=17).any(|k| hp[i - k * W] >= 24)
                        {
                            continue;
                        }
                    } else {
                        let top = (10..=17).map(|k| hp[i - k * W]).max().unwrap();
                        if top < minimum {
                            continue;
                        }
                        let left = hp[i - 13..i - 6].iter().copied().max().unwrap();
                        let right = hp[i + 6..i + 13].iter().copied().max().unwrap();
                        if u16::from(left) + u16::from(right) + u16::from(top) < 72 {
                            continue;
                        }
                    }
                    #[cfg(target_arch = "x86_64")]
                    let scores = x86::scores(&self.templates, hp, i);
                    #[cfg(not(target_arch = "x86_64"))]
                    let scores = self.templates.iter().map(|t| t.correlation(hp, i));
                    for (template, value) in self.templates.iter().zip(scores) {
                        if value >= score {
                            best = Some((i, template));
                            score = value;
                        }
                    }
                }
                next = next.max(end);
            }
        }
        let (i, template) = best?;
        let cx = (i % W) as i32;
        let cy = (i / W + template.offset) as i32;
        let state = self.ring_state(i, template, pixels);
        let state = match state {
            // A weak center needs both a dashed ring and an independent
            // high-confidence classification. It never authorizes a hit alone.
            State::Miss if score < 0.56 => State::Unknown,
            _ if score < 0.56 => return None,
            State::Unknown if score < 0.72 => return None,
            strong => strong,
        };
        Some(Candidate {
            cx,
            cy,
            score,
            state,
        })
    }

    fn ring_state(&self, center: usize, template: &Template, pixels: &[[u8; 4]]) -> State {
        let cx = (center % W) as f64;
        let cy = (center / W + template.offset) as f64;
        let mut best = 0.0;
        let mut coverage = 0;
        let mut transitions = 0;
        let mut median = 0.0;
        for rx in template.radii.clone().step_by(2) {
            for step in 6..=10 {
                let aspect = f64::from(step) * 0.08;
                let mut total = 0.0;
                let mut contrasts = [0.0; 72];
                let mut count = 0;
                let mut changes = 0;
                let mut first = false;
                let mut previous = false;
                for (i, &(dx, sin)) in self.directions.iter().enumerate() {
                    let dy = sin * aspect;
                    let sample = |r: f64| self.ring[point(cx + r * dx, cy + r * dy)];
                    let mut peak = 0.0_f32;
                    for r in rx - 2..=rx + 2 {
                        peak = peak.max(sample(r as f64));
                    }
                    let contrast = peak - sample(rx as f64 * 0.72);
                    contrasts[i] = contrast;
                    total += f64::from(contrast);
                    let on = contrast >= 32.0 && peak >= 145.0;
                    if on {
                        count += 1;
                    }
                    if i == 0 {
                        first = on;
                    } else if previous != on {
                        changes += 1;
                    }
                    previous = on;
                }
                if total > best {
                    best = total;
                    coverage = count;
                    transitions = changes + i32::from(first != previous);
                    contrasts.sort_unstable_by(f32::total_cmp);
                    median = (contrasts[35] + contrasts[36]) / 2.0;
                }
            }
        }
        if coverage < 22 || best < 22.0 * 72.0 {
            return State::Unknown;
        }
        let mut bright = 0;
        for row in pixels[center - 12 * W - 12..].chunks(W).take(25) {
            for &[b, g, r, _] in &row[..25] {
                let v = r.max(g).max(b);
                if v >= 200 && u16::from(r.min(g).min(b)) * 255 >= u16::from(v) * 125 {
                    bright += 1;
                }
            }
        }
        if (coverage >= 42 && transitions <= 10)
            || (coverage >= 36 && transitions <= 6)
            || (transitions <= 10 && bright >= 170 && median >= 65.0)
        {
            State::Hit
        } else {
            State::Miss
        }
    }

    fn red_candidates(&mut self, out: &mut Vec<Candidate>) {
        // Keep the original mask for sampling while flood fill consumes red.
        for (value, &red) in self.ring.iter_mut().zip(&self.red) {
            *value = u8::from(red) as f32;
        }
        // The scaled white plane is dead once the byte response is ready.
        let queue = &mut self.scratch;
        let mut next = 0;
        while let Some(offset) = next_red(&self.red[next..]) {
            let i = next + offset;
            next = i + 1;
            let (mut left, mut right, mut top, mut bottom) = (i % W, i % W, i / W, i / W);
            self.red[i] = false;
            queue[0] = i as u32;
            let mut size = 1;
            let mut head = 0;
            while head < size {
                let p = queue[head] as usize;
                head += 1;
                let (x, y) = (p % W, p / W);
                left = left.min(x);
                right = right.max(x);
                top = top.min(y);
                bottom = bottom.max(y);
                for row in y.saturating_sub(4)..=(y + 4).min(H - 1) {
                    for col in x.saturating_sub(4)..=(x + 4).min(W - 1) {
                        let p = row * W + col;
                        if self.red[p] {
                            self.red[p] = false;
                            queue[size] = p as u32;
                            size += 1;
                        }
                    }
                }
            }
            let w = (right - left + 9) as f64;
            let h = (bottom - top + 9) as f64;
            if !(90..=2200).contains(&size)
                || !(42.0..=130.0).contains(&w)
                || !(32.0..=115.0).contains(&h)
                || w < 0.85 * h
                || w > 1.68 * h
                || (size as f64) < 0.032 * w * h
                || size as f64 > 0.34 * w * h
            {
                continue;
            }
            let x = left as f64 - 4.0 + w * 0.5;
            let y = top as f64 - 4.0 + h * 0.5;
            if let Some(candidate) =
                red_candidate(|i| self.ring[i] != 0., &self.directions, x, y, w, h)
            {
                out.push(candidate);
            }
        }
    }
}

// Flood fill clears neighbors, so resume on the live mask after each component.
fn next_red<T: Copy + Default + Eq>(red: &[T]) -> Option<usize> {
    #[cfg(target_arch = "x86_64")]
    {
        let (blocks, tail) = red.as_chunks::<64>();
        for (i, block) in blocks.iter().enumerate() {
            if block != &[T::default(); 64] {
                return block
                    .iter()
                    .position(|&v| v != T::default())
                    .map(|x| i * 64 + x);
            }
        }
        tail.iter()
            .position(|&v| v != T::default())
            .map(|x| blocks.len() * 64 + x)
    }
    #[cfg(not(target_arch = "x86_64"))]
    red.iter().position(|&v| v != T::default())
}

fn red_candidate(
    mask: impl Fn(usize) -> bool,
    directions: &[(f64, f64); 72],
    x: f64,
    y: f64,
    w: f64,
    h: f64,
) -> Option<Candidate> {
    let cx = x.round_ties_even();
    let cy = y.round_ties_even();
    let red = |x, y| mask(point(x, y));
    let mut center = 0;
    for dy in -10..=10 {
        for dx in -12..=12 {
            center += i32::from(red(cx + f64::from(dx), cy + f64::from(dy)));
        }
    }
    if center < 6 {
        return None;
    }
    let mut outer = 0;
    let mut inner = 0;
    for &(cos, sin) in directions.iter().step_by(2) {
        let dx = 0.4 * w * cos;
        let dy = 0.4 * h * sin;
        if red(x + dx * 0.52, y + dy * 0.52) {
            inner += 1;
        }
        if (-2..=2).any(|a| (-2..=2).any(|b| red(x + dx + f64::from(a), y + dy + f64::from(b)))) {
            outer += 1;
        }
    }
    (outer >= 11 && inner <= 9).then_some(Candidate {
        cx: cx as i32,
        cy: cy as i32,
        score: 0.0,
        state: State::Red,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantizes_before_scaling_and_rejects_bad_lengths() {
        let mut raw = [0; 1080];
        raw[..6].copy_from_slice(&[5, 6, 16, 17, 165, 255]);
        assert!(Detector::new(&raw[..1079], &raw).is_none());
        assert!(Detector::new(&raw, &[0; 1081]).is_none());
        let mut detector = Detector::new(&raw, &raw).unwrap();
        assert_eq!(
            &detector.templates[3].weights[..6],
            &[0, 10, 10, 20, 150, 150]
        );
        assert!(detector.candidates(&[0; 4]).is_empty());
    }

    fn red_ring(frame: &mut [u8], x: usize, y: usize, center: bool) {
        for dy in -20_i32..=20 {
            for dx in -20_i32..=20 {
                let radius = dx * dx + dy * dy;
                if (18 * 18..=400).contains(&radius) || (center && radius <= 4) {
                    let i = (y as i32 + dy) as usize * W + (x as i32 + dx) as usize;
                    frame[i * 4 + 2] = 255;
                }
            }
        }
    }

    #[test]
    fn desktop_recovers_a_detached_center_against_sand_and_rejects_fill() {
        let mut d = Detector::desktop(&[0; 1080], &[0; 1080]).unwrap();
        let mut frame = vec![0; W * H * 4];
        red_ring(&mut frame, 440, 240, true);
        let check = |d: &mut Detector, frame: &[u8]| {
            let markers = d.candidates(frame);
            assert_eq!(markers.len(), 1);
            assert_eq!(
                (markers[0].state, markers[0].cx, markers[0].cy),
                (State::Red, 440, 240)
            );
        };
        check(&mut d, &frame);
        for y in 160..320 {
            for p in &mut frame.as_chunks_mut::<4>().0[y * W + 280..y * W + 600] {
                *p = [60, 85, 165, 255];
            }
        }
        // The same ordinary red threshold now includes the whole beach.
        assert!(d.candidates(&frame).is_empty());
        red_ring(&mut frame, 440, 240, true);
        check(&mut d, &frame);
        frame.fill(0);
        red_ring(&mut frame, 440, 240, false);
        assert!(d.candidates(&frame).is_empty());
    }

    #[test]
    fn white_precedes_red_fallbacks_and_next_frame_starts_clean() {
        let mut frame = vec![0; W * H * 4];
        let mut pattern = [0; 1080];
        for (i, v) in pattern.iter_mut().enumerate() {
            let dx = (i % 30) as i32 - 15;
            let dy = (i / 30) as i32 - 18;
            if (81..=121).contains(&(dx * dx + dy * dy)) || (dx.abs() <= 1 && dy < -10) {
                *v = 165;
                // Equal scores across two scan windows must favor the later center.
                for x in [320, 640] {
                    let p = (400 + dy) as usize * W + (x + dx) as usize;
                    frame[4 * p..4 * p + 3].fill(255);
                }
            }
        }
        red_ring(&mut frame, 200, 45, true);
        red_ring(&mut frame, 801, 200, true);
        red_ring(&mut frame, 300, 300, false);
        red_ring(&mut frame, 200, 500, true);
        let mut detector = Detector::new(&pattern, &pattern).unwrap();
        let candidates = detector.candidates(&frame);
        assert_eq!(candidates.len(), 3, "{candidates:?}");
        let white = candidates[0];
        assert_eq!(
            (white.cx, white.cy, white.state),
            (640, 408, State::Unknown)
        );
        assert!(white.score >= 0.72);
        #[cfg(target_arch = "x86_64")]
        {
            let mut scalar = Detector::new(&pattern, &pattern).unwrap();
            scalar.extract(frame.as_chunks::<4>().0);
            scalar.filter(|_, _, _, _| false);
            for x in [320, 640] {
                let score = scalar
                    .templates
                    .iter()
                    .map(|t| t.correlation(&scalar.highpass, 400 * W + x))
                    .fold(0.0, f64::max);
                assert_eq!(white.score.to_bits(), score.to_bits());
            }
        }
        assert_eq!(
            candidates[1..],
            [
                Candidate {
                    cx: 802,
                    cy: 200,
                    score: 0.0,
                    state: State::Red
                },
                Candidate {
                    cx: 200,
                    cy: 500,
                    score: 0.0,
                    state: State::Red
                },
            ]
        );
        frame.fill(0);
        assert!(detector.candidates(&frame).is_empty());
    }

    #[test]
    fn ring_continuity_distinguishes_hit_from_miss() {
        let mut detector = Detector::new(&[0; 1080], &[0; 1080]).unwrap();
        let pixels = vec![[0; 4]; W * H];
        let center = 352 * W + 640;
        let template = &detector.templates[3];
        for parity in [0, 1] {
            for &(cos, sin) in detector.directions.iter().skip(parity).step_by(2) {
                detector.ring[point(640.0 + 60.0 * cos, 360.0 + 60.0 * (sin * 0.64))] = 255.0;
            }
            let expected = if parity == 0 { State::Miss } else { State::Hit };
            assert_eq!(detector.ring_state(center, template, &pixels), expected);
        }
    }
}

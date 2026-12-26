//! Horizontal heading of one ordinary fish. The head is broad and the
//! narrow tail extends past the body. Motion of the zooming camera does
//! not change this asymmetry. Abstain on ambiguous silhouettes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heading {
    Left,
    Right,
}

const MAX_WIDTH: usize = 192;

fn quantile(bins: &[u32; 256], mut rank: u32) -> u8 {
    for (value, &count) in bins.iter().enumerate() {
        if rank < count {
            return value as u8;
        }
        rank -= count;
    }
    u8::MAX
}

fn brightness(pixel: &[u8; 4]) -> u8 {
    pixel[0].midpoint(pixel[1])
}

/// Tightly cropped, row-major BGRA in model pixels. Only use the result
/// when tracking an isolated target across successive observations.
pub fn fish_heading(bgra: &[u8], width: usize, height: usize) -> Option<Heading> {
    if !(21..=MAX_WIDTH).contains(&width)
        || !(12..=160).contains(&height)
        || width * 5 < height * 6
        || bgra.len() != width * height * 4
    {
        return None;
    }
    let pixels = bgra.as_chunks::<4>().0;
    // Estimate water from the outer eighth of the box. A bright reticle
    // can hide part of the body, so sample its shadow in the lower tail.
    let mut water = [0; 256];
    let mut all = [0; 256];
    let mut samples = 0;
    for (y, row) in pixels.chunks_exact(width).enumerate() {
        let band = (2 * y + 1).abs_diff(height) * 4 > height * 3;
        for (x, pixel) in row.iter().enumerate() {
            let l = usize::from(brightness(pixel));
            all[l] += 1;
            if band || (2 * x + 1).abs_diff(width) * 4 > width * 3 {
                water[l] += 1;
                samples += 1;
            }
        }
    }
    let area = (width * height) as u32;
    let light = quantile(&water, samples * 3 / 5);
    let dark = quantile(&all, area / 12);
    if light.saturating_sub(dark) < 13 {
        return None;
    }
    let cut = (u16::from(light) + u16::from(dark) - 1) / 2;
    let cut = cut.min(149) as u8;
    let mut above = [false; MAX_WIDTH];
    let mut columns = [0u32; MAX_WIDTH];
    let (mut mass, mut edges, mut neighbors) = (0u32, 0u32, 0u32);
    for (y, row) in pixels.chunks_exact(width).enumerate() {
        let mut left = false;
        for (x, pixel) in row.iter().enumerate() {
            let inside = brightness(pixel) <= cut;
            if inside {
                columns[x] += 1;
                mass += 1;
                neighbors += u32::from(above[x]) + u32::from(left);
                edges += u32::from(x == 0 || x + 1 == width) + u32::from(y == 0 || y + 1 == height);
            }
            left = inside;
            above[x] = inside;
        }
    }
    // Reject fragmented schools, clipped bodies and large patches of land.
    if mass * 10 <= area
        || mass * 100 >= area * 54
        || neighbors * 10 < mass * 17
        || edges * 10 > (width + height) as u32
    {
        return None;
    }
    let columns = &columns[..width];
    let moment = |power: i32, origin: f64| {
        columns
            .iter()
            .enumerate()
            .map(|(x, &count)| {
                let u = (2 * x + 1) as f64 / width as f64 - 1.;
                (u - origin).powi(power) * f64::from(count)
            })
            .sum::<f64>()
            / f64::from(mass)
    };
    // In [-1, 1] the centroid leans toward the head while the third
    // central moment points toward the long tail. Require both signals.
    let center = moment(1, 0.);
    let tail = moment(3, center);
    if -center * tail <= 0.0017 {
        return None;
    }
    Some(if center < 0. {
        Heading::Left
    } else {
        Heading::Right
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn silhouette(inside: impl Fn(i32, i32) -> bool) -> Option<Heading> {
        let mut pixels = Vec::new();
        for y in -20..20 {
            for x in -40..40 {
                let v = if inside(x, y) { 83 } else { 150 };
                pixels.extend_from_slice(&[v, v, 30, 255]);
            }
        }
        fish_heading(&pixels, 80, 40)
    }

    #[test]
    fn narrow_tail_and_broad_body() {
        let fish = |x: i32, y: i32| {
            (x + 10).pow(2) + 2 * y * y < 400 || (3..34).contains(&x) && y.abs() <= 2
        };
        assert_eq!(silhouette(fish), Some(Heading::Left));
        assert_eq!(silhouette(|x, y| fish(-x, y)), Some(Heading::Right));
    }

    #[test]
    fn abstain_on_glare_fragmented_shadows_and_symmetric_masks() {
        assert_eq!(silhouette(|_, _| false), None);
        assert_eq!(silhouette(|x, y| x % 7 < 3 && y % 8 < 4), None);
        assert_eq!(silhouette(|x, y| x * x + 3 * y * y < 500), None);
    }
}

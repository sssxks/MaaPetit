//! Local water checks for desktop casts. Coordinates are always 1280×720
//! even when the segmentation model returns a much smaller mask.
const R: usize = 48;
const SIDE: usize = 2 * R + 1;
type Point = [f64; 2];

/// Keep the caller's stride and water labels, without allocating a resized
/// full-screen mask. The predicate is only called inside the supplied bounds.
pub struct CastWater<F> {
    width: usize,
    height: usize,
    wet: F,
}

impl<F: Fn(usize, usize) -> bool> CastWater<F> {
    pub fn new(width: usize, height: usize, wet: F) -> Option<Self> {
        ((1..=32768).contains(&width) && (1..=32768).contains(&height)).then_some(Self {
            width,
            height,
            wet,
        })
    }
    fn map(&self, [x, y]: Point) -> [usize; 2] {
        [
            (x * self.width as f64 / 1280.).round_ties_even() as usize,
            (y * self.height as f64 / 720.).round_ties_even() as usize,
        ]
    }

    /// Require a water margin around all nine points of the proposed lead.
    pub fn safe_lead(&self, [x, y]: Point, [dx, dy]: Point) -> Point {
        let [mx, my] = self.map([10.; 2]).map(|d| d.max(1));
        for i in 0..=8 {
            let [u, v] = self.map([x + dx * i as f64 / 8., y + dy * i as f64 / 8.]);
            if u < mx
                || v < my
                || u >= self.width - mx
                || v >= self.height - my
                || !(v - my..=v + my).all(|j| (u - mx..=u + mx).all(|k| (self.wet)(k, j)))
            {
                return [0.; 2];
            }
        }
        [dx, dy]
    }

    /// Follow the local shoreline normal into the same connected water.
    /// Segmentation can put the center up to five pixels over dry ground.
    pub fn bank_offset(&self, fish: Point) -> Option<[i32; 2]> {
        let [cx, cy] = self.map(fish);
        let [rx, ry] = self.map([R as f64; 2]).map(|r| r.max(1));
        if cx < rx || cy < ry || cx >= self.width - rx || cy >= self.height - ry {
            return None;
        }
        // Nearest-neighbor resize of the inclusive window, with one bit
        // per water pixel. Accumulate binary moments while packing it.
        let mut wet = [0u128; SIDE];
        let mut area = 0;
        let mut sum = [0; 2];
        for (y, row) in wet.iter_mut().enumerate() {
            let j = cy - ry + y * (2 * ry + 1) / SIDE;
            let mut xsum = 0;
            for x in 0..SIDE {
                let i = cx - rx + x * (2 * rx + 1) / SIDE;
                let bit = (self.wet)(i, j);
                *row |= (bit as u128) << x;
                xsum += usize::from(bit) * x;
            }
            let n = row.count_ones() as usize;
            area += n;
            sum[0] += xsum;
            sum[1] += n * y;
        }
        if !(34 * SIDE * SIDE..=85 * SIDE * SIDE).contains(&(100 * area))
            || wet[R - 4..=R + 4]
                .iter()
                .all(|row| row & (0x1ff << (R - 4)) == 0)
        {
            return None;
        }
        let [nx, ny] = sum.map(|s| s as f64 / area as f64 - R as f64);
        let norm = nx.hypot(ny);
        if norm < 6. || deep(&wet, R, R, &OPEN) {
            return None;
        }
        let mut entered = false;
        for distance in 1..=26 {
            let [dx, dy] = [nx, ny].map(|v| (distance as f64 * v / norm).round_ties_even() as i32);
            let [x, y] = [dx, dy].map(|v| (R as i32 + v) as usize);
            if wet[y] & (1 << x) == 0 {
                if entered || distance > 5 {
                    return None;
                }
                continue;
            }
            entered = true;
            if distance >= 5 && deep(&wet, x, y, &ROOM) {
                return Some([dx, dy]);
            }
        }
        None
    }
}

// OpenCV's L2 3×3 chamfer uses 0.955 per straight and 1.3693 per
// diagonal. Only two distance thresholds are queried. Each row of the
// corresponding footprint fits in one word. Ignore points outside the crop.
const fn radii<const N: usize>(minimum: usize) -> [usize; N] {
    let mut spans = [0; N];
    let mut y = 0;
    while y < N {
        let mut x = 0;
        while x < N {
            let cost = x.abs_diff(y) * 9550 + (if x < y { x } else { y }) * 13693;
            if cost >= minimum * 10000 {
                break;
            }
            spans[y] = x;
            x += 1;
        }
        y += 1;
    }
    spans
}

const OPEN: [usize; 28] = radii(26);
const ROOM: [usize; 26] = radii(24);

fn deep(wet: &[u128; SIDE], x: usize, y: usize, spans: &[usize]) -> bool {
    let r = spans.len() - 1;
    (y.saturating_sub(r)..=(y + r).min(SIDE - 1)).all(|j| {
        let dx = spans[j.abs_diff(y)];
        let start = x.saturating_sub(dx);
        let end = (x + dx + 1).min(SIDE);
        let mask = (1u128 << end) - (1u128 << start);
        wet[j] & mask == mask
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_bank_normal_stays_in_the_same_pond_and_requires_room_for_the_ring() {
        let slope = CastWater::new(1280, 720, |x, y| x >= y + 300).unwrap();
        let step = slope.bank_offset([710., 400.]).unwrap();
        assert!(step[0] > 0 && step[1] < 0);
        for point in [[670., 400.], [810., 400.], [10., 10.]] {
            assert_eq!(slope.bank_offset(point), None);
        }
        let divided = CastWater::new(1280, 720, |x, _| x >= 699 && x != 720).unwrap();
        assert_eq!(divided.bank_offset([710., 400.]), None);
    }

    #[test]
    fn a_lead_cannot_skip_a_thin_barrier_or_leave_the_map() {
        let water = CastWater::new(320, 192, |x, _| x != 157).unwrap();
        let lead = [40., 0.];
        assert_eq!(water.safe_lead([570., 275.], lead), lead);
        assert_eq!(water.safe_lead([610., 275.], lead), [0.; 2]);
        assert_eq!(water.safe_lead([1240., 275.], lead), [0.; 2]);
    }
}

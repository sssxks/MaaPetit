//! Session feedback from ordinary casts in recognition pixels.
use super::flick::{FlickDirection, norm};

#[derive(Debug, Clone)]
struct Window<T, const N: usize> {
    values: [T; N],
    len: usize,
}

impl<T: Default + Copy, const N: usize> Default for Window<T, N> {
    fn default() -> Self {
        Self {
            values: [T::default(); N],
            len: 0,
        }
    }
}

impl<T: Copy, const N: usize> Window<T, N> {
    fn push(&mut self, value: T) {
        if self.len == N {
            self.values.copy_within(1.., 0);
        } else {
            self.len += 1;
        }
        self.values[self.len - 1] = value;
    }
    fn samples(&self) -> &[T] {
        &self.values[..self.len]
    }
}

fn sorted_median(values: &[f64]) -> f64 {
    let mid = values.len() / 2;
    if values.len().is_multiple_of(2) {
        (values[mid - 1] + values[mid]) / 2.
    } else {
        values[mid]
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PondCurve {
    pub packets: [f64; 2],
    pub gains: [f64; 2],
}

impl PondCurve {
    fn gain(self, packet: f64) -> f64 {
        let [lo, hi] = self.packets;
        let [a, b] = self.gains;
        let weight = 1_f64.min((packet - lo) / (hi - lo)).max(0.);
        a + weight * (b - a)
    }
}

#[derive(Debug, Default, Clone)]
pub struct PondResponse {
    latencies: Window<f64, 5>,
    locks: Window<(f64, bool), 16>,
    axes: [Window<(f64, f64), 16>; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PondError {
    ZeroDivision,
    InfiniteCommand,
    NanCommand,
}

impl PondResponse {
    pub fn locks(&self) -> &[(f64, bool)] {
        self.locks.samples()
    }
    pub fn samples(&self, axis: FlickDirection) -> &[(f64, f64)] {
        self.axes[axis as usize].samples()
    }

    pub fn replace_delays(&mut self, samples: impl IntoIterator<Item = f64>) {
        self.latencies.len = 0;
        for seconds in samples {
            self.record_delay(seconds);
        }
    }

    pub fn replace_locks(&mut self, samples: impl IntoIterator<Item = (f64, bool)>) {
        self.locks.len = 0;
        for sample in samples {
            self.locks.push(sample);
        }
    }

    pub fn replace_samples(
        &mut self,
        axis: FlickDirection,
        samples: impl IntoIterator<Item = (f64, f64)>,
    ) {
        let window = &mut self.axes[axis as usize];
        window.len = 0;
        for sample in samples {
            window.push(sample);
        }
    }

    pub fn record_delay(&mut self, seconds: f64) {
        self.latencies.push(seconds);
    }

    pub fn delay(&self, fallback: f64) -> f64 {
        let mut timing = self.latencies.values;
        if self.latencies.len == 0 {
            fallback
        } else {
            let values = &mut timing[..self.latencies.len];
            // Match Python's stable short-list sort. NaNs compare neither
            // less nor greater, so a total ordering can change the median.
            if values.len() > 1 {
                let descending = values[1] < values[0];
                let mut run = 2;
                while run < values.len() && (values[run] < values[run - 1]) == descending {
                    run += 1;
                }
                if descending {
                    values[..run].reverse();
                }
                for i in run..values.len() {
                    let (mut low, mut high) = (0, i);
                    while low < high {
                        let mid = (low + high) / 2;
                        if values[i] < values[mid] {
                            high = mid;
                        } else {
                            low = mid + 1;
                        }
                    }
                    values[low..=i].rotate_right(1);
                }
            }
            sorted_median(values)
        }
    }

    /// Measure against the real center, never the commanded intercept.
    pub fn record_lock(&mut self, offset: [f64; 2], hit: bool) -> f64 {
        let radius = norm(offset);
        self.locks.push((radius, hit));
        radius
    }

    pub fn margin(&self) -> f64 {
        let locks = self.locks.samples();
        let miss = locks
            .iter()
            .filter_map(|&(r, hit)| (!hit).then_some(r))
            .reduce(|a, b| if b < a { b } else { a })
            .unwrap_or(f64::INFINITY);
        locks
            .iter()
            .filter_map(|&(r, hit)| (hit && r < miss).then_some(r))
            .fold(0., f64::max)
    }

    /// Packet is the actual vector length per event, units are per axis.
    pub fn observe_axis(
        &mut self,
        axis: FlickDirection,
        packet: f64,
        units: i64,
        pixels: f64,
    ) -> Option<f64> {
        let gain = Self::axis_gain(packet, units, pixels)?;
        self.axes[axis as usize].push((packet, gain));
        Some(gain)
    }

    pub fn axis_gain(packet: f64, units: i64, pixels: f64) -> Option<f64> {
        if units.unsigned_abs() < 60
            || pixels.abs() < 12.
            || units as f64 * pixels <= 0.
            || packet <= 0.
        {
            return None;
        }
        let gain = units as f64 / pixels;
        (gain.is_finite() && packet.is_finite()).then_some(gain)
    }

    pub fn curve(&self, axis: FlickDirection) -> Option<PondCurve> {
        let window = &self.axes[axis as usize];
        let n = window.len;
        if n < 4 {
            return None;
        }
        let mut points = window.values;
        let points = &mut points[..n];
        points.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
        let split = (2..n - 1)
            .filter(|&i| points[i - 1].0 != points[i].0)
            .min_by_key(|i| (i * 2).abs_diff(n))?;
        let mut packets = [0.; 16];
        let mut gains = [0.; 16];
        for (i, &(p, g)) in points.iter().enumerate() {
            packets[i] = p;
            gains[i] = g;
        }
        let (slow, fast) = gains[..n].split_at_mut(split);
        slow.sort_unstable_by(f64::total_cmp);
        fast.sort_unstable_by(f64::total_cmp);
        // Overlapping ranges also fit a linear device with measurement noise.
        if slow[0] <= fast[fast.len() - 1] {
            return None;
        }
        Some(PondCurve {
            packets: [
                sorted_median(&packets[..split]),
                sorted_median(&packets[split..n]),
            ],
            gains: [sorted_median(slow), sorted_median(fast)],
        })
    }

    /// Solve at each possible packet count and reject inconsistent splits.
    pub fn command(
        &self,
        travel: [f64; 2],
        gains: [f64; 2],
        budget: i32,
    ) -> Result<Option<[i64; 2]>, PondError> {
        let curves = [self.curve(FlickDirection::X), self.curve(FlickDirection::Y)];
        if curves.iter().all(Option::is_none) {
            return Ok(None);
        }
        let input = |packet| {
            std::array::from_fn::<_, 2, _>(|i| {
                travel[i] * curves[i].map_or(gains[i], |c| c.gain(packet))
            })
        };
        for count in 1..=budget {
            let count = f64::from(count);
            let (mut low, mut high) = (0., norm([460., 260.]));
            while (high - low) * count > 0.25 {
                let mid = (low + high) / 2.;
                if norm(input(mid)) > mid * count {
                    low = mid;
                } else {
                    high = mid;
                }
            }
            let [dx, dy] = input(high).map(f64::round_ties_even);
            for value in [dx, dy] {
                if value.is_nan() {
                    return Err(PondError::NanCommand);
                }
                if value.is_infinite() {
                    return Err(PondError::InfiniteCommand);
                }
            }
            if (dx.abs() / 460.)
                .ceil()
                .max((dy.abs() / 260.).ceil())
                .max(1.)
                == count
            {
                return Ok(Some([dx as i64, dy as i64]));
            }
        }
        Ok(None)
    }
}

mod motion;
pub use motion::{
    POND_MAX_INTERVAL, POND_MAX_SPEED, PondDisplacement, PondFrame, PondMotion, PondStep,
    REST_SECONDS, SWIM_SECONDS, remaining_fraction,
};

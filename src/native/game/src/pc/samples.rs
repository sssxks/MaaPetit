//! Short, fixed-size calibration histories, oldest sample first.
#[derive(Debug, Clone)]
pub(super) struct Window<T, const N: usize> {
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
    pub(super) fn push(&mut self, value: T) {
        if self.len == N {
            self.values.copy_within(1.., 0);
        } else {
            self.len += 1;
        }
        self.values[self.len - 1] = value;
    }
    pub(super) fn clear(&mut self) {
        self.len = 0;
    }

    pub(super) fn samples_mut(&mut self) -> &mut [T] {
        &mut self.values[..self.len]
    }

    pub(super) fn samples(&self) -> &[T] {
        &self.values[..self.len]
    }
}

pub(super) fn sorted_median(values: &[f64]) -> f64 {
    let mid = values.len() / 2;
    if values.len().is_multiple_of(2) {
        (values[mid - 1] + values[mid]) / 2.
    } else {
        values[mid]
    }
}

use crate::INVALID_LAYOUT;
use std::collections::HashMap;

pub type Point = (i32, i32);
pub type Vector = (f64, f64);

#[derive(Clone, Copy, Debug)]
pub struct Shape {
    rows: usize,
    cols: usize,
}

impl Shape {
    pub fn new(rows: usize, cols: usize) -> Result<Self, &'static str> {
        match rows.checked_mul(cols) {
            None | Some(0) => Err(INVALID_LAYOUT),
            Some(_) => Ok(Self { rows, cols }),
        }
    }

    pub fn area(self) -> usize {
        self.rows * self.cols
    }

    // Clockwise. A strip has two distinct corners and a single tile has one.
    pub fn corners(self) -> impl Iterator<Item = usize> {
        let right = self.cols - 1;
        let bottom = self.area() - self.cols;
        [
            Some(0),
            (right > 0).then_some(right),
            (bottom > 0).then_some(bottom + right),
            (bottom > 0 && right > 0).then_some(bottom),
        ]
        .into_iter()
        .flatten()
    }

    // Interpolate the offsets rather than the points to preserve perspective.
    // Unmeasured corners contribute zero correction.
    pub fn align(
        self,
        points: &mut [Point],
        measured: &HashMap<usize, Point>,
    ) -> Result<(), &'static str> {
        if points.len() != self.area() {
            return Err(INVALID_LAYOUT);
        }
        let offset = |i: usize| {
            let (x, y) = points[i];
            let &(u, v) = measured.get(&i).unwrap_or(&points[i]);
            (f64::from(u) - f64::from(x), f64::from(v) - f64::from(y))
        };
        let (tl, tr) = (offset(0), offset(self.cols - 1));
        let (bl, br) = (offset(self.area() - self.cols), offset(self.area() - 1));
        for (r, row) in points.chunks_exact_mut(self.cols).enumerate() {
            let v = r as f64 / (self.rows - 1).max(1) as f64;
            let left = blend(tl, bl, v);
            let right = blend(tr, br, v);
            for (c, (x, y)) in row.iter_mut().enumerate() {
                let u = c as f64 / (self.cols - 1).max(1) as f64;
                let (dx, dy) = blend(left, right, u);
                *x = x
                    .checked_add(dx.round_ties_even() as i32)
                    .ok_or(INVALID_LAYOUT)?;
                *y = y
                    .checked_add(dy.round_ties_even() as i32)
                    .ok_or(INVALID_LAYOUT)?;
            }
        }
        Ok(())
    }
}

fn blend(a: Vector, b: Vector, t: f64) -> Vector {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
}

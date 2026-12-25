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
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub center: Point,
    pub right: Vector,
    pub down: Vector,
    pub perspective: f64,
}

impl Grid {
    pub fn point(self, col: i32, row: i32) -> Point {
        let (c, r) = (f64::from(col), f64::from(row));
        let scale = 1.0 / (1.0 - self.perspective * r);
        let project = |origin: i32, dx: f64, dy: f64| {
            (f64::from(origin) + (dx * c + dy * r) * scale).round_ties_even() as i32
        };
        (
            project(self.center.0, self.right.0, self.down.0),
            project(self.center.1, self.right.1, self.down.1),
        )
    }

    pub fn pitch(self) -> f64 {
        self.right.0.hypot(self.right.1)
    }

    pub fn same_tile(self, a: Point, b: Point) -> bool {
        f64::from(a.0.abs_diff(b.0)) <= 0.38 * self.right.0
            && f64::from(a.1.abs_diff(b.1)) <= 0.38 * self.down.1
    }

    /// Find a fully reachable rectangle. Prefer layouts without obstructions,
    /// then the closest to the view center, then the earliest in row-major order.
    pub fn fit(
        self,
        shape: Shape,
        center: Point,
        radius: u16,
        visibility: impl Fn(Point) -> Visibility,
    ) -> Vec<Point> {
        let radius = i32::from(radius);
        let width = (2 * radius + 1) as usize;
        if shape.rows > width || shape.cols > width {
            return vec![];
        }
        let mut visible = HashMap::new();
        for row in -radius..=radius {
            for col in -radius..=radius {
                let point = self.point(col, row);
                let state = visibility(point);
                if state != Visibility::Hidden {
                    visible.insert((col, row), (point, state));
                }
            }
        }
        if shape.area() > visible.len() {
            return vec![];
        }
        let mut best = None;
        let last_col = shape.cols as i32 - 1;
        let last_row = shape.rows as i32 - 1;
        for (&(left, top), &((x, y), _)) in &visible {
            let Some(&((u, v), _)) = visible.get(&(left + last_col, top + last_row)) else {
                continue;
            };
            // Twice the distance in each axis keeps exact ties for half-pixel centers.
            let dx = i128::from(x) + i128::from(u) - 2 * i128::from(center.0);
            let dy = i128::from(y) + i128::from(v) - 2 * i128::from(center.1);
            let distance = dx * dx + dy * dy;
            let mut covered = false;
            let full = (top..=top + last_row).all(|r| {
                (left..=left + last_col).all(|c| {
                    let Some((_, state)) = visible.get(&(c, r)) else {
                        return false;
                    };
                    covered |= *state == Visibility::Covered;
                    true
                })
            });
            let rank = (covered, distance, top, left);
            if full && best.is_none_or(|current| rank < current) {
                best = Some(rank);
            }
        }
        let Some((_, _, top, left)) = best else {
            return vec![];
        };
        let mut points = Vec::with_capacity(shape.area());
        for r in top..=top + last_row {
            for c in left..=left + last_col {
                points.push(visible[&(c, r)].0);
            }
        }
        points
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    Hidden,
    Covered,
    Clear,
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRID: Grid = Grid {
        center: (0, 0),
        right: (10., 0.),
        down: (0., 10.),
        perspective: 0.,
    };

    #[test]
    fn fit_uses_the_adapters_visibility_and_breaks_ties_in_reading_order() {
        let pair = Shape::new(1, 2).unwrap();
        let fit = |blocked| {
            GRID.fit(pair, (0, 0), 1, |p| match p {
                (_, 0) if p == (0, 0) => blocked,
                (_, 0) => Visibility::Clear,
                _ => Visibility::Hidden,
            })
        };
        assert_eq!(fit(Visibility::Clear), [(-10, 0), (0, 0)]);
        assert_eq!(fit(Visibility::Covered), [(-10, 0), (0, 0)]);
        assert!(fit(Visibility::Hidden).is_empty());
    }

    #[test]
    fn a_clear_layout_beats_a_closer_covered_one() {
        let single = Shape::new(1, 1).unwrap();
        let points = GRID.fit(single, (0, 0), 1, |p| match p {
            (0, 0) => Visibility::Covered,
            (10, 10) => Visibility::Clear,
            _ => Visibility::Hidden,
        });
        assert_eq!(points, [(10, 10)]);
    }
}

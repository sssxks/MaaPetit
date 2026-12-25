//! Placement in the normalized 1280 × 720 construction view.
//! No host OS or input backend is required to replay a calibration.

use petit_flower::grid::{Grid, Point, Shape, Visibility};

pub const BOTTOM_SHADE_Y: i32 = 600;

pub fn occlusion(expected: Point, center: Point) -> petit_flower::vision::Occlusion {
    petit_flower::vision::Occlusion {
        shaded: expected.1 >= BOTTOM_SHADE_Y,
        near_header: expected.1 < 100,
        meter: over_load_meter(center),
        name: center.0 <= 275 && center.1 < 100,
    }
}

pub const HEADER_BOTTOM: i32 = 70;
pub const DRAG_SIDE: i32 = 60;
pub const DRAG_TOP: i32 = 50;
pub const DRAG_BOTTOM: i32 = 670;

/// The game starts panning within 100 physical pixels of a content edge.
/// Size excludes letterboxing. Use the 16:10 header limit only on native fullscreen.
pub fn drag_limits((width, height): Point, fullscreen: bool) -> (i32, DragArea) {
    let width = if width > 0 { width as u32 } else { 1280 };
    let height = if height > 0 { height as u32 } else { 1080 };
    let side = DRAG_SIDE.max(128_000u32.div_ceil(width) as i32);
    let margin = DRAG_TOP.max(72_000u32.div_ceil(height) as i32);
    let top = if fullscreen {
        margin.max(HEADER_BOTTOM)
    } else {
        margin
    };
    (
        side,
        DragArea {
            top,
            bottom: 720 - margin,
        },
    )
}

/// Press inside the rounded card, leave the pan zone, then hold above the bar.
pub fn pickup(
    (x, y): Point,
    (w, h): Point,
    side: i32,
    bottom: i32,
) -> Result<[Point; 3], &'static str> {
    if !(0..1280).contains(&x)
        || !(0..720).contains(&y)
        || !(1..=1280).contains(&w)
        || !(1..=720).contains(&h)
        || !(0..=640).contains(&side)
        || !(0..720).contains(&bottom)
    {
        return Err("无法安全拖起花卡，请检查画面尺寸。");
    }
    let safe = x.clamp(side, 1280 - side);
    let reach = 2 * w / 5;
    let press = (
        safe.clamp(x - reach, x + reach),
        bottom.clamp(y - 2 * h / 5, y),
    );
    // Keep the initial slope steeper than a horizontal inventory swipe.
    let rise = 24 + (safe.abs_diff(press.0) * h as u32).div_ceil(w as u32) as i32;
    let lift = (safe, (press.1 - rise).clamp(0, bottom));
    let hold = (
        (safe + (safe - x).signum() * (w / 2)).clamp(0, 1279),
        (lift.1 - 96).max(0),
    );
    Ok([press, lift, hold])
}

pub fn over_load_meter((x, y): Point) -> bool {
    (900..=1025).contains(&x) && y < HEADER_BOTTOM
}

pub fn clear_of_controls((x, y): Point, pitch: f64) -> bool {
    let top = if (390..=875).contains(&x) {
        24.max((pitch * 0.45).round_ties_even() as i32)
    } else {
        110
    };
    (45..=1160).contains(&x) && (top..=488).contains(&y)
}

pub fn reachable(center: Point, pointer: Point, grid: Grid) -> bool {
    let (x, y) = pointer;
    let name = x < 245 && y < HEADER_BOTTOM;
    let shortcuts = x < 120 && y < 130;
    !name && !shortcuts && !over_load_meter(pointer) && grid.same_tile(center, pointer)
}

#[derive(Clone, Copy)]
pub struct DragArea {
    pub top: i32,
    pub bottom: i32,
}

impl DragArea {
    pub fn cursor(self, (mut x, mut y): Point) -> Point {
        y = self.top.max(self.bottom.min(y));
        // Avoid rounding a cursor at the header boundary back into the meter.
        if over_load_meter((x, y.saturating_sub(1))) {
            if y >= HEADER_BOTTOM + 1 - (x - 895) {
                y = HEADER_BOTTOM + 1;
            } else {
                x = 895;
            }
        } else if y < HEADER_BOTTOM && (240..248).contains(&x) {
            x = 248;
        }
        (x.clamp(DRAG_SIDE, 1280 - DRAG_SIDE), y)
    }

    pub fn can_preview(self, point: Point, grid: Grid) -> bool {
        let cursor = self.cursor(point);
        let (x, y) = point;
        // Only the default top margin has room for a perspective correction.
        let center = if self.top == DRAG_TOP
            && cursor.1 == self.top
            && y < self.top
            && f64::from(self.top.abs_diff(y)) <= 0.44 * grid.down.1
        {
            (x, self.top)
        } else {
            point
        };
        reachable(center, cursor, grid)
    }

    pub fn fit(self, grid: Grid, shape: Shape) -> Vec<Point> {
        let pitch = grid.pitch().min(grid.down.1);
        if !pitch.is_finite() || pitch < 1.0 {
            return vec![];
        }
        let radius = (1280.0 / pitch).ceil() as u16;
        let margin = (grid.down.1 * 0.5).round_ties_even() as i32;
        grid.fit(shape, (640, 360), radius, |p| {
            if !(margin..720 - margin).contains(&p.1) || !self.can_preview(p, grid) {
                Visibility::Hidden
            } else if self.top < HEADER_BOTTOM && over_load_meter(p) {
                Visibility::Covered
            } else {
                Visibility::Clear
            }
        })
    }
}

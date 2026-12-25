//! Touch coordinates for the construction HUD. The host owns the contact
//! and must keep it down through preview, including on a cancelled drag.
use petit_flower::grid::{Grid, Point, Shape, Vector};
use petit_hud::flower::{self, DragArea};
use petit_task::flower::MAX_SIDE;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;

const INVALID: &str = "触控画面或网格参数无效。";

#[derive(Deserialize)]
struct Request {
    /// Left, top, width and height of the game content in physical pixels.
    view: [i32; 4],
    fullscreen: bool,
    action: Action,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Pickup {
        center: Point,
        size: Point,
        recall: Point,
    },
    Layout {
        rows: usize,
        cols: usize,
        center: Point,
        right: Vector,
        down: Vector,
        #[serde(default)]
        perspective: f64,
        #[serde(default)]
        measured: Vec<(usize, Point)>,
    },
}

fn inside((x, y): Point) -> bool {
    (0..1280).contains(&x) && (0..720).contains(&y)
}

fn layout(
    grid: Grid,
    shape: Shape,
    area: DragArea,
    measured: Vec<(usize, Point)>,
) -> Result<Vec<Point>, &'static str> {
    // Reject degenerate grids before enumerating candidate origins.
    if !inside(grid.center)
        || !(8.0..=512.).contains(&grid.right.0)
        || !(8.0..=512.).contains(&grid.down.1)
        || grid.right.1.abs() >= grid.right.0
        || grid.down.0.abs() >= grid.down.1
        || grid.perspective.abs() * (1280.0 / grid.pitch().min(grid.down.1)).ceil() >= 1.0
    {
        return Err(INVALID);
    }
    let mut points = area.fit(grid, shape);
    if points.is_empty() {
        return Err("拖花后放不下完整阵型，请调整视角或缩小阵型。");
    }
    let mut corners = HashMap::new();
    for (i, point) in measured {
        if !shape.corners().any(|corner| corner == i)
            || !inside(point)
            || !grid.same_tile(points[i], point)
            || corners.insert(i, point).is_some()
        {
            return Err("角格测量与网格不符，请重新定位。");
        }
    }
    shape.align(&mut points, &corners)?;
    Ok(points)
}

pub(super) fn touch(input: &[u8]) -> Result<Value, &'static str> {
    let Request {
        view: [left, top, width, height],
        fullscreen,
        action,
    } = serde_json::from_slice(input).map_err(|_| INVALID)?;
    if left < 0
        || top < 0
        || width <= 0
        || height <= 0
        || left.checked_add(width).is_none()
        || top.checked_add(height).is_none()
    {
        return Err(INVALID);
    }
    let (side, area) = flower::drag_limits((width, height), fullscreen);
    if side >= 640 || area.top >= area.bottom {
        return Err(INVALID);
    }
    let physical = |(x, y): Point| {
        let scale = |v: i32, extent: i32, span: i64| {
            (((i64::from(v) * i64::from(extent) + span / 2) / span) as i32).min(extent - 1)
        };
        (left + scale(x, width, 1280), top + scale(y, height, 720))
    };
    match action {
        Action::Pickup {
            center,
            size,
            recall,
        } => {
            if !inside(recall) {
                return Err(INVALID);
            }
            let [press, lift, hold] =
                flower::pickup(center, size, side, area.bottom)?.map(physical);
            Ok(json!({"press":press,"lift":lift,"hold":hold,"recall":physical(recall)}))
        }
        Action::Layout {
            rows,
            cols,
            center,
            right,
            down,
            perspective,
            measured,
        } => {
            if rows.max(cols) > MAX_SIDE {
                return Err(INVALID);
            }
            let shape = Shape::new(rows, cols)?;
            let grid = Grid {
                center,
                right,
                down,
                perspective,
            };
            let points = layout(grid, shape, area, measured)?;
            let sites: Vec<_> = points
                .into_iter()
                .map(|point| {
                    if !inside(point) || !area.can_preview(point, grid) {
                        return Value::Null;
                    }
                    let cursor = area.cursor(point);
                    json!({"center":point,"cursor":cursor,"touch":physical(cursor),
                       "covered":!flower::clear_of_controls(point,grid.pitch())})
                })
                .collect();
            Ok(json!({"corners":shape.corners().collect::<Vec<_>>(),"sites":sites}))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(action: Value) -> Result<Value, &'static str> {
        touch(
            json!({"view":[120,20,1920,1080],"fullscreen":false,"action":action})
                .to_string()
                .as_bytes(),
        )
    }

    #[test]
    fn inset_content_and_clipped_card() {
        let path = run(json!({"op":"pickup","center":[30,680],"size":[80,80],"recall":[640,680]}))
            .unwrap();
        assert_eq!(path["press"], json!([213, 1000]));
        assert_eq!(path["lift"], json!([221, 956]));
        assert_eq!(path["hold"], json!([281, 812]));
        assert_eq!(path["recall"], json!([1080, 1040]));
    }

    #[test]
    fn corner_adjustments_are_relative_to_the_original_projection() {
        let mut action = json!({"op":"layout","rows":1,"cols":3,"center":[640,360],"right":[50,0],"down":[0,50]});
        let initial = run(action.clone()).unwrap();
        assert_eq!(initial["corners"], json!([0, 2]));
        assert_eq!(initial["sites"][1]["touch"], json!([1080, 560]));
        action["measured"] = json!([[0, [594, 358]], [2, [690, 360]]]);
        assert_eq!(
            run(action.clone()).unwrap()["sites"][1]["touch"],
            json!([1083, 559])
        );
        for bad in [
            json!([[1, [640, 360]]]),
            json!([[0, [690, 360]]]),
            json!([[0, [590, 360]], [0, [590, 360]]]),
        ] {
            action["measured"] = bad;
            assert!(run(action.clone()).is_err());
        }
    }
}

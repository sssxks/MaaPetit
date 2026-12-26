use super::{grid, inventory::Card, screen::Button, Result, Screen, Workbench};
use petit_flower::{Grid, Point, Shape, Target};
use petit_hud::{can_reach_tile, DragArea};
use std::collections::{HashMap, HashSet};

const CENTER: Point = (640, 360);
const MAP: Point = (640, 256);

pub(super) struct Board<'a> {
    pub bench: &'a Workbench<'a>,
    pub area: DragArea,
    pub base: Screen,
    pub occupied: Option<Point>,
    side: i32,
}

#[derive(Debug, PartialEq)]
pub(super) enum Preview {
    Green(Point),
    Blocked(Point),
    Unreadable,
}

pub(super) enum DropDecision<T> {
    Recall(T),
    Release(T),
}

fn close(a: Point, b: Point, tolerance: f64) -> bool {
    f64::from(a.0.abs_diff(b.0)).hypot(f64::from(a.1.abs_diff(b.1))) <= tolerance
}

impl Workbench<'_> {
    fn align_rows(&self, shape: Shape, rows: usize, area: DragArea) -> Result<()> {
        for _ in 0..2 {
            let mut grid = None;
            for p in [(640, 320), MAP] {
                self.io.move_to(p, 250)?;
                grid = grid::near(&self.io.capture()?, p);
                if grid.is_some() {
                    break;
                }
            }
            let Some(mut grid) = grid else { break };
            if !area.fit(grid, shape).is_empty() {
                break;
            }
            let middle = f64::from(area.top + area.bottom) * 0.5;
            let pitch = grid.down.1;
            let dy = middle - f64::from(grid.center.1);
            let first = (dy / pitch - (rows - 1) as f64 * 0.5).round_ties_even() as i32;
            let shift = (middle
                - f64::from(grid.point(0, first).1 + grid.point(0, first + rows as i32 - 1).1)
                    * 0.5)
                .round_ties_even() as i32;
            grid.center.1 += shift;
            if shift == 0 || area.fit(grid, shape).is_empty() {
                break;
            }
            let ms = if area.top > petit_hud::DRAG_TOP {
                (130. * f64::from(shift.abs()) / pitch).clamp(40., 130.) as u64
            } else {
                65
            };
            self.io.key(if shift > 0 { b'W' } else { b'S' }, ms)?;
            self.io.wait(550)?;
        }
        Ok(())
    }

    pub fn prepare_camera(&self, shape: Shape, rows: usize) -> Result<Board<'_>> {
        let (side, area) = petit_hud::drag_limits(self.io.dimensions(), false);
        self.io.log("正在检查镜头层数，请暂时松开鼠标。");
        let frame = self.park(false)?;
        self.assets.check_bar(&frame)?;
        let selector = self
            .assets
            .button(&frame, Button::Selector)
            .ok_or("无法识别右侧层数控件。")?;
        if self.assets.button(&frame, Button::Ten).is_none() {
            self.io.click(selector)?;
            if !self.io.capture()?.selector_open(selector) {
                return Err("未确认层数选单。".into());
            }
            let (x, y) = selector;
            self.io
                .swipe((x - 44, y), (x - 44, y + 410), 590, 0, false)?;
            self.io.wait(290)?;
            if self
                .assets
                .button(&self.park(false)?, Button::Ten)
                .is_none()
            {
                return Err("未确认切至 10 层。".into());
            }
        }
        self.io.log("正在拉远并调整俯视镜头。");
        self.io.zoom_out()?;
        for _ in 0..2 {
            self.io.swipe((640, 160), (640, 596), 550, 0, true)?;
        }
        if rows >= 13 {
            self.align_rows(shape, rows, area)?;
        }
        let base = self.park(true)?;
        self.assets.check_bar(&base)?;
        Ok(Board {
            bench: self,
            side,
            area,
            base,
            occupied: None,
        })
    }
}

impl Board<'_> {
    pub fn check_camera(&self, current: &Screen) -> Result<()> {
        if grid::moved(&self.base, current) {
            return Err("检测到镜头移动，原格位已失效。请重新定位。".into());
        }
        Ok(())
    }

    fn held_frame(&self, cursor: Point) -> Result<(Screen, Point)> {
        let frame = self.bench.io.capture()?;
        let pointer = self.bench.io.cursor()?;
        if !close(pointer, cursor, 5.) {
            return Err("鼠标偏离预览格，请保持游戏在前台。".into());
        }
        if self.bench.assets.flowers_open(&frame) {
            return Err("拖动预览已中断。".into());
        }
        self.check_camera(&frame)?;
        Ok((frame, pointer))
    }

    fn locate(&self) -> Result<Grid> {
        for p in [CENTER, MAP, (662, 278), (586, 308)] {
            self.bench.io.move_to(p, 300)?;
            let (frame, _) = self.held_frame(p)?;
            if let Some(grid) = grid::near(&frame, p) {
                return Ok(grid);
            }
        }
        Err("拖花时未识别到俯视粗网格。".into())
    }

    fn confirm_cancel(&self) -> Result<()> {
        let bench = self.bench;
        bench.io.wait(550)?;
        if bench.assets.flowers_open(&bench.io.capture()?) {
            return Ok(());
        }
        bench.io.move_to(self.occupied.unwrap_or(CENTER), 200)?;
        for _ in 0..2 {
            if bench.assets.flowers_open(&bench.io.capture()?) {
                return Ok(());
            }
            bench.io.key(b'R', 160)?;
            bench.io.wait(600)?;
        }
        if bench.assets.flowers_open(&bench.io.capture()?) {
            return Ok(());
        }
        Err("未确认预览已取消，花株可能已落位，请核对地图和库存。".into())
    }

    pub fn check_recall(&self, source: Card) -> Result<Card> {
        let frame = self.bench.settled(self.bench.park(true)?)?;
        self.check_camera(&frame)?;
        self.bench
            .assets
            .cards(&frame)
            .into_iter()
            .find(|card| card.icon == source.icon && card.count == source.count)
            .ok_or_else(|| "未确认花卉已收回，请核对仓库和地图。".into())
    }

    pub fn drag<T>(
        &mut self,
        source: Card,
        inspect: impl FnOnce(&mut Self) -> Result<DropDecision<T>>,
    ) -> Result<T> {
        let io = self.bench.io;
        let [press, lift, hold] =
            petit_hud::pickup(source.center, source.size, self.side, self.area.bottom)?;
        let held = io.hold(press)?;
        let decision = io
            .move_to(lift, 60)
            .and_then(|_| io.move_to(hold, 300))
            .and_then(|_| inspect(self));
        if !matches!(decision, Ok(DropDecision::Release(_))) {
            held.recall()?;
            self.confirm_cancel()?;
        }
        held.release()?;
        io.wait(550)?;
        match decision? {
            DropDecision::Recall(value) | DropDecision::Release(value) => Ok(value),
        }
    }

    pub fn preview(&mut self, point: Point, grid: Grid, retry: u8) -> Result<Preview> {
        if !self.area.can_preview(point, grid) {
            return Ok(Preview::Unreadable);
        }
        let cursor = self.area.cursor(point);
        self.bench.io.move_to(cursor, 200)?;
        for attempt in 0..2 + u8::from(point.1 >= petit_hud::BOTTOM_SHADE_Y) + retry {
            if attempt > 0 {
                self.bench.io.wait(150)?;
            }
            let (frame, pointer) = self.held_frame(cursor)?;
            let local = (attempt > 0).then(|| grid::near(&frame, point)).flatten();
            let basis = local.unwrap_or(grid);
            let recheck = local.is_some()
                && basis.center != point
                && (basis.pitch() - grid.pitch()).abs() <= 0.1 * grid.pitch()
                && grid.same_tile(basis.center, point);
            for blocked in [true, false] {
                let detect = |p| {
                    petit_flower::preview_center(
                        &frame,
                        p,
                        basis,
                        blocked,
                        petit_hud::occlusion(p, basis.center),
                    )
                };
                let mut center = detect(point);
                if center.is_none() && recheck {
                    center = detect(basis.center)
                        .filter(|&p| close(p, basis.center, 2.) && grid.same_tile(p, point));
                }
                if let Some(center) = center.filter(|&p| can_reach_tile(p, pointer, grid)) {
                    if blocked {
                        self.occupied = Some(cursor);
                        return Ok(Preview::Blocked(center));
                    }
                    if !close(self.bench.io.cursor()?, cursor, 5.) {
                        return Err("鼠标偏离预览格。".into());
                    }
                    return Ok(Preview::Green(center));
                }
            }
        }
        Ok(Preview::Unreadable)
    }

    // A covered corner can calibrate the map without a colored outline.
    // It never grants permission to release a card.
    fn measure_corner(&self, point: Point, grid: Grid) -> Result<Point> {
        let mut first = None;
        let error = "未能确认角格位置，尚未摆放。";
        for _ in 0..2 {
            self.bench.io.wait(100)?;
            let (frame, pointer) = self.held_frame(self.area.cursor(point))?;
            let local = grid::near(&frame, point).ok_or(error)?;
            if (local.pitch() - grid.pitch()).abs() > 0.1 * grid.pitch()
                || !grid.same_tile(local.center, point)
                || !can_reach_tile(local.center, pointer, grid)
                || first.is_some_and(|p| !close(p, local.center, 2.))
            {
                return Err(error.into());
            }
            first = Some(local.center);
        }
        first.ok_or_else(|| error.into())
    }

    pub fn calibrate(
        &mut self,
        shape: Shape,
        targets: &[Target],
        obstacles: &[bool],
    ) -> Result<(Grid, Vec<Option<Point>>)> {
        let source = self
            .bench
            .assets
            .cards(&self.base)
            .into_iter()
            .filter(|c| c.count.is_some())
            .min_by_key(|c| {
                (
                    !targets.iter().any(|t| t.name == c.name(self.bench.assets)),
                    c.center.0.abs_diff(640),
                )
            })
            .ok_or("未找到可用于校准的花卡。")?;
        self.bench.io.log("正在检查四角，预览结束后将收回花株。");
        let result = self.drag(source, |board| {
            let grid = board.locate()?;
            let mut points = board.area.fit(grid, shape);
            if points.is_empty() {
                return Err("安全区域放不下当前阵型，请调整视角或缩小阵型。".into());
            }
            let mut measured = HashMap::new();
            let mut blocked = HashSet::new();
            for i in shape.corners() {
                if obstacles.get(i) == Some(&true) {
                    continue;
                }
                let center = match board.preview(points[i], grid, 0)? {
                    Preview::Blocked(p) => {
                        blocked.insert(i);
                        p
                    }
                    Preview::Green(p) => p,
                    Preview::Unreadable => board.measure_corner(points[i], grid)?,
                };
                measured.insert(i, center);
            }
            shape.align(&mut points, &measured)?;
            let sites = points
                .into_iter()
                .enumerate()
                .map(|(i, p)| (!blocked.contains(&i)).then_some(p))
                .collect();
            Ok(DropDecision::Recall((grid, sites)))
        })?;
        self.check_recall(source)?;
        Ok(result)
    }
}

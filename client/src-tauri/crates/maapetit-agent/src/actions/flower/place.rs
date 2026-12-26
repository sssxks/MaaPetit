//! The shared placement machine drives every retry. A released card must
//! be accounted for by fresh visual evidence before any other input.
use super::{
    board::{Board, DropDecision, Preview},
    inventory::Card,
    progress::{Params, Progress},
    Result, Workbench,
};
use petit_flower::{
    Action, Drag, Event, Grid, Observation, Outcome, Placement, Point, Shape, Target, Tile,
};
use std::{num::NonZeroU32, path::Path};

impl Board<'_> {
    fn observe(&self, card: Card, center: Point, grid: Grid, attempt: u8) -> Result<Observation> {
        let frame = if attempt == 0 {
            self.bench.assets.check_bar(&self.bench.io.capture()?)?;
            self.bench.park(true)?
        } else {
            self.bench.io.wait(300)?;
            self.bench.io.capture()?
        };
        let after = self.bench.settled(frame)?;
        self.check_camera(&after)?;
        let stack = self.bench.assets.remaining(&after, card);
        let tile = if !petit_hud::clear_of_controls(center, grid.pitch()) {
            Tile::Covered
        } else if petit_flower::drop_visible(&self.base, &after, center) {
            Tile::Changed
        } else {
            Tile::Unchanged
        };
        Ok(Observation { stack, tile })
    }

    fn place_one(
        &mut self,
        grid: Grid,
        index: usize,
        point: Point,
        mut card: Card,
        progress: &mut Progress<'_>,
    ) -> Result<bool> {
        let before = card
            .count
            .and_then(NonZeroU32::new)
            .ok_or("花卡库存数量未读清。")?;
        let mut machine = Placement::new(before);
        let mut released = None;
        loop {
            let event = match machine.action() {
                Action::Drag { retry } => {
                    if retry != 0 {
                        self.bench.io.log(&format!(
                            "没有确认预览，已收回花株，正在原格重试（{retry}/{}）。",
                            petit_flower::PREVIEW_RETRIES
                        ));
                    }
                    progress.save(Some(index))?;
                    let preview = self.drag(card, |board| {
                        let preview = board.preview(point, grid, retry)?;
                        Ok(match preview {
                            Preview::Green(_) => DropDecision::Release(preview),
                            _ => DropDecision::Recall(preview),
                        })
                    })?;
                    Event::Dragged(match preview {
                        Preview::Green(p) => {
                            released = Some(p);
                            Drag::Released
                        }
                        Preview::Blocked(_) => Drag::Blocked,
                        Preview::Unreadable => Drag::Unreadable,
                    })
                }
                Action::CheckRecall => {
                    card = self.check_recall(card)?;
                    progress.save(None)?;
                    Event::Recalled
                }
                Action::Observe { attempt } => Event::Observed(self.observe(
                    card,
                    released.ok_or("无法确认落位格。")?,
                    grid,
                    attempt,
                )?),
                Action::Done(outcome) => {
                    return match outcome {
                        Outcome::Placed => {
                            self.occupied = released.map(|p| self.area.cursor(p));
                            progress.confirmed.push(index);
                            progress.save(None)?;
                            Ok(true)
                        }
                        Outcome::Skipped => Ok(false),
                        Outcome::Cancelled => Err("拖放已取消。".into()),
                        Outcome::NoPreview => Err("未识别到红框或绿框，已收回花株。".into()),
                        Outcome::Unconfirmed { .. } => {
                            Err("落位结果未知，请核对地图与仓库，防止重复摆放。".into())
                        }
                    }
                }
            };
            machine.advance(event)?;
        }
    }
}

impl Workbench<'_> {
    pub fn place(&self, dir: &Path, params: &Params) -> Result<()> {
        let (mut progress, plan) = Progress::prepare(dir, params, &self.assets.names)?;
        let layout = &params.layout;
        let shape = Shape::new(layout.rows, layout.cols)?;
        if !progress.confirmed.is_empty() {
            self.io.log(&format!(
                "继续摆放，已确认 {} 株，正在核对剩余库存。",
                progress.confirmed.len()
            ));
        }
        let frame = self.open(true)?;
        self.io.log(&format!(
            "正在核对整阵所需的 {} 种花色，共 {} 株。",
            plan.required.len(),
            plan.targets.len()
        ));
        self.inventory(frame, Some(&plan.required))?;
        let mut board = self.prepare_camera(shape, layout.rows)?;
        let (grid, sites) = board.calibrate(
            shape,
            &plan.targets,
            layout.obstacles.as_deref().unwrap_or_default(),
        )?;
        let mut pending = Vec::with_capacity(plan.targets.len());
        let mut skipped = 0;
        let mut placed = 0;
        let skip = |target: &Target| {
            self.io.log(&format!(
                "{}有障碍物，跳过{}。",
                target.label(),
                target.name
            ))
        };
        for target in plan.targets {
            match sites[target.index(layout.cols)?] {
                Some(point) if board.area.can_preview(point, grid) => pending.push((target, point)),
                Some(_) => return Err(format!("{}校准后无法安全拖入。尚未摆放。", target.label())),
                None => {
                    skip(&target);
                    skipped += 1;
                }
            }
        }
        self.io
            .log("定位完成，正在优先摆放当前页的花，请保持镜头不动。");
        while !pending.is_empty() {
            let frame = self.park(true)?;
            board.check_camera(&frame)?;
            let card = self.find_card(frame, &pending)?;
            let base = self.settled(self.park(true)?)?;
            board.check_camera(&base)?;
            // Reacquire the source after pagination or a hover transition.
            // A stale pointer must never pick up a neighbor.
            let source = self
                .assets
                .cards(&base)
                .into_iter()
                .find(|c| c.icon == card.icon && c.count == card.count)
                .ok_or("花卡位置或库存发生变化，请检查花卉栏。")?;
            board.base = base;
            let index = pending
                .iter()
                .position(|(target, _)| target.name == source.name(self.assets))
                .ok_or("花卡与待摆花色不符。")?;
            let (target, point) = pending.remove(index);
            let result = board
                .place_one(
                    grid,
                    target.index(layout.cols)?,
                    point,
                    source,
                    &mut progress,
                )
                .map_err(|e| {
                    format!(
                        "{}{}：{e} 已摆放 {placed} 株，跳过 {skipped} 格。",
                        target.label(),
                        target.name
                    )
                })?;
            if result {
                placed += 1;
                self.io.log(&format!(
                    "已摆放 {placed} 株，{}放入{}。",
                    target.label(),
                    target.name
                ));
            } else {
                skip(&target);
                skipped += 1;
            }
        }
        if skipped == 0 {
            progress.confirmed.clear();
            progress.save(None)?;
        }
        self.io.log(&format!(
            "完成，已摆放 {placed} 株，跳过 {skipped} 个障碍格。"
        ));
        Ok(())
    }
}

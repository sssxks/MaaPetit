use super::{Assets, Result, Screen, Workbench};
use petit_flower::{Bounds, Inventory, Point, Target};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Card {
    pub icon: usize,
    pub count: Option<u32>,
    pub center: Point,
    pub size: Point,
}

impl Card {
    pub fn name(self, assets: &Assets) -> &str {
        &assets.names[self.icon / 2]
    }
}

struct Page {
    cards: Vec<Card>,
    unreadable: usize,
    thumb: Option<(i32, i32)>,
}

fn center(b: Bounds) -> Point {
    ((b.x + b.width / 2) as i32, (b.y + b.height / 2) as i32)
}

impl Assets {
    fn page(&self, frame: &Screen) -> Page {
        let mut unreadable = 0;
        let mut cards = Vec::new();
        for b in petit_hud::inventory_boxes(frame, 1., 1., false) {
            if let Some(tile) = petit_hud::card(frame, b) {
                if let Some(icon) = self.atlas.identify(&tile) {
                    let count = self.digits.count(&tile).filter(|&v| v > 0);
                    cards.push(Card {
                        icon,
                        count,
                        center: center(b),
                        size: (b.width as i32, b.height as i32),
                    });
                    if count.is_some() {
                        continue;
                    }
                }
            }
            unreadable += 1;
        }
        Page {
            cards,
            unreadable,
            thumb: frame.progress(),
        }
    }

    pub fn cards(&self, frame: &Screen) -> Vec<Card> {
        self.page(frame).cards
    }
}

fn at_end((left, right): (i32, i32), dir: i32) -> bool {
    if dir < 0 {
        left <= 39
    } else {
        right >= 1240
    }
}

impl Page {
    // A scrollbar alone cannot tell whether a fast fling skipped cards.
    // Require an overlapping color and growth stage near the predicted shift.
    fn displacement(&self, next: &Page, dir: i32) -> Option<(i32, i32)> {
        let (left, right) = self.thumb?;
        let advance = (next.thumb?.0 - left) * dir;
        let expected = advance as f64 * 1210. / f64::from(right - left);
        for i in 0..self.cards.len().min(3) {
            let a = self.cards[if dir > 0 { self.cards.len() - 1 - i } else { i }];
            for b in &next.cards {
                let shift = (a.center.0 - b.center.0) * dir;
                if a.icon == b.icon
                    && (f64::from(shift) - expected).abs() < f64::from(a.size.0) / 2.
                {
                    return Some((advance, shift));
                }
            }
        }
        None
    }
}

impl Workbench<'_> {
    pub fn settled(&self, mut frame: Screen) -> Result<Screen> {
        for attempt in 0..4 {
            if attempt > 0 {
                self.io.wait(150)?;
                frame = self.io.capture()?;
            }
            self.assets.check_bar(&frame)?;
            if petit_hud::inventory_boxes(&frame, 1., 1., true).is_empty() {
                return Ok(frame);
            }
        }
        Err("花卡仍在高亮，请将鼠标移出花卉栏后重试。".into())
    }

    fn page_after_drag(&self, page: &Page, dir: i32) -> Result<Option<Page>> {
        let mut previous: Option<(i32, i32)> = None;
        for attempt in 0..4 {
            let frame = if attempt == 0 {
                self.park(false)?
            } else {
                self.io.wait(150)?;
                self.io.capture()?
            };
            let frame = self.settled(frame)?;
            let next = self.assets.page(&frame);
            let now = page.displacement(&next, dir);
            if let (Some((a, s)), Some((advance, shift))) = (previous, now) {
                if advance.abs_diff(a) <= 1 && shift.abs_diff(s) <= 2 {
                    if advance > 0 && shift >= 4 {
                        return Ok(Some(next));
                    }
                    if attempt == 3 && advance == 0 && shift.abs() <= 1 {
                        return Ok(None);
                    }
                }
            }
            previous = now;
        }
        Err("翻页后无法确认进度条和重叠花卡的位置，已停止扫描。".into())
    }

    fn turn(&self, page: &Page, dir: i32) -> Result<Page> {
        let end = 640 - dir * 400;
        let mut candidates: Vec<_> = page
            .cards
            .iter()
            .map(|c| c.center)
            .filter(|p| (400..=900).contains(&((p.0 - end) * dir)))
            .collect();
        candidates.sort_by_key(|p| p.0.abs_diff(640 + dir * 400));
        for (i, p) in candidates.into_iter().take(3).enumerate() {
            let (x, y) = petit_hud::DragArea {
                top: petit_hud::DRAG_TOP,
                bottom: petit_hud::DRAG_BOTTOM,
            }
            .cursor(p);
            self.io
                .swipe((x, y), (end, y), 460 + 200 * i as u64, 240, false)?;
            if let Some(next) = self.page_after_drag(page, dir)? {
                return Ok(next);
            }
        }
        Err("无法确认花卉栏已翻页，请检查花卡和进度条。".into())
    }

    fn walk(
        &self,
        frame: Screen,
        mut visit: impl FnMut(&Page) -> Result<Option<Card>>,
    ) -> Result<Option<Card>> {
        let frame = self.settled(frame)?;
        let mut page = self.assets.page(&frame);
        if let Some(c) = visit(&page)? {
            return Ok(Some(c));
        }
        for dir in [-1, 1] {
            for _ in 0..22 {
                if page.thumb.is_none_or(|bar| at_end(bar, dir)) {
                    break;
                }
                page = self.turn(&page, dir)?;
                if let Some(c) = visit(&page)? {
                    return Ok(Some(c));
                }
            }
            if page.thumb.is_some_and(|bar| !at_end(bar, dir)) {
                return Err("未能确认花卉栏已翻到边界。".into());
            }
        }
        Ok(None)
    }

    pub fn inventory<'a>(
        &self,
        frame: Screen,
        required: Option<&'a [(String, u64)]>,
    ) -> Result<(Inventory<'a>, usize)> {
        let mut stock = Inventory::new(required);
        let mut found = false;
        let mut unreadable = 0;
        self.walk(frame, |page| {
            unreadable += page.unreadable;
            for &card in &page.cards {
                found = true;
                stock.observe(
                    card.name(self.assets).to_owned(),
                    card.icon % 2 == 0,
                    card.count,
                )?;
            }
            Ok(None)
        })?;
        if !found {
            return Err("未识别到花卡，无法确认库存。".into());
        }
        stock.totals()?;
        Ok((stock, unreadable))
    }

    pub fn find_card(&self, frame: Screen, pending: &[(Target, Point)]) -> Result<Card> {
        self.walk(frame, |page| {
            let candidates: Vec<_> = page
                .cards
                .iter()
                .map(|card| (card.name(self.assets).to_owned(), card.count))
                .collect();
            Ok(
                petit_flower::select(pending.iter().map(|v| v.0.name.as_str()), &candidates)
                    .map(|i| page.cards[i]),
            )
        })?
        .ok_or_else(|| "未找到剩余花色的可用花卡。".into())
    }
}

#[test]
fn the_same_icon_and_stage_must_support_scroll_distance() {
    let page = |icon, x, start| Page {
        cards: vec![Card {
            icon,
            count: Some(9),
            center: (x, 640),
            size: (80, 80),
        }],
        unreadable: 0,
        thumb: Some((start, start + 605)),
    };
    let a = page(1, 850, 35);
    assert_eq!(a.displacement(&page(1, 450, 235), 1), Some((200, 400)));
    assert_eq!(a.displacement(&page(0, 450, 235), 1), None);
    assert_eq!(a.displacement(&page(1, 550, 235), 1), None);
}

impl Assets {
    pub fn remaining(&self, frame: &Screen, source: Card) -> petit_flower::Stack {
        use petit_flower::Stack;
        let page = self.page(frame);
        match page.cards.iter().find(|card| card.icon == source.icon) {
            Some(card) => card.count.map_or(Stack::Unreadable, Stack::visible),
            None if page.unreadable > 0 => Stack::Unreadable,
            None => Stack::Missing,
        }
    }
}

use super::{FoodShop, Result, ShopScreen, Target, view};
use petit_hud::{LineReader, Serving, TextCrop};
use petit_task::{Paging, ServingPage, ServingPicker, scan_servings};
use std::{
    collections::BTreeSet,
    sync::mpsc::{Receiver, Sender, channel},
};

type Rows = Vec<Vec<Serving>>;

fn checkmarks(rows: &[Vec<Serving>]) -> Vec<bool> {
    rows.iter().flatten().map(|item| item.checked).collect()
}

fn aligned(a: &[Vec<Serving>], b: &[Vec<Serving>], drift: usize) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            x.len() == y.len()
                && x.iter()
                    .zip(y)
                    .all(|(p, q)| p.coin[1].abs_diff(q.coin[1]) <= drift)
        })
}

impl ShopScreen<'_> {
    fn wait_rows(&mut self, remaining: usize, first: bool) -> Result<Rows> {
        let mut last = vec![];
        let size = remaining.min(14);
        if !self.wait(850, |f| {
            if !f.picker() {
                last.clear();
                return false;
            }
            let rows = f.servings();
            let complete = rows.len() == size.div_ceil(7)
                && rows[0].len() == size.min(7)
                && rows.iter().map(Vec::len).sum::<usize>() == size;
            let ready = complete
                && (!first || rows[0][0].coin[1].abs_diff(227) <= 1)
                && aligned(&last, &rows, 1)
                && checkmarks(&last) == checkmarks(&rows);
            last = rows;
            ready
        })? {
            return Err(format!(
                "应显示 {size} 份，实际各行 {:?}",
                last.iter().map(Vec::len).collect::<Vec<_>>()
            ));
        }
        Ok(last)
    }

    fn adjust(&mut self, rows: &[Vec<Serving>], wanted: &[bool]) -> Result<()> {
        let mut expected = checkmarks(rows);
        for (i, (item, &check)) in rows.iter().flatten().zip(wanted).enumerate() {
            if item.checked == check {
                continue;
            }
            expected[i] = check;
            self.tap(item.center)?;
            if !self.wait(460, |f| {
                if !f.picker() {
                    return false;
                }
                let fresh = f.servings();
                aligned(rows, &fresh, 8) && checkmarks(&fresh) == expected
            })? {
                return Err("未能核对逐份勾选状态".into());
            }
        }
        Ok(())
    }

    fn close_picker(&mut self, apply: bool) -> Result<()> {
        if !view(&self.frame).picker() {
            return Err("逐份选择窗口已变化".into());
        }
        self.tap(if apply { [744, 456] } else { [538, 456] })?;
        // The grid is visible behind the closing surface before Unity
        // resumes hit testing. Do not send a speculative tap during fade-out.
        self.capture(243)?;
        let closed = |f: super::FoodView<'_>| f.shop() && f.details() && !f.picker();
        if !closed(view(&self.frame)) && !self.wait(780, closed)? {
            return Err("未能返回料理详情".into());
        }
        Ok(())
    }
}

struct Batch {
    crops: Vec<TextCrop>,
    reply: Sender<Result<Vec<u32>>>,
}

fn prices(reader: &mut dyn LineReader, crops: &[TextCrop]) -> Result<Vec<u32>> {
    crops
        .iter()
        .map(|line| petit_hud::unit_price(line.line(), reader).ok_or_else(|| "单价识别失败".into()))
        .collect()
}

struct TouchPicker<'s, 'd> {
    screen: &'s mut ShopScreen<'d>,
    rows: Rows,
    jobs: Sender<Batch>,
    closed: bool,
}

impl ServingPicker for TouchPicker<'_, '_> {
    type Reading = Receiver<Result<Vec<u32>>>;
    type Error = String;

    fn queue(&mut self, page: ServingPage) -> Result<Self::Reading> {
        self.rows = self.screen.wait_rows(page.remaining, page.offset == 0)?;
        let frame = view(&self.screen.frame);
        let crops = self
            .rows
            .iter()
            .flatten()
            .take(page.read)
            .map(|cell| cell.price(frame).map(|p| p.freeze()).ok_or("单价裁图失败"))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let (reply, result) = channel();
        self.jobs
            .send(Batch { crops, reply })
            .map_err(|_| "单价读取已中断")?;
        Ok(result)
    }

    fn marks(&mut self, expected: &[bool], wanted: &[bool]) -> Result<()> {
        if checkmarks(&self.rows) != expected {
            return Err("未能确认逐份列表的重叠行".into());
        }
        self.screen.adjust(&self.rows, wanted)
    }

    fn advance(&mut self, _: ServingPage) -> Result<()> {
        // Two rows are virtualized. Below y=228 the next row may be
        // completely missing. Target y=204 after ~12px of touch slop.
        let distance = self.rows[1][0].coin[1]
            .checked_sub(192)
            .filter(|d| (46..=148).contains(d))
            .ok_or("翻页距离异常")?;
        self.screen
            .send([627, 335], [627, 335 - distance], 161, 248)
    }

    fn dismiss(&mut self) -> Result<()> {
        self.closed = true;
        self.screen.close_picker(false)
    }

    fn collect(&mut self, reading: Self::Reading) -> Result<Vec<u32>> {
        reading.recv().map_err(|_| "单价读取已中断")?
    }

    fn invalid(reason: &'static str) -> String {
        reason.into()
    }
}

impl FoodShop<'_> {
    pub(super) fn picker(
        &mut self,
        count: usize,
        total: u64,
        target: Option<&Target>,
    ) -> Result<Vec<u32>> {
        self.screen.tap([867, 447])?;
        let keep_none = BTreeSet::new();
        let keep = target.map_or(&keep_none, |t| &t.keep);
        let expected = target.map(|t| t.dish.prices.as_slice());
        // The worker only sees immutable price crops. At most 99 crops
        // are queued across a picker and the scope drains on all exits.
        let reader = &mut *self.reader;
        std::thread::scope(|scope| {
            let (jobs, requests) = channel::<Batch>();
            scope.spawn(move || {
                for request in requests {
                    let result = prices(reader, &request.crops);
                    let _ = request.reply.send(result);
                }
            });
            let mut picker = TouchPicker {
                screen: &mut self.screen,
                jobs,
                rows: vec![],
                closed: false,
            };
            let result = scan_servings(&mut picker, Paging::Overlap, count, total, keep, expected);
            if !picker.closed {
                // A partial plan may confirm only after the ordered read
                // and total both match. Any error cancels the picker.
                picker.screen.capture(0)?;
                picker
                    .screen
                    .close_picker(result.is_ok() && !keep.is_empty())?;
            }
            result
        })
    }
}

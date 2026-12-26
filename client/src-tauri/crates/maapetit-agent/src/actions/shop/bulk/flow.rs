use super::{
    icons::Icons,
    network::Guard,
    pixels::{bounds, Dialog, Pixels},
    policy::{Order, FORBIDDEN},
    reward::Rewards,
    runtime::{Host, Result, Screen, Stop},
    viewport::Anchor,
    Card, Item, Modal, Point, ITEMS,
};
use std::time::Duration;

mod settlement;

const DISMISS: Point = (640, 675);
const TAB: [i32; 4] = [80, 0, 1120, 145];
const GROCERY: &[&str] = &["杂货小物", "groceries", "sundries", "general"];

fn nearby((x, y): Point, (u, v): Point) -> bool {
    (x - u).abs().max((y - v).abs()) <= 12
}
fn forbidden(frame: &impl Screen) -> Result<bool> {
    Ok(frame.find([180, 70, 920, 580], FORBIDDEN)?.is_some())
}

struct Hint {
    card: Card,
    patch: Vec<u8>,
    time: Duration,
}
impl Hint {
    fn crop(f: &Pixels, (x, y): Point) -> Vec<u8> {
        f.crop(bounds(x - 55, y - 50, x + 55, y + 74))
    }
    fn reuse(self, f: &Pixels, now: Duration) -> Option<Card> {
        if now - self.time > Duration::from_millis(350) {
            return None;
        }
        let patch = Self::crop(f, self.card.center);
        let diff: u32 = patch
            .iter()
            .zip(&self.patch)
            .map(|(a, b)| a.abs_diff(*b) as u32)
            .sum();
        (patch.len() == self.patch.len() && diff < 2 * patch.len() as u32).then_some(self.card)
    }
}

struct Verified {
    modal: Modal,
    before: Option<u32>,
}
// Consumed by submit. Neither settlement nor inspection receives a buy target.
struct Prepared {
    buy: Point,
    before: Option<u32>,
}

pub(super) struct Shop<'a, H> {
    pub host: &'a H,
    pub icons: Icons,
    pub rewards: Rewards,
    pub network: Guard,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Completion {
    Purchased,
    NoItemsSelected,
}
#[derive(Debug)]
pub(super) struct Outcome {
    pub counts: [u32; 3],
    pub result: Result<Completion>,
}

impl<H: Host> Shop<'_, H> {
    fn reward(&self, frame: &H::Frame) -> Result<bool> {
        Ok(self.rewards.visible(&self.icons.cv, &frame.pixels())
            || frame
                .find(
                    [260, 80, 760, 620],
                    &[
                        "获得物品",
                        "点击屏幕继续",
                        "点击继续",
                        "item obtained",
                        "items obtained",
                        "tap to continue",
                        "click to continue",
                    ],
                )?
                .is_some())
    }
    fn cancel(&self, f: &Pixels) -> Result<bool> {
        self.host.check()?;
        let point = if let Some(m) = f.modal() {
            m.cancel()
        } else if let Some(Dialog::Pair(p)) = f.unexpected() {
            p
        } else {
            return Ok(false);
        };
        self.host.click(point, 350)?;
        Ok(true)
    }
    fn active(&mut self, frame: &H::Frame) -> Result {
        if let Some(h) = frame.find(TAB, GROCERY)? {
            return frame
                .pixels()
                .underlined(h.rect)
                .then_some(())
                .ok_or(Stop::WrongTab);
        }
        self.unlabelled(frame)
    }
    fn unlabelled(&mut self, frame: &H::Frame) -> Result {
        if frame
            .find(
                TAB,
                &[
                    "备忘所需",
                    "缤纷园艺",
                    "星球建设",
                    "gardening",
                    "planet",
                    "memo",
                    "wishlist",
                ],
            )?
            .is_some()
        {
            return Err(Stop::WrongTab);
        }
        if ITEMS
            .into_iter()
            .any(|k| self.icons.card(&frame.pixels(), k).is_some())
        {
            Ok(())
        } else {
            Err(Stop::NoShop)
        }
    }
    fn switch(&mut self, frame: H::Frame) -> Result<H::Frame> {
        if let Some(hit) = frame.find(TAB, GROCERY)? {
            if frame.pixels().underlined(hit.rect) {
                return Ok(frame);
            }
            self.host.click(hit.center(), 550)?;
            let next = self.host.capture()?;
            if next
                .find(TAB, GROCERY)?
                .is_some_and(|h| next.pixels().underlined(h.rect))
            {
                return Ok(next);
            }
            return Err(Stop::WrongTab);
        }
        self.unlabelled(&frame)?;
        Ok(frame)
    }
    fn checked(&mut self, recover_to_shop: bool) -> Result<H::Frame> {
        let frame = self.host.capture()?;
        let recovered = self.network.recover(self.host, &frame)?;
        self.host.check()?;
        if !recovered {
            return Ok(frame);
        }
        let after = self.host.capture()?;
        if !recover_to_shop {
            return Err(Stop::Closed);
        }
        self.switch(after).map_err(|s| match s {
            Stop::WrongTab | Stop::NoShop => Stop::Closed,
            _ => s,
        })
    }
    fn start(&mut self) -> Result {
        let mut frame = self.checked(true)?;
        for _ in 0..3 {
            self.host.check()?;
            if self.reward(&frame)? {
                self.host
                    .log("检测到残留「获得物品」结算画面，先点击关闭。");
                self.host.click(DISMISS, 500)?;
            } else if self.cancel(&frame.pixels())? {
                self.host.log("检测到残留弹窗，已点击「取消」回到商店。");
            } else {
                break;
            }
            frame = self.host.capture()?;
        }
        self.switch(frame)?;
        Ok(())
    }
    fn locate(&mut self, k: Item, hint: Option<Hint>, offset: &mut i32) -> Result<Card> {
        let mut frame = self.checked(true)?;
        if let Some(card) = hint.and_then(|h| h.reuse(&frame.pixels(), self.host.now())) {
            return Ok(card);
        }
        for movement in [0, -1, (*offset + 1).max(2)] {
            self.host.check()?;
            if movement != 0 {
                self.host.scroll(movement)?;
                *offset = if movement < 0 { *offset + 1 } else { 0 };
                frame = self.host.capture()?;
            }
            for attempt in 0..=4 {
                if attempt > 0 {
                    self.host.sleep(220)?;
                    frame = self.host.capture()?
                }
                let card = self.icons.card(&frame.pixels(), k);
                self.host.check()?;
                if let Some(c) = card {
                    if !c.dim {
                        return Ok(c);
                    }
                    if attempt == 4 {
                        self.host
                            .log(&format!("「{}」复查后仍偏暗，不能据此确认售罄。", k.name()));
                        return Err(Stop::Dim);
                    }
                }
            }
        }
        self.host.log(&format!("未找到「{}」商品卡片。", k.name()));
        Err(Stop::Missing)
    }
    fn verify(
        &self,
        frame: &H::Frame,
        m: Modal,
        k: Item,
    ) -> Result<std::result::Result<Verified, &'static str>> {
        if !self.icons.preview(&frame.pixels(), m, k) {
            return Ok(Err("preview_mismatch"));
        }
        let hits = frame.read_at(Anchor::Auto, m.ocr_roi())?;
        self.host.check()?;
        Ok(m.validate(k, &hits)
            .map(|before| Verified { modal: m, before }))
    }
    fn open(&mut self, k: Item, card: Card, label: &str) -> Result<Verified> {
        self.host.click(card.center, 300)?;
        let start = self.host.now();
        let mut retried = false;
        while self.host.now() - start < Duration::from_millis(2800) {
            let frame = self.checked(false)?;
            let f = frame.pixels();
            if let Some(m) = f.modal() {
                let verified = self.verify(&frame, m, k)?;
                self.host.check()?;
                return match verified {
                    Ok(v) => Ok(v),
                    Err(reason) => {
                        self.host.click(m.cancel(), 400)?;
                        self.host.log(&format!("{label}商品校验失败（{reason}）。"));
                        Err(if reason == "forbidden_modal_keyword" {
                            Stop::Forbidden
                        } else {
                            Stop::Verify
                        })
                    }
                };
            }
            if f.unexpected().is_some() || forbidden(&frame)? {
                self.cancel(&f)?;
                return Err(Stop::Forbidden);
            }
            if !retried && self.host.now() - start >= Duration::from_millis(1200) {
                if let Some(c) = self
                    .icons
                    .card(&f, k)
                    .filter(|c| !c.dim && nearby(c.center, card.center))
                {
                    if !self.reward(&frame)? && self.in_shop(&frame)? {
                        retried = true;
                        self.host.click(c.center, 300)?;
                        continue;
                    }
                }
            }
            self.host.sleep(120)?;
        }
        Err(Stop::OpenTimeout)
    }
    fn in_shop(&mut self, frame: &H::Frame) -> Result<bool> {
        match self.active(frame) {
            Ok(()) => Ok(true),
            Err(Stop::WrongTab | Stop::NoShop) => Ok(false),
            Err(e) => Err(e),
        }
    }
    fn quantity(&self, k: Item, verified: Verified) -> Result<Prepared> {
        let m = verified.modal;
        self.host.drag(m.at(0.558, 0.552), m.at(0.832, 0.552))?;
        for attempt in 0..3 {
            for poll in 0..4 {
                if poll > 0 {
                    self.host.sleep(100)?
                }
                let frame = self.host.capture()?;
                let f = frame.pixels();
                let modal = f.modal();
                if let Some(m) = modal.filter(|&m| f.full(m)) {
                    self.host.check()?;
                    if !self.icons.preview(&f, m, k) {
                        self.host.click(m.cancel(), 400)?;
                        return Err(Stop::Verify);
                    }
                    let before = match verified.before {
                        Some(n) => Some(n),
                        None => m.stock(&frame.read_at(Anchor::Auto, m.bag())?),
                    };
                    return Ok(Prepared {
                        buy: m.buy(),
                        before,
                    });
                }
                if poll == 3 {
                    if let Some(m) = modal.filter(|&m| attempt < 2 && self.icons.preview(&f, m, k))
                    {
                        let target = if attempt == 0 { 0.832 } else { 0.880 };
                        self.host.click(m.at(target, 0.552), 150)?;
                    } else {
                        self.cancel(&f)?;
                        return Err(Stop::Slider);
                    }
                }
            }
        }
        Err(Stop::Slider)
    }

    fn purchase(&mut self, k: Item, loops: u32, count: &mut u32, offset: &mut i32) -> Result {
        let mut hint = None;
        for i in 1..=loops {
            self.host.check()?;
            let label = format!("「{}」第 {i}/{loops} 轮", k.name());
            let card = self.locate(k, hint, offset)?;
            let verified = self.open(k, card, &label)?;
            let prepared = self.quantity(k, verified)?;
            self.submit(k, prepared, &label)?;
            *count += 1;
            hint = self.wait_return(k, i == loops)?;
            if i % 5 == 0 || i == loops {
                self.host
                    .log(&format!("【{}】已购买 {i}/{loops} 次。", k.name()))
            }
        }
        Ok(())
    }
    fn execute(&mut self, order: &Order, counts: &mut [u32; 3]) -> Result {
        self.start()?;
        let mut offset = 0;
        let mut skipped = None;
        for &k in &order.items {
            self.host.check()?;
            if offset != 0 {
                self.host.scroll(offset)?;
                offset = 0
            }
            let count = &mut counts[k as usize];
            match self.purchase(k, order.loops, count, &mut offset) {
                Err(reason @ (Stop::Missing | Stop::Dim)) => {
                    skipped.get_or_insert(reason);
                    self.host.log(&format!(
                        "跳过「{}」剩余轮次，已成交 {count}/{} 次。",
                        k.name(),
                        order.loops
                    ));
                    if order.items.last() != Some(&k) {
                        let frame = self.host.capture()?;
                        let f = frame.pixels();
                        if self.reward(&frame)?
                            || f.modal().is_some()
                            || f.unexpected().is_some()
                            || !self.in_shop(&frame)?
                        {
                            return Err(Stop::Return);
                        }
                    }
                }
                result => result?,
            }
        }
        skipped.map_or(Ok(()), Err)
    }
    pub fn run(&mut self, order: &Order) -> Outcome {
        let mut counts = [0; 3];
        if order.items.is_empty() {
            self.host
                .log("未勾选任何要购买的食材（肉 / 蛋 / 奶），商店批量购买安全结束。");
            return Outcome {
                counts,
                result: Ok(Completion::NoItemsSelected),
            };
        }
        let items = order
            .items
            .iter()
            .map(|k| k.name())
            .collect::<Vec<_>>()
            .join("、");
        self.host.log(&format!(
            "商店批量购买食材已启动：将依次购买【{items}】，每种循环 {} 次（单次拉满 10 份）。",
            order.loops
        ));
        let result = self.execute(order, &mut counts);
        let result = self.host.check().and(result);
        let summary = order
            .items
            .iter()
            .map(|&k| format!("{} ×{} 次", k.name(), counts[k as usize]))
            .collect::<Vec<_>>()
            .join("、");
        let total = counts.iter().sum::<u32>();
        let status = match result {
            Ok(()) => "完成：".to_owned(),
            Err(Stop::Manual) => "已手动停止：".to_owned(),
            Err(e) => format!("未全部完成：{}（{}），", e.description(), e.code()),
        };
        self.host.log(&format!(
            "商店批量购买{status}{summary}（共成交 {total} 次）。"
        ));
        Outcome {
            counts,
            result: result.map(|()| Completion::Purchased),
        }
    }
}

#[cfg(test)]
#[test]
fn only_a_fresh_unchanged_card_can_be_reused() {
    let card = Card {
        center: (627, 218),
        score: 0.99,
        dim: false,
    };
    let data = vec![123; 1280 * 720 * 3];
    let f = Pixels::new(&data);
    let hint = || Hint {
        card,
        patch: Hint::crop(&f, card.center),
        time: Duration::ZERO,
    };
    assert!(hint().reuse(&f, Duration::from_millis(350)).is_some());
    assert!(hint().reuse(&f, Duration::from_millis(351)).is_none());
    let changed = vec![121; 1280 * 720 * 3];
    assert!(hint()
        .reuse(&Pixels::new(&changed), Duration::ZERO)
        .is_none());
}

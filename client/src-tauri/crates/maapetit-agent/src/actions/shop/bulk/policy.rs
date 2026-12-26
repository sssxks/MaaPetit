use super::{round, Item, Modal, Point, Roi, ITEMS};
use crate::actions::zh;
use serde_json::Value;

pub(super) struct Order {
    pub items: Vec<Item>,
    pub loops: u32,
}
fn truth(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
        Value::Null => false,
    }
}
// Parse the complete decimal string before clamping. An overflowing prefix
// followed by junk must take the invalid-input default, never 999 purchases.
fn decimal(c: char) -> Option<u32> {
    if c.is_ascii() {
        return c.to_digit(10);
    }
    static DIGIT: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^\d$").unwrap());
    let is_digit = |c: char| DIGIT.is_match(c.encode_utf8(&mut [0; 4]));
    if !is_digit(c) {
        return None;
    }
    // Unicode decimal digits occur in consecutive blocks of ten.
    let mut first = c as u32;
    while char::from_u32(first - 1).is_some_and(is_digit) {
        first -= 1
    }
    Some((c as u32 - first) % 10)
}

fn loop_count(text: &str) -> Option<u32> {
    let text = text.trim();
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    let mut n = 0;
    let mut last_digit = false;
    for c in digits.chars() {
        if c == '_' && last_digit {
            last_digit = false;
            continue;
        }
        n = (10 * n + decimal(c)?).min(999);
        last_digit = true;
    }
    last_digit.then_some(if text.starts_with('-') { 1 } else { n.max(1) })
}
impl Order {
    pub fn parse(p: &Value) -> Self {
        let items = ITEMS
            .into_iter()
            .filter(|k| match &p["items"] {
                Value::Object(o) => o.get(k.key()).is_some_and(truth),
                Value::Array(a) => a.iter().any(|s| s == k.key()),
                _ => !truth(&p["from_ui"]),
            })
            .collect();
        let raw = &p[if truth(&p["use_custom_loops"]) {
            "custom_loops"
        } else {
            "loops"
        }];
        let loops = if let Some(n) = raw.as_u64() {
            n.clamp(1, 999) as u32
        } else if let Some(s) = raw.as_str() {
            loop_count(s).unwrap_or(10)
        } else if raw.is_i64() {
            1
        } else {
            10
        };
        Self { items, loops }
    }
}

pub(super) const FORBIDDEN: &[&str] = &[
    "充值",
    "兑换",
    "不足",
    "前往",
    "支付",
    "续费",
    "付款",
    "星钻",
    "星石",
    "点券",
    "结晶",
    "祈愿",
    "抽取",
    "解锁",
    "补足",
    "限购",
    "¥",
    "￥",
    "top up",
    "top-up",
    "recharge",
    "exchange",
    "convert",
    "insufficient",
    "not enough",
    "payment",
];
pub(super) fn contains(s: &str, patterns: &[&str]) -> bool {
    patterns.iter().any(|p| s.contains(p))
}
#[derive(Debug)]
#[cfg_attr(test, derive(serde::Deserialize))]
pub(super) struct Hit {
    pub text: String,
    pub rect: Roi,
    pub score: f64,
}
impl Hit {
    pub fn new(text: &str, rect: Roi, score: f64) -> Self {
        Self {
            text: zh::normalize(text.trim()).to_lowercase(),
            rect,
            score,
        }
    }
    pub fn center(&self) -> Point {
        let [x, y, w, h] = self.rect;
        (x + w / 2, y + h / 2)
    }
    fn label(&self) -> String {
        self.text
            .chars()
            .filter(|c| !c.is_whitespace() && !":：·•【】[]()（）".contains(*c))
            .collect()
    }
}
fn number(label: &str) -> bool {
    static NUMBER: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^[x×*]?\d+$").unwrap());
    NUMBER.is_match(label)
}

impl Modal {
    pub fn ocr_roi(self) -> Roi {
        let [x, y, w, h] = self.0;
        let top = (y - round(0.12 * h as f64)).max(0);
        [x, top, w, y + h - top]
    }
    pub fn bag(self) -> Roi {
        let [x, y, w, h] = self.0;
        let (w, h) = (w as f64, h as f64);
        [
            x + round(0.432 * w),
            y + round(0.145 * h),
            round(0.202 * w),
            round(0.091 * h),
        ]
    }
    pub fn stock(self, hits: &[Hit]) -> Option<u32> {
        let [x, y, w, h] = self.0;
        let mut values = hits.iter().filter_map(|hit| {
            let (cx, cy) = hit.center();
            let text = hit.text.trim();
            if (0.43..=0.61).contains(&((cx - x) as f64 / w as f64))
                && (0.145..=0.228).contains(&((cy - y) as f64 / h as f64))
                && hit.score >= 0.90
                && (1..=7).contains(&text.len())
                && text.bytes().all(|b| b.is_ascii_digit())
            {
                text.parse().ok()
            } else {
                None
            }
        });
        let first = values.next()?;
        values.next().is_none().then_some(first)
    }
    pub fn validate(self, k: Item, hits: &[Hit]) -> Result<Option<u32>, &'static str> {
        if hits.is_empty() {
            return Err("modal_ocr_empty");
        }
        if hits.iter().any(|h| contains(&h.text, FORBIDDEN)) {
            return Err("forbidden_modal_keyword");
        }
        let [x, y, w, h] = self.0.map(f64::from);
        if !hits.iter().any(|hit| {
            hit.center().1 as f64 <= y + 0.06 * h
                && contains(&hit.text, &["购买物品", "purchase item", "purchase"])
        }) {
            return Err("modal_header_mismatch");
        }
        let mut name = false;
        for hit in hits {
            let (cx, cy) = hit.center();
            if (y..=y + 0.16 * h).contains(&(cy as f64))
                && (x + 0.30 * w..=x + 0.85 * w).contains(&(cx as f64))
            {
                let label = hit.label();
                if label.is_empty() || number(&label) {
                    continue;
                }
                if label != k.key() && label != k.name() {
                    return Err("item_name_mismatch");
                }
                name = true;
            }
        }
        if !name {
            return Err("item_name_mismatch");
        }
        let mut buy = false;
        for hit in hits {
            let (cx, cy) = hit.center();
            if (cx - self.buy().0).abs() as f64 <= 0.16 * w
                && (cy - self.buy().1).abs() as f64 <= 0.08 * h
            {
                if !matches!(hit.label().as_str(), "购买" | "buy") {
                    return Err("buy_button_mismatch");
                }
                buy = true;
            }
        }
        if !buy {
            return Err("buy_button_mismatch");
        }
        Ok(self.stock(hits))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn ui_and_explicit_selections_are_ordered() {
        let p = Order::parse(&json!({"from_ui":true,"loops":0}));
        assert!(p.items.is_empty());
        assert_eq!(p.loops, 1);
        let p = Order::parse(
            &json!({"items":["milk","meat","milk"],"use_custom_loops":true,"custom_loops":" 1000 "}),
        );
        assert_eq!(p.items, [Item::Meat, Item::Milk]);
        assert_eq!(p.loops, 999);
        assert_eq!(Order::parse(&json!({})).items, ITEMS);
        for (raw, expected) in [
            (" +１２ ", 12),
            ("٢_٣", 23),
            ("3__5", 10),
            ("-456", 1),
            ("999999999999999999999999oops", 10),
        ] {
            assert_eq!(Order::parse(&json!({"loops":raw})).loops, expected)
        }
    }
    #[test]
    fn reject_mixed_names_and_payment_hits_even_with_correct_button() {
        let m = Modal([290, 160, 701, 405]);
        let mut hits = vec![
            Hit::new("購買物品", [590, 120, 100, 26], 1.),
            Hit::new("【Meat】", [558, 175, 90, 28], 1.),
            Hit::new("BUY", [742, 510, 70, 26], 1.),
        ];
        assert_eq!(m.validate(Item::Meat, &hits), Ok(None));
        for (s, r) in [
            ("多肉", hits[1].rect),
            ("继续", hits[2].rect),
            ("前往兌換", m.bag()),
            ("￥", m.bag()),
            ("Top-Up", m.bag()),
        ] {
            hits.push(Hit::new(s, r, 1.));
            assert!(m.validate(Item::Meat, &hits).is_err());
            hits.pop();
        }
    }
    #[test]
    fn stock_must_be_unique_confident_ascii_and_in_the_bag() {
        let m = Modal([290, 160, 701, 405]);
        let mut hits = vec![
            Hit::new("149", [810, 440, 20, 20], 1.),
            Hit::new("10", m.bag(), 0.89),
            Hit::new("３", m.bag(), 1.),
        ];
        assert_eq!(m.stock(&hits), None);
        hits.push(Hit::new("000003", m.bag(), 0.90));
        assert_eq!(m.stock(&hits), Some(3));
        hits.push(Hit::new("3", m.bag(), 1.));
        assert_eq!(m.stock(&hits), None);
    }
}

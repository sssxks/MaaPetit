use super::super::vision::TextHit;
use maapetit_account::{Catch, Rarity};
use petit_task::{CreatureCatalog, CreatureKind, FishRarity};
use regex::Regex;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::LazyLock,
};

fn token(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_lowercase() || ('一'..='鿿').contains(c))
        .collect()
}
static ALIASES: LazyLock<Vec<(String, &'static str)>> = LazyLock::new(|| {
    let mut names = Vec::new();
    for row in petit_task::handbook()
        .iter()
        .filter(|r| r.kind == CreatureKind::Shore)
    {
        let canonical = row.names["zh-CN"].as_str();
        for lang in ["zh-CN", "en", "zh-TW"] {
            names.push((token(&row.names[lang]), canonical));
        }
    }
    names.push(("clawedlobster".into(), "螯龙虾"));
    names.sort_by_key(|(k, _)| std::cmp::Reverse(k.chars().count()));
    names
});
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Reward {
    pub name: &'static str,
    pub radiant: bool,
    pub new: bool,
}
impl Reward {
    pub fn catch(self) -> Catch {
        static BOOK: LazyLock<CreatureCatalog> = LazyLock::new(CreatureCatalog::desktop);
        Catch {
            name: Some(self.name.into()),
            rarity: match BOOK.lookup(self.name).map(|e| e.rarity) {
                Some(FishRarity::Gold) => Rarity::Gold,
                Some(FishRarity::Purple) => Rarity::Purple,
                _ => Rarity::Normal,
            },
            radiant: self.radiant,
            is_new: self.new,
            is_gold: false,
        }
    }
    fn matches(self, id: u8) -> bool {
        let n = self.name;
        if n.ends_with(['贝', '蛤', '螺', '鲍', '蛏']) {
            id == 4
        } else if n.contains("海胆") {
            id == 3
        } else if n.contains("寄居蟹") {
            id == 2
        } else if n.contains('蟹') {
            id == 1
        } else if n.contains("龙虾") || n.contains("螯虾") {
            (5..=10).contains(&id)
        } else {
            n.contains('虾') && id == 0
        }
    }
}
fn radiant(key: &str) -> bool {
    key.contains("焕彩") || key.contains("煥彩") || key.contains("radiant")
}
fn toast(text: &str) -> Option<Reward> {
    static PREFIX: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^(?:获得了?|獲得了?|obtained|received)\s*[:：]?").unwrap()
    });
    static SUFFIX: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?:的?[焕煥]彩(?:[个個][体體])?|radiant)?x?$").unwrap());
    let text = token(&PREFIX.replace(text.trim(), ""));
    let key = SUFFIX.replace(&text, "");
    let name = ALIASES.iter().find(|(k, _)| k == &key)?.1;
    Some(Reward {
        name,
        radiant: radiant(&text),
        new: false,
    })
}
fn dialogue(text: &str) -> Option<Reward> {
    static CUE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"捕[获獲]了|捕捉到|[捉抓夹夾]到|第一次[捕捉抓夹夾]|[焕煥]彩[个個][体體]|^(?:caught|gotyou)|i(?:ve)?(?:just)?caught|myfirst|whatacatch|radiantvariant|caughttoday").unwrap()
    });
    static NEW: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("第一次[捕捉抓夹夾]|myfirst|newentry").unwrap());
    let key = token(text);
    if !CUE.is_match(&key) {
        return None;
    }
    let name = ALIASES.iter().find(|(k, _)| key.contains(k))?.1;
    Some(Reward {
        name,
        radiant: radiant(&key),
        new: NEW.is_match(&key),
    })
}
pub(super) type Toasts = BTreeMap<&'static str, bool>;
pub(super) fn stack(hits: &[TextHit]) -> Toasts {
    let mut names = Toasts::new();
    for h in hits {
        let r = &h.rect;
        if h.score >= 0.72 && (10..=46).contains(&r.height) && r.x <= 108 {
            if let Some(t) = toast(&h.text) {
                *names.entry(t.name).or_default() |= t.radiant;
            }
        }
    }
    names
}
pub(super) fn showcase(hits: &[TextHit], roi: [i32; 4]) -> Option<Reward> {
    let mut parts = Vec::new();
    for h in hits {
        let r = &h.rect;
        if h.score < 0.65
            || h.text.trim().is_empty()
            || ((r.width - roi[2]).abs() <= 4 && (r.height - roi[3]).abs() <= 4 && r.height >= 44)
        {
            continue;
        }
        parts.push((r.y * 2 + r.height, r.x, r.height.max(12), h.text.trim()));
    }
    parts.sort_by_key(|p| (p.0, p.1));
    let mut text = String::new();
    while !parts.is_empty() {
        let mut n = 1;
        let mut height = parts[0].2;
        let mut sum = parts[0].0;
        for &(cy, _, h, _) in &parts[1..] {
            let tol = 28_f64.max(1.2 * h.min(height) as f64);
            if (cy as f64 - sum as f64 / n as f64).abs() > tol {
                break;
            }
            sum += cy;
            height = height.min(h);
            n += 1;
        }
        parts[..n].sort_by_key(|p| p.1);
        for (_, _, _, s) in parts.drain(..n) {
            text.push_str(s);
        }
    }
    dialogue(&text)
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Clamp {
    pub number: u32,
    pub pursuit: u32,
    pub kind: Option<u8>,
    pub issued: f64,
}
#[derive(Default)]
pub(super) struct Results {
    pub attempts: u32,
    pub catches: u32,
    pub unconfirmed: u32,
    pub pending: VecDeque<Clamp>,
    late: Option<Clamp>,
    pub showcase: Option<(Reward, f64)>,
    seen: BTreeSet<&'static str>,
    unreadable: bool,
    gap: u32,
    pub next_ocr: f64,
}
impl Results {
    pub fn expire(&mut self, now: f64) -> Option<Clamp> {
        if self.pending.front().is_some_and(|p| now - p.issued >= 2.8) {
            let p = self.pending.pop_front()?;
            if p.number == self.attempts {
                self.late = Some(p);
            }
            self.unconfirmed += 1;
            return Some(p);
        }
        None
    }
    pub fn queue(&mut self, now: f64, pursuit: Option<u32>, kind: Option<u8>) {
        if self.pending.is_empty() {
            self.gap = 0;
            self.unreadable = false;
            self.next_ocr = now + 0.18;
        }
        self.pending.push_back(Clamp {
            number: self.attempts,
            pursuit: pursuit.unwrap_or(self.attempts),
            kind,
            issued: now,
        });
    }
    pub fn baseline(&mut self, names: Toasts, visible: bool) {
        self.seen = names.into_keys().collect();
        self.unreadable = self.seen.is_empty() && visible;
    }
    pub fn fresh(&mut self, names: Toasts, visible: bool) -> Vec<Reward> {
        if names.is_empty() && !visible {
            self.gap += 1;
            if self.gap >= 2 {
                self.seen.clear();
                self.unreadable = false;
            }
            return vec![];
        }
        self.gap = 0;
        if self.unreadable {
            return vec![];
        }
        names
            .into_iter()
            .filter_map(|(name, radiant)| {
                self.seen.insert(name).then_some(Reward {
                    name,
                    radiant,
                    new: false,
                })
            })
            .collect()
    }
    pub fn restore(&mut self, appeared: f64, new: bool) -> Option<u32> {
        let p = self.late?;
        if !new
            || !self.pending.is_empty()
            || p.number != self.attempts
            || appeared - p.issued > 15.
        {
            return None;
        }
        self.late = None;
        self.unconfirmed -= 1;
        self.pending.push_back(p);
        Some(p.number)
    }
    pub fn credit(&mut self, r: Reward, now: f64, dialogue: bool) -> Option<Clamp> {
        let (index, _) = self.pending.iter().enumerate().max_by_key(|(_, p)| {
            (
                p.kind.is_some_and(|id| r.matches(id)),
                now - p.issued >= 0.25,
                p.number,
            )
        })?;
        let p = self.pending.remove(index)?;
        self.late = None;
        self.seen.insert(r.name);
        self.showcase = (!dialogue).then_some((r, now + 4.5));
        self.catches += 1;
        Some(p)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_toasts_and_longest_dialogue() {
        for (alias, name) in ALIASES.iter() {
            let r = toast(&format!("Received: {alias} Radiant ×1")).unwrap();
            assert_eq!(r.name, *name);
            assert!(r.radiant);
            assert_eq!(dialogue(&format!("My first {alias}!")).unwrap().name, *name);
        }
        assert!(dialogue("请帮我捕捉海胆").is_none());
        assert!(toast("今日任务抓到海胆").is_none());
    }
    #[test]
    fn overlapping_clamps_and_late_first_catch() {
        let mut r = Results::default();
        r.attempts = 1;
        r.queue(0., Some(1), Some(1));
        r.attempts = 2;
        r.queue(0.4, Some(2), Some(3));
        assert_eq!(
            r.credit(toast("海胆").unwrap(), 0.45, false)
                .unwrap()
                .number,
            2
        );
        assert_eq!(r.expire(3.).unwrap().number, 1);
        assert!(r.restore(4., true).is_none());
        r.attempts = 3;
        r.queue(5., Some(3), None);
        r.expire(8.);
        assert_eq!(r.restore(20., true), Some(3));
        assert_eq!(r.unconfirmed, 1);
    }
}

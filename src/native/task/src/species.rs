//! Canonical ledger names, in-game rarity and observed spellings.
//!
//! Each row of fish.txt is name | tier | aliases. English labels are ASCII.
//! Extra species occur in catch dialogues without a confirmed tier. Chinese
//! aliases include OCR errors and former or regional names. For source notes
//! see the December 2026 cross-check against the handbook, GameNavi, GameWith
//! and BWIKI in the history of the fish_rarity module.
use std::{collections::HashMap, sync::LazyLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FishRarity {
    Normal,
    Purple,
    Gold,
}

impl FishRarity {
    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Purple => "purple",
            Self::Gold => "gold",
        }
    }
}

#[derive(Debug)]
pub struct FishSpecies {
    pub name: &'static str,
    pub rarity: Option<FishRarity>,
    aliases: &'static str,
    length: usize,
}

impl FishSpecies {
    pub const GLYPHS: &'static str =
        "鱼鲑鲳鳟鲤鲈鳗鳅鲔鲷鳜鳕鲫鳝鳇魟鲀豚鳉鱂鮨鲆鳎鳐鲹鳀鱥鿕鲇鰤鳢鲯鳑鲏鲨鲸虾蟹贝螺蚌";

    pub fn all() -> &'static [Self] {
        static SPECIES: LazyLock<Vec<FishSpecies>> = LazyLock::new(|| {
            include_str!("fish.txt")
                .lines()
                .map(|line| {
                    let (name, fields) = line.split_once('|').expect("fish name and tier");
                    let (tier, aliases) = fields.split_once('|').unwrap_or((fields, ""));
                    let rarity = match tier {
                        "gold" => Some(FishRarity::Gold),
                        "purple" => Some(FishRarity::Purple),
                        "normal" => Some(FishRarity::Normal),
                        "extra" => None,
                        _ => panic!("unknown fish tier for {name}"),
                    };
                    FishSpecies {
                        name,
                        rarity,
                        aliases,
                        length: name.chars().count(),
                    }
                })
                .collect()
        });
        &SPECIES
    }

    pub fn aliases(&self) -> impl Iterator<Item = &'static str> + use<> {
        self.aliases.split_terminator('|')
    }

    /// Exact names and known aliases only. Never guess a clipped name in
    /// inventory or sale contexts. Callers normalize the UI text first.
    pub fn lookup(spelling: &str) -> Option<&'static Self> {
        static NAMES: LazyLock<HashMap<&str, &FishSpecies>> = LazyLock::new(|| {
            let mut names = HashMap::new();
            for fish in FishSpecies::all() {
                names.insert(fish.name, fish);
                for alias in fish.aliases() {
                    names.insert(alias, fish);
                }
            }
            names
        });
        NAMES.get(spelling).copied()
    }

    /// Static rarity overrides a badge, including when a common fish is
    /// misread as gold by glare. Only unranked catches can use the badge.
    pub fn rare_catch(name: &str, badge: Option<FishRarity>) -> Option<FishRarity> {
        Self::lookup(name)
            .and_then(|fish| fish.rarity)
            .or(badge)
            .filter(|tier| *tier != FishRarity::Normal)
    }

    /// Recover a clipped Chinese catch notification. Input uses simplified
    /// characters. A tie at the best rank is not evidence for any species.
    pub fn from_toast(text: &str, badge: Option<FishRarity>) -> Option<&'static Self> {
        let len = text.chars().count();
        if len < 2 || text.is_ascii() {
            return None;
        }
        if let Some(fish) = Self::lookup(text) {
            return Some(fish);
        }
        if text.ends_with(['的', '是']) || !text.chars().all(|c| ('一'..='鿿').contains(&c)) {
            return None;
        }
        let short = len == 2;
        if short && text != "脚立" && !text.chars().any(|ch| Self::GLYPHS.contains(ch)) {
            return None;
        }

        let mut best = None;
        let mut only = None;
        for fish in Self::all() {
            let missing = fish.length.saturating_sub(len);
            let primary = if short {
                // A two-character crop is most often missing its left edge.
                if missing != 1 {
                    continue;
                }
                if fish.name.ends_with(text) {
                    true
                } else if text != "脚立" && fish.name.starts_with(text) {
                    false
                } else {
                    continue;
                }
            } else if ((1..=3).contains(&missing) && fish.name.ends_with(text))
                || (missing == 1 && fish.name.starts_with(text))
            {
                true
            } else if (1..=2).contains(&missing) && fish.name.contains(text) {
                false
            } else {
                continue;
            };

            // Prefer active species, then edges over inner fragments. A
            // matching badge can break a tie but never outrank those rules.
            let rank = (
                fish.rarity.is_some(),
                primary,
                badge.is_some() && fish.rarity == badge,
            );
            if best.is_none_or(|previous| rank > previous) {
                best = Some(rank);
                only = Some(fish);
            } else if best == Some(rank) {
                only = None;
            }
        }
        only
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badge_can_break_a_tie_but_cannot_override_a_known_tier() {
        use FishRarity::*;
        let lookup = |s: &str, badge| FishSpecies::from_toast(s, badge).map(|f| f.name);
        assert_eq!(lookup("刺盖鱼", None), None);
        assert_eq!(lookup("刺盖鱼", Some(Gold)), None);
        assert_eq!(lookup("刺盖鱼", Some(Purple)), Some("主刺盖鱼"));
        assert_eq!(lookup("刺盖鱼", Some(Normal)), Some("弓纹刺盖鱼"));
        assert_eq!(lookup("脚立", Some(Gold)), Some("黄脚立"));
        assert_eq!(lookup("云果的", None), None);
        assert_eq!(lookup("赤红", None), Some("赤魟"));
        assert_eq!(lookup("额隆头", None), None);
        assert_eq!(lookup("条尾魟", Some(Gold)), Some("黑斑条尾魟"));
        assert_eq!(lookup("刺尾鱼", None), Some("蓝刺尾鱼"));
        assert_eq!(lookup("点石斑", None), Some("红点石斑鱼"));
        assert_eq!(lookup("arapaima", None), None);
        assert_eq!(FishSpecies::rare_catch("小黄鱼", Some(Gold)), None);
        assert_eq!(
            FishSpecies::rare_catch("主刺盖鱼", Some(Gold)),
            Some(Purple)
        );
        assert_eq!(FishSpecies::rare_catch("乌鲳", Some(Gold)), Some(Gold));
        assert_eq!(FishSpecies::rare_catch("?", Some(Purple)), Some(Purple));
    }

    #[test]
    fn every_spelling_has_one_ledger_account() {
        for fish in FishSpecies::all() {
            for key in std::iter::once(fish.name).chain(fish.aliases()) {
                assert!(!key.trim().is_empty());
                assert_eq!(FishSpecies::lookup(key).unwrap().name, fish.name);
            }
        }
        assert_eq!(FishSpecies::lookup("褐鳟").unwrap().name, "亚东鲑");
        assert_eq!(FishSpecies::lookup("赤红").unwrap().name, "赤魟");
        assert_eq!(
            FishSpecies::lookup("arapaima").unwrap().rarity,
            Some(FishRarity::Gold)
        );
        assert_eq!(FishSpecies::lookup("乌鲳").unwrap().rarity, None);
        assert!(FishSpecies::lookup("脚立").is_none());
    }
}

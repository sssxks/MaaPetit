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
}

impl FishSpecies {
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
}

#[cfg(test)]
mod tests {
    use super::*;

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

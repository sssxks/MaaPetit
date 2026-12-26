//! Desktop and mobile catches share the handbook's canonical ledger names.
use super::{CatchKind, Event, Rarity};
use maapetit_account::Catch;
use regex::Regex;
use serde::Deserialize;
use std::{collections::HashMap, sync::LazyLock};

#[derive(Deserialize)]
struct Handbook {
    creatures: Vec<Entry>,
}
#[derive(Deserialize)]
struct Entry {
    names: HashMap<String, String>,
    kind: String,
    rank: u8,
}

#[derive(Clone, Copy, PartialEq)]
struct Species {
    name: &'static str,
    kind: CatchKind,
    rarity: Rarity,
}

fn fold(text: &str) -> String {
    super::super::zh::normalize(text)
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

static BOOK: LazyLock<Handbook> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../../../../src/data/handbook/creatures.json"
    ))
    .expect("creature handbook")
});
static NAMES: LazyLock<HashMap<String, Species>> = LazyLock::new(|| {
    let mut names = HashMap::new();
    for entry in &BOOK.creatures {
        let kind = match entry.kind.as_str() {
            "fish" => CatchKind::Fishing,
            "shore" => CatchKind::Shore,
            "insect" => CatchKind::Insect,
            _ => continue,
        };
        let rarity = match entry.rank {
            3 => Rarity::Gold,
            2 => Rarity::Purple,
            _ => Rarity::Normal,
        };
        let species = Species {
            name: &entry.names["zh-CN"],
            kind,
            rarity,
        };
        for spelling in entry.names.values() {
            let key = fold(spelling);
            if !key.is_empty() {
                names.insert(key, species);
            }
        }
    }
    for row in include_str!("../glen/species.txt").lines() {
        let mut parts = row.split('|');
        if let Some(species) = parts
            .next()
            .and_then(|name| names.get(&fold(name)))
            .copied()
        {
            for alias in parts {
                names.entry(fold(alias)).or_insert(species);
            }
        }
    }
    names
});

static PREFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:(?:恭喜)?(?:获得|钓到|钓上|抓到|捕到|捉到|夹到|捕获|捡到|拾到)了?|[+＋]\s*\d+|(?:obtained|received|caught|captured|found)\s*:?\s+)").unwrap()
});
static QUANTITY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:[xX×*＋+]\s*\d+|\d+\s*[条尾个只份])\s*$").unwrap());
static RADIANT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:的?焕彩(?:个体)?|[（(\[【]\s*radiant\s*[）)\]】])").unwrap()
});

fn event(species: Species, radiant: bool, is_new: bool) -> Event {
    Event {
        kind: species.kind,
        upgrade: false,
        catch: Catch {
            name: Some(species.name.into()),
            rarity: species.rarity,
            radiant,
            is_new,
            is_gold: false,
        },
    }
}

pub(super) fn toast(line: &str, badge: Option<Rarity>) -> Option<Event> {
    let text = super::super::zh::normalize(line.trim());
    let name = PREFIX.replace(&text, "");
    let name = RADIANT.replace(&name, "");
    let name = QUANTITY.replace(&name, "");
    // Match the complete row after joining OCR fragments. In particular,
    // "海胆" + "龙虾汤" is a dish, not a sea urchin.
    let mut species = *NAMES.get(&fold(&name))?;
    if species.rarity == Rarity::Normal {
        if let Some(rarity) = badge {
            species.rarity = rarity;
        }
    }
    Some(event(species, RADIANT.is_match(&text), false))
}

static CUE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:第一次(?:钓到|钓上|抓到|捕到|捉到|夹到|拾到|捡到|发现|找到|获得|捕获)了?|钓到了|钓上了|抓到了|捕到了|捉到了|夹到了|捕获了|是少见的|上钩了|……是)").unwrap()
});
static EN_CUE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:my first|caught a radiant variant of|i(?:ve)? (?:just )?(?:caught|captured|found|collected)|what a catch|a catch|got you|new radiant glow)\b").unwrap()
});

pub(super) fn dialogue(raw: &str) -> Option<Event> {
    let english = raw.to_ascii_lowercase().replace(['’', '\''], "");
    let text = super::super::zh::normalize(raw)
        .split_whitespace()
        .collect::<String>();
    let radiant = RADIANT.is_match(&text)
        || text.contains("焕发了新光彩")
        || english.contains("radiant variant")
        || english.contains("new radiant glow");
    let is_new = ["第一次", "首次", "初次", "新图鉴"]
        .iter()
        .any(|cue| text.contains(cue))
        || english.contains("my first")
        || english.contains("first time");
    if EN_CUE.is_match(&english) {
        // Keep word boundaries so that an English species such as "Eel"
        // cannot be recovered from the middle of "feeling".
        let words: Vec<_> = english
            .split(|ch: char| !ch.is_ascii_alphabetic())
            .filter(|word| !word.is_empty())
            .collect();
        let mut best = None;
        for start in 0..words.len() {
            let mut candidate = String::new();
            for word in &words[start..] {
                candidate.push_str(word);
                if candidate.len() > 64 {
                    break;
                }
                if let Some(&species) = NAMES.get(&candidate) {
                    if best.is_none_or(|(len, _)| candidate.len() > len) {
                        best = Some((candidate.len(), species))
                    }
                }
            }
        }
        return Some(event(best?.1, radiant, is_new));
    }
    let clause = match CUE.find_iter(&text).last() {
        Some(m) => &text[m.end()..],
        None if radiant => text.as_str(),
        _ => return None,
    };
    if !clause
        .trim_end_matches(['”', '’', '」', '』', '】', '》', '）', ')'])
        .ends_with(['。', '！', '？', '!'])
        && !clause.contains("焕彩个体")
    {
        return None;
    }
    let name = fold(&RADIANT.replace(clause, ""));
    // Prefer a full long species over a shorter suffix such as 草鱼.
    let species = NAMES
        .iter()
        .filter(|(alias, _)| !alias.is_ascii() && name.ends_with(alias.as_str()))
        .max_by_key(|(alias, _)| alias.len())?
        .1;
    Some(event(*species, radiant, is_new))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_species_round_trip_and_english_aliases_keep_their_category() {
        for e in &BOOK.creatures {
            let name = &e.names["zh-CN"];
            assert_eq!(toast(name, None).unwrap().catch.name.as_ref(), Some(name));
        }
        let crab = toast("Obtained: Strawberry Crab (Radiant) x1", None).unwrap();
        assert_eq!(crab.kind, CatchKind::Shore);
        assert_eq!(crab.catch.name.as_deref(), Some("草莓蟹"));
        assert!(crab.catch.radiant);
        assert_eq!(toast("獨角仙 ×1", None).unwrap().kind, CatchKind::Insect);
        assert_eq!(toast("椰子螺", None).unwrap().catch.rarity, Rarity::Gold);
    }
    #[test]
    fn only_completed_catch_lines_and_exact_items() {
        assert!(dialogue("I caught a Strawberry Crabapple!").is_none());
        for raw in [
            "第一次获得了海胆龙虾汤！",
            "第一次获得了独角仙米面包！",
            "我喜欢草莓蟹！",
            "焕发了新光彩！抓到了难得一见的",
            "第一次抓到了萤火虫",
        ] {
            assert!(dialogue(raw).is_none(), "{raw}");
        }
        assert!(toast("海胆 龙虾汤 x1", None).is_none());
        assert!(dialogue("第一次抓到了发光的萤火虫！").unwrap().catch.is_new);
        assert!(
            dialogue("I caught a radiant variant of Strawberry Crab!")
                .unwrap()
                .catch
                .radiant
        );
    }
}

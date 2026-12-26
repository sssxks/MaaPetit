//! Desktop and mobile catches share the handbook's canonical ledger names.
use super::{CatchKind, Event, Rarity};
use maapetit_account::Catch;
use petit_task::{
    creature::{compact, normalize_english, Catalog, Creature, Kind},
    FishRarity,
};
use regex::Regex;
use serde::Deserialize;
use std::{collections::HashSet, sync::LazyLock};

static BOOK: LazyLock<Catalog> = LazyLock::new(Catalog::desktop);

// A crop such as 仙人掌 can be an otherwise unique suffix of 海仙人掌.
static MATERIALS: LazyLock<HashSet<String>> = LazyLock::new(|| {
    #[derive(Deserialize)]
    struct Item {
        name: String,
        category: String,
    }
    #[derive(Deserialize)]
    struct Prices {
        items: Vec<Item>,
    }
    let prices: Prices = serde_json::from_str(include_str!(
        "../../../../../../../resource/data/material_prices.json"
    ))
    .expect("material prices");
    let dishes: Vec<Item> = serde_json::from_str(include_str!(
        "../../../../../../../resource/data/cuisine_recipes.json"
    ))
    .expect("cuisine recipes");
    prices
        .items
        .into_iter()
        .filter(|i| Kind::material(&i.category).is_none())
        .chain(dishes)
        .map(|i| compact(&super::super::zh::normalize(&i.name)))
        .collect()
});

static PREFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:(?:恭喜)?(?:获得|钓到|钓上|抓到|捕到|捉到|夹到|捕获|捡到|拾到)了?|[+＋]\s*\d+|(?:obtained|received|caught|captured|found)\s*:?\s+)").unwrap()
});
static QUANTITY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:[xX×*＋+]\s*\d+|\d+\s*[条尾个只份])\s*$").unwrap());
static RADIANT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:的?焕彩(?:个体)?|[（(\[【]\s*radiant\s*[）)\]】])").unwrap()
});

fn event(species: Creature<'_>, radiant: bool, is_new: bool) -> Event {
    Event {
        kind: match species.kind {
            Kind::Fish => CatchKind::Fishing,
            Kind::Shore => CatchKind::Shore,
            Kind::Insect => CatchKind::Insect,
        },
        upgrade: false,
        catch: Catch {
            name: Some(species.name.into()),
            rarity: match species.rarity {
                FishRarity::Normal => Rarity::Normal,
                FishRarity::Purple => Rarity::Purple,
                FishRarity::Gold => Rarity::Gold,
            },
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
    let key = compact(&name);
    let species = BOOK.lookup(&key).or_else(|| {
        if MATERIALS.contains(&key) {
            return None;
        }
        let tier = badge.map(|b| match b {
            Rarity::Gold => FishRarity::Gold,
            Rarity::Purple => FishRarity::Purple,
            Rarity::Normal => FishRarity::Normal,
        });
        BOOK.clipped(&key, tier, |_| true)
    })?;
    let mut result = event(species, RADIANT.is_match(&text), false);
    if result.catch.rarity == Rarity::Normal {
        result.catch.rarity = badge.unwrap_or(Rarity::Normal);
    }
    Some(result)
}

static CUE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:第一次(?:钓到|钓上|抓到|捕到|捉到|夹到|拾到|捡到|发现|找到|获得|捕获)了?|钓到了|钓上了|抓到了|捕到了|捉到了|夹到了|捕获了|是少见的|上钩了|……是)").unwrap()
});
static EN_CUE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:my first|caught a radiant variant of|i(?:ve)? (?:just )?(?:caught|captured|found|collected)|what a catch|a catch|got you|new radiant glow)\b").unwrap()
});

pub(super) fn dialogue(raw: &str) -> Option<Event> {
    let english = normalize_english(raw);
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
        // Desktop OCR can split a word. Keep the longest joined phrase
        // with whole word boundaries, so "decoding" cannot yield "Cod".
        let mut words = english
            .split(|ch: char| !ch.is_ascii_alphabetic())
            .filter(|word| !word.is_empty())
            .peekable();
        let mut best = None;
        let mut candidate = String::new();
        while words.peek().is_some() {
            candidate.clear();
            for word in words.clone() {
                candidate.push_str(word);
                if candidate.len() > 64 {
                    break;
                }
                if let Some(species) = BOOK.lookup(&candidate) {
                    if best.is_none_or(|(len, _)| candidate.len() > len) {
                        best = Some((candidate.len(), species))
                    }
                }
            }
            words.next();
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
    let name = compact(&RADIANT.replace(clause, ""));
    // English requires a word boundary and a matching cue above.
    if name.ends_with(|c: char| c.is_ascii()) {
        return None;
    }
    Some(event(BOOK.tail(&name, |_| true)?, radiant, is_new))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_species_round_trip_and_english_aliases_keep_their_category() {
        for e in petit_task::creature::handbook() {
            let name = &e.names["zh-CN"];
            let expected = toast(name, None).unwrap();
            assert_eq!(expected.catch.name.as_ref(), Some(name));
            for (lang, spelling) in &e.names {
                assert_eq!(
                    toast(spelling, None).as_ref(),
                    Some(&expected),
                    "{spelling}"
                );
                let line = if lang == "en" {
                    format!("I caught a {spelling}!")
                } else {
                    format!("抓到了{spelling}！")
                };
                assert_eq!(dialogue(&line).as_ref(), Some(&expected), "{line}");
            }
        }
        let crab = toast("Obtained: Strawberry Crab (Radiant) x1", None).unwrap();
        assert_eq!(crab.kind, CatchKind::Shore);
        assert_eq!(crab.catch.name.as_deref(), Some("草莓蟹"));
        assert!(crab.catch.radiant);
        assert_eq!(
            toast("ＳＴＲＡＷＢＥＲＲＹ ＣＲＡＢ", None),
            dialogue("I caught a Straw berry Crab!")
        );
        assert_eq!(
            dialogue("I caught a ＳＴＲＡＷＢＥＲＲＹ ＣＲＡＢ!")
                .unwrap()
                .catch
                .name,
            crab.catch.name
        );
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

    #[test]
    fn clips_only_complete_unknown_item_rows() {
        for name in MATERIALS.iter() {
            assert!(toast(name, None).is_none(), "{name}");
        }
        assert!(toast("仙人掌", Some(Rarity::Normal)).is_none());
        assert!(toast("龍魚", None).is_none());
        assert_eq!(
            toast("龍魚", Some(Rarity::Gold))
                .unwrap()
                .catch
                .name
                .as_deref(),
            Some("银龙鱼")
        );
        let row = toast("畫海扇蛤 x1", Some(Rarity::Purple)).unwrap();
        assert_eq!(row.catch.name.as_deref(), Some("油画海扇蛤"));
        assert_eq!(row.kind, CatchKind::Shore);
    }
}

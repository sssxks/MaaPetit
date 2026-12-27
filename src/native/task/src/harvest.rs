//! Harvest OCR interpretation. Both hosts borrow their existing catalog.
//! Desktop OCR translates regional UI terms before matching and only trusts
//! complete rows. Resident OCR can recover individual fragments of a row.
mod rows;
pub use rows::{Hit, Rows, Slot, desktop_dialogue, desktop_lines};
pub(crate) mod state;

use crate::{
    FishRarity as Rarity,
    creature::{Catalog, Creature, compact, normalize_english, simplify},
};
use regex::Regex;
use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Observation<'a> {
    pub species: Creature<'a>,
    pub radiant: bool,
    pub is_new: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Badge {
    pub observed: Option<Rarity>,
    pub promote: Option<Rarity>,
}

impl<'a> Observation<'a> {
    fn toast(mut species: Creature<'a>, badge: Badge, radiant: bool) -> Self {
        if species.rarity == Rarity::Normal {
            species.rarity = badge.promote.unwrap_or(Rarity::Normal);
        }
        Self {
            species,
            radiant,
            is_new: false,
        }
    }
}

pub struct Materials {
    names: HashSet<String>,
    aliases: HashMap<String, String>,
    pattern: Option<Regex>,
}

impl Materials {
    pub fn new(
        names: HashSet<String>,
        aliases: HashMap<String, String>,
    ) -> Result<Self, regex::Error> {
        let mut keys: Vec<_> = aliases.keys().filter(|k| !k.is_empty()).collect();
        keys.sort_by_key(|k| std::cmp::Reverse(k.chars().count()));
        let pattern = if keys.is_empty() {
            None
        } else {
            Some(Regex::new(
                &keys
                    .into_iter()
                    .map(|k| regex::escape(k))
                    .collect::<Vec<_>>()
                    .join("|"),
            )?)
        };
        Ok(Self {
            names,
            aliases,
            pattern,
        })
    }

    fn contains(&self, key: &str) -> bool {
        if self.names.contains(key) {
            return true;
        }
        let Some(pattern) = &self.pattern else {
            return false;
        };
        let canonical =
            pattern.replace_all(key, |m: &regex::Captures<'_>| self.aliases[&m[0]].as_str());
        self.names.contains(&*canonical)
    }
}

macro_rules! pattern {
    ($name:ident, $re:literal) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).unwrap());
    };
}
// Match str.strip()/split() and re.IGNORECASE in the resident OCR protocol.
// Python includes four ASCII separators and both dotted and dotless I.
fn space(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\x1c'..='\x1f')
}
pub fn trim_ocr(text: &str) -> &str {
    text.trim_matches(space)
}

pattern!(
    PREFIX,
    r"^(?:恭喜)?(?:获得了?|钓到了?|钓上了?|抓到了?|捕到了?|捉到了?|夹到了?|捕获了?|捡到了?|拾到了?|[+＋][\s\x1c-\x1f]*\d+)[\s\x1c-\x1f]*"
);
pattern!(
    QUANTITY,
    r"[\s\x1c-\x1f]*(?:[xX×*＋+][\s\x1c-\x1f]*\d+|\d+[\s\x1c-\x1f]*[条尾个只份])+$"
);
pattern!(
    SUFFIX,
    r"(?:的?焕彩个体|[（(\[【·•\s\x1c-\x1f]+焕彩[）)\]】]?|的?焕彩$).*$"
);
pattern!(
    GAIN,
    r"(?i)^(?:obta[iİı]ned|rece[iİı]ved|caught|captured|found)[\s\x1c-\x1f]*:?[\s\x1c-\x1f]+"
);
pattern!(
    LABEL,
    r"(?i)[\s\x1c-\x1f]*[\[(（][\s\x1c-\x1f]*rad[iİı]ant[\s\x1c-\x1f]*[\])）][\s\x1c-\x1f]*$"
);
pattern!(EN_RAD, r"\b(?:radiant variant|new radiant glow)\b");
pattern!(
    CUE,
    r"(?:第一次(?:钓到|钓上|抓到|捕到|捉到|夹到|拾到|捡到|发现|找到|获得|捕获)了?|钓到了|钓上了|抓到了|捕到了|捉到了|夹到了|捕获了|竟然是少见的|是少见的|上钩了|……是)"
);
pattern!(
    EN_CUE,
    r"\b(?:my first|caught a radiant variant of|i(?:ve)? (?:just )?(?:caught|captured|found|collected)|what a catch|a catch|got you|new radiant glow)\b"
);
pattern!(EN_NEW, r"\b(?:my first|first time)\b");
pattern!(
    DESKTOP_PREFIX,
    r"(?i)^(?:(?:恭喜)?(?:获得|钓到|钓上|抓到|捕到|捉到|夹到|捕获|捡到|拾到)了?|[+＋]\s*\d+|(?:obtained|received|caught|captured|found)\s*:?\s+)"
);
pattern!(
    DESKTOP_RAD,
    r"(?i)(?:的?焕彩(?:个体)?|[（(\[【]\s*radiant\s*[）)\]】])"
);
pattern!(DESKTOP_QTY, r"(?:[xX×*＋+]\s*\d+|\d+\s*[条尾个只份])\s*$");

fn without_suffix<'a>(text: &'a str, re: &Regex) -> &'a str {
    re.find(text).map_or(text, |m| &text[..m.start()])
}
fn without_prefix<'a>(text: &'a str, re: &Regex) -> &'a str {
    re.find(text).map_or(text, |m| &text[m.end()..])
}
fn clean(text: &str) -> &str {
    let name = without_prefix(without_suffix(text, &SUFFIX), &PREFIX);
    let name = without_suffix(without_suffix(name, &QUANTITY), &LABEL);
    trim_ocr(without_prefix(without_suffix(name, &QUANTITY), &GAIN))
}

fn radiant(text: &str, english: &str, lines: &[&str]) -> bool {
    text.contains("焕彩")
        || text.contains("焕发了新光彩")
        || EN_RAD.is_match(english)
        || lines
            .iter()
            .any(|l| LABEL.is_match(without_suffix(l, &QUANTITY)))
}
fn radiant_line(text: &str) -> bool {
    let joined = text.split(space).collect::<String>();
    radiant(&simplify(&joined), &normalize_english(text), &[text])
}

enum Item<'a> {
    Material,
    Species(Creature<'a>),
    Unknown,
}
pub struct Resident<'a> {
    pub catalog: &'a Catalog,
    pub materials: &'a Materials,
}

impl<'a> Resident<'a> {
    fn item(&self, raw: &str, badge: Badge) -> Item<'a> {
        let text = simplify(raw);
        let name = clean(&text);
        if name.is_empty() {
            return Item::Unknown;
        }
        if let Some(e) = self.catalog.lookup(name) {
            return Item::Species(e);
        }
        if self.materials.contains(name) {
            return Item::Material;
        }
        let key: String = name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '一'..='鿿' | '·' | '•' | '-'))
            .collect();
        if !key.contains(|c: char| matches!(c, '一'..='鿿')) {
            return Item::Unknown;
        }
        if key != name {
            if let Some(e) = self.catalog.lookup(&key) {
                return Item::Species(e);
            }
            if self.materials.contains(&key) {
                return Item::Material;
            }
        }
        if !raw.contains(['%', '％'])
            && !key.contains(|c: char| c.is_ascii_digit())
            && let Some(e) = self.catalog.clipped(&key, badge.observed, |_| true)
        {
            return Item::Species(e);
        }
        Item::Unknown
    }

    fn row(&self, parts: &[&str], joined: &str, badge: Badge) -> Option<Observation<'a>> {
        let first = self.item(joined, badge);
        if matches!(first, Item::Material) {
            return None;
        }
        if parts.len() == 1 {
            return match first {
                Item::Species(e) => Some(Observation::toast(e, badge, radiant_line(joined))),
                _ => None,
            };
        }
        // Reject split dishes before trying any individual creature name.
        let spaced = parts.join(" ");
        let second = self.item(&spaced, badge);
        if matches!(second, Item::Material) {
            return None;
        }
        let mut rad = radiant(
            &simplify(&joined.split(space).collect::<String>()),
            &normalize_english(&spaced),
            parts,
        );
        for (candidate, item) in [(joined, first), (spaced.as_str(), second)]
            .into_iter()
            .chain(parts.iter().map(|s| (*s, self.item(s, badge))))
        {
            rad |= radiant_line(candidate);
            if let Item::Species(e) = item {
                return Some(Observation::toast(e, badge, rad));
            }
        }
        None
    }
}

pub struct Desktop<'a> {
    pub catalog: &'a Catalog,
    pub materials: &'a HashSet<String>,
}
impl<'a> Desktop<'a> {
    pub fn toast(&self, text: &str, observed: Option<Rarity>) -> Option<Observation<'a>> {
        let name = without_prefix(text, &DESKTOP_PREFIX);
        let name = DESKTOP_RAD.replace(name, "");
        let key = compact(without_suffix(&name, &DESKTOP_QTY));
        let species = self.catalog.lookup(&key).or_else(|| {
            if self.materials.contains(&key) {
                return None;
            }
            self.catalog.clipped(&key, observed, |_| true)
        })?;
        Some(Observation::toast(
            species,
            Badge {
                observed,
                promote: observed,
            },
            DESKTOP_RAD.is_match(text),
        ))
    }

    // Native OCR can split inside an English word. Preserve boundaries at
    // both ends of the joined phrase to avoid e.g. Cod in "decoding".
    fn english(&self, english: &str) -> Option<Creature<'a>> {
        let mut words = english
            .split(|c: char| !c.is_ascii_alphabetic())
            .filter(|w| !w.is_empty())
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
                if let Some(e) = self.catalog.lookup(&candidate)
                    && best.is_none_or(|(len, _)| candidate.len() > len)
                {
                    best = Some((candidate.len(), e));
                }
            }
            words.next();
        }
        best.map(|(_, e)| e)
    }
}

fn new_cue(text: &str) -> bool {
    ["第一次", "首次", "初次", "新图鉴"]
        .iter()
        .any(|cue| text.contains(cue))
}

impl<'a> Resident<'a> {
    pub fn dialogue(&self, lines: &[&str]) -> Option<Observation<'a>> {
        let joined = lines
            .iter()
            .flat_map(|s| s.split(space))
            .collect::<String>();
        let text = simplify(&joined);
        let english = normalize_english(&lines.join(" "));
        let radiant = radiant(&text, &english, lines);
        if EN_CUE.is_match(&english)
            && let Some(species) = self.catalog.in_english(&english, |_| true)
        {
            return Some(Observation {
                species,
                radiant,
                is_new: EN_NEW.is_match(&english),
            });
        }
        let suffix = SUFFIX.is_match(&text);
        let clause = match CUE.find_iter(&text).last() {
            Some(m) => &text[m.start()..],
            None if radiant || suffix => &text,
            _ => return None,
        };
        if !suffix
            && !clause
                .trim_end_matches(|c| "\"'”’」』】》）)".contains(c))
                .ends_with(['。', '！', '？', '!'])
        {
            return None;
        }
        let core = without_suffix(clause, &SUFFIX);
        let species = if let Some(e) = self.catalog.tail(core, |_| true) {
            e
        } else {
            let e = self.catalog.in_text(core, true, |_| true)?;
            let body =
                core.trim_end_matches(|c| "。！？!…，,、 \t\r\n\"'”’」』】》）)".contains(c));
            if body.char_indices().rev().take(12).skip(1).any(|(i, _)| {
                body[i..].contains(e.name)
                    && self.catalog.lookup(&body[i..]).is_none()
                    && self.materials.contains(&body[i..])
            }) {
                return None;
            }
            e
        };
        Some(Observation {
            species,
            radiant,
            is_new: new_cue(&text),
        })
    }
}

impl<'a> Desktop<'a> {
    pub fn dialogue(&self, raw: &str, translated: &str) -> Option<Observation<'a>> {
        let english = normalize_english(raw);
        let text = translated.split_whitespace().collect::<String>();
        let radiant = DESKTOP_RAD.is_match(&text)
            || text.contains("焕发了新光彩")
            || english.contains("radiant variant")
            || english.contains("new radiant glow");
        let is_new =
            new_cue(&text) || english.contains("my first") || english.contains("first time");
        let species = if EN_CUE.is_match(&english) {
            self.english(&english)?
        } else {
            let clause = match CUE.find_iter(&text).last() {
                Some(m) => &text[m.end()..],
                None if radiant => &text,
                _ => return None,
            };
            if !clause
                .trim_end_matches(['”', '’', '」', '』', '】', '》', '）', ')'])
                .ends_with(['。', '！', '？', '!'])
                && !clause.contains("焕彩个体")
            {
                return None;
            }
            let name = compact(&DESKTOP_RAD.replace(clause, ""));
            if name.ends_with(|c: char| c.is_ascii()) {
                return None;
            }
            self.catalog.tail(&name, |_| true)?
        };
        Some(Observation {
            species,
            radiant,
            is_new,
        })
    }
}

#[cfg(test)]
mod tests;

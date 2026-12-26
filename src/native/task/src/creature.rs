//! Shared creature vocabulary. The handbook supplies translations, while
//! each caller chooses which species and tiers are available in its data.
use crate::{FishRarity as Rarity, FishSpecies};
use serde::Deserialize;
use std::{borrow::Cow, collections::HashMap, sync::LazyLock};
use unicode_normalization::UnicodeNormalization;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Fish,
    Shore,
    Insect,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Fish => "fish",
            Self::Shore => "shore",
            Self::Insect => "insect",
        }
    }

    pub fn material(category: &str) -> Option<Self> {
        match category {
            "aquatic" => Some(Self::Fish),
            "coastal" => Some(Self::Shore),
            "terrestrial" => Some(Self::Insect),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Creature<'a> {
    pub name: &'a str,
    pub kind: Kind,
    pub rarity: Rarity,
}

#[derive(Deserialize)]
pub struct HandbookEntry {
    pub names: HashMap<String, String>,
    pub kind: Kind,
    rank: u8,
}

pub fn handbook() -> &'static [HandbookEntry] {
    #[derive(Deserialize)]
    struct Book {
        creatures: Vec<HandbookEntry>,
    }
    static BOOK: LazyLock<Book> = LazyLock::new(|| {
        serde_json::from_str(include_str!(
            "../../../../client/src/data/handbook/creatures.json"
        ))
        .expect("creature handbook")
    });
    &BOOK.creatures
}

fn tier(rank: u8) -> Rarity {
    match rank {
        3 => Rarity::Gold,
        2 => Rarity::Purple,
        _ => Rarity::Normal,
    }
}

// Only translate glyphs here. Regional UI terms can change a species name.
fn simplify(text: &str) -> Cow<'_, str> {
    static CHARS: LazyLock<HashMap<char, char>> = LazyLock::new(|| {
        let terms: serde_json::Value =
            serde_json::from_str(include_str!("../../../maapetit/agent/ocr_terms.json"))
                .expect("OCR terms");
        terms["traditional"]
            .as_str()
            .unwrap()
            .chars()
            .zip(terms["simplified"].as_str().unwrap().chars())
            .collect()
    });
    if text.is_ascii() {
        return Cow::Borrowed(text);
    }
    let mut output = String::new();
    let mut start = 0;
    for (i, c) in text.char_indices() {
        if let Some(&replacement) = CHARS.get(&c) {
            output.push_str(&text[start..i]);
            output.push(replacement);
            start = i + c.len_utf8();
        }
    }
    if start == 0 {
        return Cow::Borrowed(text);
    }
    output.push_str(&text[start..]);
    Cow::Owned(output)
}

fn english(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut space = false;
    for c in text.nfkc().flat_map(char::to_lowercase) {
        if matches!(c, '\'' | '’' | '‘') {
            continue;
        }
        if !c.is_alphanumeric() {
            space = !result.is_empty();
            continue;
        }
        if space {
            result.push(' ');
            space = false;
        }
        // The only additional case fold to ASCII after NFKC.
        if c == 'ß' {
            result.push_str("ss");
        } else {
            result.push(c);
        }
    }
    result
}

type Aliases = HashMap<String, &'static str>;

#[derive(Default)]
pub struct AliasesByLanguage {
    pub traditional: Aliases,
    pub chinese: Aliases,
    pub english: Aliases,
}

pub fn harvest_aliases() -> &'static AliasesByLanguage {
    static ALIASES: LazyLock<AliasesByLanguage> = LazyLock::new(|| {
        let mut aliases = AliasesByLanguage::default();
        for entry in handbook().iter().filter(|e| e.kind != Kind::Fish) {
            let name = entry.names["zh-CN"].as_str();
            let tw = &entry.names["zh-TW"];
            if tw != name {
                aliases.traditional.insert(tw.clone(), name);
                aliases.chinese.insert(simplify(tw).into_owned(), name);
            }
            aliases.english.insert(english(&entry.names["en"]), name);
        }
        aliases.chinese.extend(aliases.traditional.clone());
        aliases.chinese.insert("酢浆灰蝶".into(), "酢漿灰蝶");
        aliases
    });
    &ALIASES
}

pub struct Catalog {
    entries: HashMap<String, (Kind, Rarity)>,
}

impl Catalog {
    fn fish() -> HashMap<String, (Kind, Rarity)> {
        let mut entries = HashMap::new();
        for fish in FishSpecies::all() {
            entries.insert(
                fish.name.to_owned(),
                (Kind::Fish, fish.rarity.unwrap_or(Rarity::Normal)),
            );
        }
        entries
    }

    pub fn materials(rows: impl IntoIterator<Item = (String, String, u8)>) -> Self {
        let mut entries = Self::fish();
        for (name, category, quality) in rows {
            let Some(kind) = Kind::material(&category) else {
                continue;
            };
            let mut rarity = tier(quality);
            if kind == Kind::Fish {
                // A normal fish returns no rare catch, leaving the material quality intact.
                let simplified = simplify(&name);
                let key = if !name.chars().all(is_cjk) && !entries.contains_key(&name) {
                    Cow::Owned(english(&name))
                } else {
                    simplified
                };
                rarity = FishSpecies::rare_catch(&key, Some(rarity)).unwrap_or(rarity);
            }
            entries.insert(name, (kind, rarity));
        }
        Self { entries }
    }

    pub fn desktop() -> Self {
        let mut entries = Self::fish();
        for e in handbook() {
            entries.insert(e.names["zh-CN"].clone(), (e.kind, tier(e.rank)));
        }
        Self { entries }
    }

    pub fn entries(&self) -> impl Iterator<Item = Creature<'_>> {
        self.entries
            .iter()
            .map(|(name, &(kind, rarity))| Creature { name, kind, rarity })
    }

    fn get(&self, key: &str) -> Option<Creature<'_>> {
        let (name, &(kind, rarity)) = self.entries.get_key_value(key)?;
        Some(Creature { name, kind, rarity })
    }

    fn chinese(&self, key: &str) -> Option<Creature<'_>> {
        self.get(key)
            .or_else(|| self.get(harvest_aliases().chinese.get(key)?))
    }

    fn english(&self, key: &str) -> Option<Creature<'_>> {
        let target = harvest_aliases().english.get(key).copied().or_else(|| {
            FishSpecies::lookup(key)
                .filter(|_| key.is_ascii())
                .map(|f| f.name)
        })?;
        self.get(target)
    }

    pub fn lookup(&self, raw: &str) -> Option<Creature<'_>> {
        let raw = raw.trim();
        if let Some(entry) = self.chinese(raw) {
            return Some(entry);
        }
        let simplified = simplify(raw);
        if matches!(simplified, Cow::Owned(_)) {
            if let Some(entry) = self.chinese(&simplified) {
                return Some(entry);
            }
        }
        if !raw.chars().all(is_cjk) {
            if let Some(entry) = self.english(&english(raw)) {
                return Some(entry);
            }
        }
        self.get(FishSpecies::lookup(&simplified)?.name)
    }
}

fn is_cjk(c: char) -> bool {
    ('一'..='鿿').contains(&c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translations_do_not_create_missing_materials() {
        let fish = Catalog::materials([]);
        assert!(fish.lookup("九孔").is_none());
        assert!(fish.lookup("strawberry crab").is_none());
        assert_eq!(
            fish.lookup("Sheepshead Wrasse").unwrap().name,
            "黄金突额隆头鱼"
        );
        let book = Catalog::desktop();
        assert_eq!(book.lookup("海伦娜闪蝶").unwrap().name, "光明女神闪蝶");
        assert_eq!(
            book.lookup("ＳＴＲＡＷＢＥＲＲＹ-crab").unwrap().name,
            "草莓蟹"
        );
        assert_eq!(book.lookup("云果的草魚").unwrap().name, "云果的草鱼");
    }
}

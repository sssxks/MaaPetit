//! Shared creature vocabulary. The handbook supplies translations, while
//! each caller chooses which species and tiers are available in its data.
use crate::{FishRarity as Rarity, FishSpecies};
use serde::Deserialize;
use std::{borrow::Cow, collections::HashMap, sync::LazyLock};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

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
pub(crate) fn simplify(text: &str) -> Cow<'_, str> {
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

/// Join OCR pieces after desktop UI translation.
pub fn compact(text: &str) -> String {
    text.nfkc()
        .filter(|c| c.is_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

pub fn normalize_english(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut space = false;
    for c in text.nfkc().flat_map(char::to_lowercase) {
        if matches!(c, '\'' | '’' | '‘') {
            continue;
        }
        // Python's OCR word boundaries include letters and numbers, not
        // alphabetic combining marks. Case folding turns ypogegrammeni into iota.
        let c = if c == '\u{345}' { 'ι' } else { c };
        if !c.is_alphanumeric() || is_combining_mark(c) {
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
            aliases
                .english
                .insert(normalize_english(&entry.names["en"]), name);
        }
        aliases.chinese.extend(aliases.traditional.clone());
        aliases.chinese.insert("酢浆灰蝶".into(), "酢漿灰蝶");
        aliases
    });
    &ALIASES
}

pub struct Catalog {
    entries: HashMap<String, (Kind, Rarity)>,
    // Extra spellings for clients joining split OCR words.
    joined: Aliases,
    // Only inspect spans that can start at the current character.
    widths: HashMap<char, Vec<usize>>,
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
                let fish = FishSpecies::lookup(&name)
                    .or_else(|| FishSpecies::lookup(&simplify(&name)))
                    .or_else(|| {
                        let key = normalize_english(&name);
                        FishSpecies::lookup(&key).filter(|_| key.is_ascii())
                    });
                if let Some(intrinsic) = fish.and_then(|f| f.rarity)
                    && intrinsic != Rarity::Normal
                {
                    rarity = intrinsic;
                }
            }
            entries.insert(name, (kind, rarity));
        }
        Self::new(entries)
    }

    /// The desktop ledger follows the handbook even where a fish alias
    /// points elsewhere (Sheepshead Wrasse). Keep seasonal fish as well.
    pub fn desktop() -> Self {
        let mut entries = Self::fish();
        let mut joined = Aliases::new();
        for e in handbook() {
            let name = e.names["zh-CN"].as_str();
            entries.insert(name.to_owned(), (e.kind, tier(e.rank)));
            joined.insert(normalize_english(&e.names["en"]), name);
            for spelling in e.names.values() {
                let key = compact(&simplify(spelling));
                if !key.is_empty() {
                    joined.insert(key, name);
                }
            }
        }
        for fish in FishSpecies::all() {
            for alias in fish.aliases() {
                joined.entry(compact(&simplify(alias))).or_insert(fish.name);
            }
        }
        let mut catalog = Self::new(entries);
        joined.retain(|key, name| catalog.lookup(key).is_none_or(|e| e.name != *name));
        catalog.joined = joined;
        catalog
    }

    fn new(entries: HashMap<String, (Kind, Rarity)>) -> Self {
        let mut widths = HashMap::<char, Vec<usize>>::new();
        let mut index = |key: &str| {
            if let Some(first) = key.chars().next() {
                let lengths = widths.entry(first).or_default();
                if !lengths.contains(&key.len()) {
                    lengths.push(key.len());
                }
            }
        };
        for key in entries.keys() {
            index(key);
        }
        for (&key, &target) in long_aliases() {
            if entries.contains_key(target) {
                index(key);
            }
        }
        Self {
            entries,
            widths,
            joined: Aliases::new(),
        }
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

    pub fn lookup(&self, raw: &str) -> Option<Creature<'_>> {
        let raw = raw.trim();
        if let Some(name) = self.joined.get(raw) {
            return self.get(name);
        }
        if let Some(entry) = self.chinese(raw) {
            return Some(entry);
        }
        let simplified = simplify(raw);
        if matches!(simplified, Cow::Owned(_))
            && let Some(entry) = self.chinese(&simplified)
        {
            return Some(entry);
        }
        if raw.is_ascii() && raw.bytes().all(|b| b.is_ascii_lowercase()) {
            return self.english_target(raw).and_then(|n| self.get(n));
        }
        if !raw.chars().all(is_cjk)
            && let Some(entry) = self
                .english_target(&normalize_english(raw))
                .and_then(|n| self.get(n))
        {
            return Some(entry);
        }
        self.get(FishSpecies::lookup(&simplified)?.name)
    }

    /// After exact lookup and exclusion of known materials and dishes.
    pub fn clipped(
        &self,
        raw: &str,
        badge: Option<Rarity>,
        allow: impl Fn(Kind) -> bool,
    ) -> Option<Creature<'_>> {
        let key = simplify(raw.trim());
        let len = key.chars().count();
        if len < 2 || key.ends_with(['的', '是']) || !key.chars().all(is_cjk) {
            return None;
        }
        let agrees = |entry: &Creature<'_>| badge.is_none_or(|b| b == entry.rarity);
        let mut fish = allow(Kind::Fish)
            .then(|| FishSpecies::from_toast(&key, badge))
            .flatten()
            .and_then(|f| self.get(f.name))
            .filter(agrees)
            .filter(|e| len >= 3 || badge.is_some() || e.rarity == Rarity::Normal);

        let mut suffix = None;
        let mut prefix = None;
        let mut ambiguous_prefix = false;
        for entry in self
            .entries()
            .filter(|e| e.kind != Kind::Fish && allow(e.kind))
            .filter(agrees)
        {
            let target = simplify(entry.name);
            let left = target.ends_with(&*key);
            let right = target.starts_with(&*key);
            if !left && !right {
                continue;
            }
            // Any matching non-fish edge vetoes the fish, even if the
            // fragment would be too short to identify the other species.
            fish = None;
            if len < 3 {
                return None;
            }
            let missing = target.chars().count() - len;
            if left && (1..=3).contains(&missing) {
                if suffix.is_some() {
                    return None;
                }
                suffix = Some(entry);
            }
            if right && missing == 1 {
                ambiguous_prefix |= prefix.is_some();
                prefix = Some(entry);
            }
        }
        fish.or(suffix)
            .or(if ambiguous_prefix { None } else { prefix })
    }

    pub fn tail(&self, text: &str, allow: impl Fn(Kind) -> bool) -> Option<Creature<'_>> {
        let body = text.trim_end_matches(|c| "。！？!…，,、 \t\r\n\"'”’」』】》）)".contains(c));
        let start = body.char_indices().rev().nth(9).map_or(0, |(i, _)| i);
        let tail = &body[start..];
        tail.char_indices()
            .take_while(|(i, c)| i + c.len_utf8() < tail.len())
            .find_map(|(i, _)| self.lookup(&tail[i..]).filter(|e| allow(e.kind)))
    }

    pub fn in_text(
        &self,
        text: &str,
        rightmost: bool,
        allow: impl Fn(Kind) -> bool,
    ) -> Option<Creature<'_>> {
        if rightmost && let Some(entry) = self.tail(text, &allow) {
            return Some(entry);
        }
        if let Some(entry) = self.lookup(text).filter(|e| allow(e.kind)) {
            return Some(entry);
        }
        let mut best = None;
        let simplified = simplify(text);
        for body in std::iter::once(text).chain(match &simplified {
            Cow::Owned(s) => Some(s.as_str()),
            Cow::Borrowed(_) => None,
        }) {
            for (pos, (start, first)) in body.char_indices().enumerate() {
                let Some(widths) = self.widths.get(&first) else {
                    continue;
                };
                for &width in widths {
                    let Some(key) = body.get(start..start + width) else {
                        continue;
                    };
                    let len = key.chars().count();
                    let score = if rightmost {
                        (pos + len, len)
                    } else {
                        (len, usize::MAX - pos)
                    };
                    if best.is_some_and(|(old, _)| score <= old) {
                        continue;
                    }
                    // Short regional aliases are safe only in exact and tail contexts.
                    let entry = self.get(key).filter(|e| allow(e.kind)).or_else(|| {
                        let target = long_aliases().get(key)?;
                        self.get(target).filter(|e| allow(e.kind))
                    });
                    if let Some(entry) = entry {
                        best = Some((score, entry));
                    }
                }
            }
        }
        best.map(|(_, entry)| entry)
    }

    /// Match non-overlapping whole phrases, longest first at each start.
    /// A filtered or unavailable phrase still consumes all of its words.
    pub fn in_english(&self, text: &str, allow: impl Fn(Kind) -> bool) -> Option<Creature<'_>> {
        let normalized = normalize_english(text);
        let mut rest = normalized.as_str();
        let mut best = None;
        while !rest.is_empty() {
            let mut matched = None;
            for end in rest.match_indices(' ').map(|(i, _)| i).chain([rest.len()]) {
                if end > max_phrase() {
                    break;
                }
                let phrase = &rest[..end];
                if let Some(target) = self.english_target(phrase) {
                    matched = Some((end, target));
                }
            }
            if let Some((end, target)) = matched {
                if let Some(entry) = self.get(target).filter(|e| allow(e.kind)) {
                    best = Some(entry);
                }
                rest = rest[end..].trim_start();
            } else {
                rest = rest.split_once(' ').map_or("", |(_, tail)| tail);
            }
        }
        best
    }
    fn english_target(&self, key: &str) -> Option<&'static str> {
        if !key.is_ascii() {
            return None;
        }
        self.joined
            .get(key)
            .or_else(|| harvest_aliases().english.get(key))
            .copied()
            .or_else(|| FishSpecies::lookup(key).map(|f| f.name))
    }
}

fn max_phrase() -> usize {
    static MAX: LazyLock<usize> = LazyLock::new(|| {
        harvest_aliases()
            .english
            .keys()
            .map(String::len)
            .chain(
                FishSpecies::all()
                    .iter()
                    .flat_map(|f| f.aliases())
                    .map(str::len),
            )
            .max()
            .unwrap()
    });
    *MAX
}

fn long_aliases() -> &'static HashMap<&'static str, &'static str> {
    static LONG: LazyLock<HashMap<&str, &str>> = LazyLock::new(|| {
        let harvest = &harvest_aliases().chinese;
        FishSpecies::all()
            .iter()
            .flat_map(|f| f.aliases().map(move |a| (a, f.name)))
            .filter(|(a, _)| !a.is_ascii() && !harvest.contains_key(*a))
            .chain(harvest.iter().map(|(key, target)| (key.as_str(), *target)))
            .filter(|(key, _)| key.chars().count() >= 3)
            .collect()
    });
    &LONG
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
        assert_eq!(
            book.lookup("Sheepshead Wrasse").unwrap().name,
            "金黄突额隆头鱼"
        );
        assert_eq!(book.lookup("海伦娜闪蝶").unwrap().name, "光明女神闪蝶");
        assert_eq!(
            book.lookup("ＳＴＲＡＷＢＥＲＲＹ-crab").unwrap().name,
            "草莓蟹"
        );
        assert_eq!(book.lookup("云果的草魚").unwrap().name, "云果的草鱼");
    }

    #[test]
    fn clipping_checks_competing_edges_before_accepting_fish() {
        let catalog = Catalog::materials([("进口鱼".into(), "coastal".into(), 2)]);
        assert!(catalog.clipped("口鱼", None, |_| true).is_none());
        assert_eq!(
            catalog
                .clipped("口鱼", None, |k| k == Kind::Fish)
                .unwrap()
                .name,
            "马口鱼"
        );
        assert_eq!(
            catalog
                .clipped("口鱼", Some(Rarity::Normal), |_| true)
                .unwrap()
                .name,
            "马口鱼"
        );
        let book = Catalog::desktop();
        assert_eq!(
            book.clipped("畫海扇蛤", None, |_| true).unwrap().name,
            "油画海扇蛤"
        );
    }

    #[test]
    fn english_phrases_consume_filtered_words_and_keep_boundaries() {
        let book = Catalog::desktop();
        assert!(
            book.in_english("mantis shrimp", |k| k == Kind::Insect)
                .is_none()
        );
        assert!(book.in_english("decoding", |_| true).is_none());
        assert_eq!(
            book.in_english("Strawberry Crab, then Cod!", |_| true)
                .unwrap()
                .name,
            book.lookup("cod").unwrap().name
        );
    }

    #[test]
    fn repeated_material_rows_do_not_change_fish_alias_resolution() {
        let row = ("COD".to_owned(), "aquatic".to_owned(), 0);
        let catalog =
            Catalog::materials([row.clone(), row, ("！鳕鱼！".into(), "aquatic".into(), 0)]);
        assert_eq!(catalog.lookup("COD").unwrap().rarity, Rarity::Purple);
        assert_eq!(catalog.lookup("！鳕鱼！").unwrap().rarity, Rarity::Normal);
        assert_eq!(catalog.lookup("cod\u{5b0}").unwrap().name, "鳕鱼");
        assert!(catalog.lookup("cod\u{345}").is_none());
    }
}

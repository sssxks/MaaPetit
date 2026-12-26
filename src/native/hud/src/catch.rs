//! Catch notification geometry and recognition across a stack of toast crops.

use std::{
    collections::HashMap,
    ffi::{CStr, CString},
};

pub const BAND_LEN: usize = 240 * 17;
pub const TOAST_WIDTH: usize = 416;
pub const WIDE_BAND_LEN: usize = TOAST_WIDTH * 17;
const PADDING: usize = 5;

/// Resize the 24 px name crop straight into a 48 px planar BGR tensor.
/// Half-pixel 2x interpolation has exact 3:1 weights on each axis. Round
/// once after both axes, replicating border pixels (INTER_LINEAR_EXACT).
pub fn line_input(pixels: &[u32], tensor: &mut [f32]) -> bool {
    let width = pixels.len() / 24;
    if !(1..=TOAST_WIDTH).contains(&width)
        || pixels.len() != width * 24
        || tensor.len() != 3 * 48 * width * 2
    {
        return false;
    }
    let neighbor = |i: usize, n: usize| {
        if i.is_multiple_of(2) {
            (i / 2).saturating_sub(1)
        } else {
            (i / 2 + 1).min(n - 1)
        }
    };
    for (c, plane) in tensor.chunks_exact_mut(48 * width * 2).enumerate() {
        let channel = |p: u32| (p >> (8 * c)) & 255;
        for (y, row) in plane.chunks_exact_mut(2 * width).enumerate() {
            let a = &pixels[y / 2 * width..][..width];
            let b = &pixels[neighbor(y, 24) * width..][..width];
            let vertical = |x: usize| 3 * channel(a[x]) + channel(b[x]);
            for (x, v) in row.iter_mut().enumerate() {
                let sum = 3 * vertical(x / 2) + vertical(neighbor(x, width));
                *v = ((sum + 8) >> 4) as f32 / 127.5 - 1.;
            }
        }
    }
    true
}

/// Locate the name in the ARGB band at rows 44..61 of a toast.
/// Wide crops include English word gaps (6–9 px) and a wider gap to the badge.
pub fn bounds(band: &[u32]) -> Option<[i32; 4]> {
    let (width, gap) = match band.len() {
        BAND_LEN => (240, 6),
        WIDE_BAND_LEN => (TOAST_WIDTH, 11),
        _ => return None,
    };
    let mut right = 0;
    let mut left = 0;
    for x in (0..width).rev() {
        let white = band[x..]
            .iter()
            .step_by(width)
            .filter(|&&p| (p >> 16 & 255) > 170 && (p >> 8 & 255) > 170 && (p & 255) > 170)
            .take(2)
            .count();
        if white == 2 {
            if right == 0 {
                right = x + 1;
            }
            left = x;
        } else if right != 0 && left - x >= gap {
            // The label slides in from the left and settles near x=72 or 94.
            // Ignore unrelated highlights further to the right in a wide band.
            if right - left >= 24 && (band.len() == BAND_LEN || left <= 108) {
                return (left >= PADDING && right <= width - PADDING)
                    .then(|| [(left - PADDING) as i32, 40, (right + PADDING) as i32, 64]);
            }
            right = 0;
        }
    }
    // A run still open at the left edge has insufficient padding.
    None
}

// Subset of zh_text.TRAD_TO_SIMP targeting known fish names.
const TRADITIONAL: &str = "亞單囉圖寫寶帶擬東條槍機橫櫻淺滿潛烏燈燭獅異紅紋細絲綠綫線繩羅翹腳蓋藍藥豬貍費躉車軍軟過醜鈍鉆銀銼錦鑷鑽閃間陰陽雙雲電頭額馬鬆魚魨鮃鮍鮪鮭鯉鯛鯧鯷鯽鰉鰍鰓鰟鰨鰩鰭鰺鰻鱂鱈鱒鱔鱖鱗鱧鱷鱸鴛鴦鸚麗黃點龍";
const SIMPLIFIED: &str = "亚单罗图写宝带拟东条枪机横樱浅满潜乌灯烛狮异红纹细丝绿线线绳罗翘脚盖蓝药猪狸费趸车军软过丑钝钻银锉锦镊钻闪间阴阳双云电头额马松鱼鲀鲆鲏鲔鲑鲤鲷鲳鳀鲫鳇鳅鳃鳑鳎鳐鳍鲹鳗鳉鳕鳟鳝鳜鳞鳢鳄鲈鸳鸯鹦丽黄点龙";

fn lines(asset: &str) -> impl Iterator<Item = &str> {
    asset
        .split_terminator('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
}

// The OCR model may miss spaces between title-cased English words.
// Only accept complete catalog entries, never a matching substring.
fn fold_english(text: &mut String) -> bool {
    text.make_ascii_lowercase();
    text.retain(|c| !matches!(c, ' ' | '-' | '\''));
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_lowercase())
}

struct Species {
    name: CString,
    votes: u8,
}

pub struct Reader {
    keys: Vec<String>,
    aliases: Vec<Vec<usize>>,
    catalog: HashMap<String, usize>,
    species: Vec<Species>,
    text: String,
    confirmed: Option<usize>,
    conflict: bool,
}

impl Reader {
    pub fn new(names: &str, keys: &str) -> Option<Self> {
        let rows = lines(names).filter(|s| !s.is_empty()).map(|row| {
            let mut fields = row.split('\t');
            (fields.next().unwrap_or_default(), fields)
        });
        Self::with_species(rows, keys)
    }

    /// Canonical names and optional English labels share the same vote.
    pub fn with_species<'a, I>(
        names: impl IntoIterator<Item = (&'a str, I)>,
        keys: &str,
    ) -> Option<Self>
    where
        I: IntoIterator<Item = &'a str>,
    {
        let mapping: HashMap<_, _> = TRADITIONAL.chars().zip(SIMPLIFIED.chars()).collect();
        let normalize = |s: &str| -> String {
            s.chars()
                .map(|c| mapping.get(&c).copied().unwrap_or(c))
                .collect()
        };
        let mut catalog = HashMap::new();
        let mut species = Vec::new();
        for (name, fields) in names {
            if name.is_empty() {
                return None;
            }
            catalog.insert(normalize(name), species.len());
            for alias in fields {
                let mut key = alias.to_owned();
                if !fold_english(&mut key) || catalog.insert(key, species.len()).is_some() {
                    return None;
                }
            }
            species.push(Species {
                name: CString::new(name).ok()?,
                votes: 0,
            });
        }
        // Normalize once, keeping every model index including blank and space.
        let mut alphabet = vec![String::new()];
        alphabet.extend(lines(keys).map(normalize));
        alphabet.push(" ".into());
        // The model assigns separate probabilities to simplified and
        // traditional glyphs. Merge them before CTC collapses repeats.
        let mut groups = HashMap::<&str, Vec<usize>>::new();
        for (i, key) in alphabet.iter().enumerate().skip(1) {
            groups.entry(key).or_default().push(i);
        }
        let aliases = groups.into_values().filter(|g| g.len() > 1).collect();
        Some(Self {
            keys: alphabet,
            aliases,
            catalog,
            species,
            text: String::new(),
            confirmed: None,
            conflict: false,
        })
    }

    pub fn reset(&mut self) {
        for fish in &mut self.species {
            fish.votes = 0;
        }
        self.confirmed = None;
        self.conflict = false;
    }

    pub fn result(&self) -> Option<&CStr> {
        if self.conflict {
            return None;
        }
        Some(&self.species[self.confirmed?].name)
    }

    /// Live capture may finish early after three agreeing frames. Even
    /// one other species keeps the full sampling window open.
    pub fn settled(&self) -> Option<&CStr> {
        let index = self.confirmed?;
        if self.species[index].votes < 3
            || self
                .species
                .iter()
                .enumerate()
                .any(|(i, fish)| i != index && fish.votes > 0)
        {
            return None;
        }
        self.result()
    }

    pub fn classes(&self) -> usize {
        self.keys.len()
    }

    /// One complete frame contributes at most one vote. Stop on a second
    /// distinct confirmation, even when the first species has more votes.
    pub fn vote(&mut self, scores: &[f32], crop_width: usize) -> bool {
        if let Some(index) = self.decode(scores, crop_width) {
            let fish = &mut self.species[index];
            fish.votes = (fish.votes + 1).min(3);
            if fish.votes == 2 && self.confirmed.replace(index).is_some() {
                self.conflict = true;
            }
        }
        self.conflict
    }

    fn decode(&mut self, scores: &[f32], crop_width: usize) -> Option<usize> {
        self.text.clear();
        let mut previous = 0;
        let mut count = 0usize;
        let mut total = 0.0;
        for step in scores.chunks_exact(self.classes()) {
            let mut best = 0;
            for i in 1..step.len() {
                if step[i] > step[best] {
                    best = i;
                }
            }
            let mut confidence = step[best];
            for group in &self.aliases {
                let combined: f32 = group.iter().map(|&i| step[i]).sum();
                if combined > confidence || (combined == confidence && group[0] < best) {
                    best = group[0];
                    confidence = combined;
                }
            }
            if best != 0 && best != previous {
                let glyph = &self.keys[best];
                // A weak optional space between English words is not a weak
                // letter. Keep it in the CTC text until we know the script.
                if glyph != " " {
                    if confidence < 0.6 {
                        return None;
                    }
                    total += confidence;
                    count += 1;
                }
                self.text.push_str(glyph);
            }
            previous = best;
        }
        if count == 0 || total < 0.8 * count as f32 {
            return None;
        }
        // A dropped word or glyph can turn a longer name into a valid species.
        let width = crop_width.saturating_sub(2 * PADDING);
        if self.text.is_ascii() {
            if !fold_english(&mut self.text)
                || !(5 * self.text.len()..=14 * self.text.len()).contains(&width)
            {
                return None;
            }
        } else if (count * 16).abs_diff(width) > 7 {
            return None;
        }
        self.catalog.get(&self.text).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resized_names_replicate_edges_and_round_in_two_dimensions() {
        let mut input = vec![0xff000000; 24 * 2];
        input[0] = 0xff0040ff;
        input[1] = 0xffff0000;
        let mut out = vec![0.; 48 * 4 * 3];
        assert!(line_input(&input, &mut out));
        let bytes: Vec<_> = out
            .iter()
            .map(|v| ((v + 1.) * 127.5).round() as u8)
            .collect();
        assert_eq!(&bytes[..8], &[255, 191, 64, 0, 191, 143, 48, 0]);
        assert_eq!(&bytes[192..196], &[64, 48, 16, 0]);
        assert_eq!(&bytes[384..388], &[0, 64, 191, 255]);
        assert!(!line_input(&input[1..], &mut out));
        assert!(!line_input(&input, &mut out[1..]));
    }

    #[test]
    fn wide_crop_keeps_words_together_and_excludes_badge_and_background() {
        let mut band = [0; WIDE_BAND_LEN];
        for x in (24..57)
            .chain(71..129)
            .chain(136..218)
            .chain(226..281)
            .chain(326..390)
        {
            band[x] = 0xffffff;
            band[x + TOAST_WIDTH] = 0xffffff;
        }
        assert_eq!(bounds(&band), Some([66, 40, 286, 64]));
    }

    #[test]
    fn bridges_five_columns_skips_noise_and_rejects_clipping() {
        let mut band = vec![0; BAND_LEN];
        for x in (10..40).chain(46..55).chain(60..70).chain(200..223) {
            band[x] = 0xffffff;
            band[x + 240] = 0xababab;
        }
        assert_eq!(bounds(&band), Some([41, 40, 75, 64]));
        band[223] = 0xffffff;
        band[463] = 0xaaaaaa;
        assert_eq!(bounds(&band), Some([41, 40, 75, 64]));
        band[463] = 0xffffff;
        assert_eq!(bounds(&band), Some([195, 40, 229, 64]));
        band[224..236].fill(0xffffff);
        band[464..476].fill(0xffffff);
        assert_eq!(bounds(&band), None);
        band.fill(0);
        band[..30].fill(0xffffff);
        band[240..270].fill(0xffffff);
        assert_eq!(bounds(&band), None);
    }

    fn reader() -> Reader {
        Reader::new("紅魚\r\n红鱼\r\n魚魚\n", "紅\n鱼\n").unwrap()
    }

    #[test]
    fn ctc_keeps_first_max_and_checks_only_emitted_scores() {
        let mut reader = reader();
        let mut scores = [0., 0.6, 0.6, 0., 0., 0.1, 0., 0., 0., 0., 1., 0.];
        for width in [35, 49] {
            assert_eq!(reader.decode(&scores, width), Some(1));
        }
        for width in [34, 50] {
            assert_eq!(reader.decode(&scores, width), None);
        }
        scores[1] = 0.79;
        scores[10] = 0.8;
        assert_eq!(reader.decode(&scores, 42), None);
        let mut long = Reader::new("红鱼红", "红\n鱼").unwrap();
        scores = [0., 1., 0., 0., 0., 0., 0.59, 0., 0., 1., 0., 0.];
        assert_eq!(long.decode(&scores, 58), None);
        scores[6] = 0.6;
        assert_eq!(long.decode(&scores, 58), Some(0));
    }

    #[test]
    fn split_anchovy_probabilities_count_once_per_frame() {
        let mut r = Reader::new("鳀鱼", "鳀\n鯷\n鱼\n魚\n鲲").unwrap();
        let mut scores = [
            0., 0.46, 0.28, 0., 0., 0.10, 0., 0., 0.25, 0.52, 0., 0., 0., 0., 0., 0., 0., 0.95,
            0.05, 0., 0.,
        ];
        assert!(!r.vote(&scores, 40));
        assert!(r.result().is_none());
        scores[1] = 0.15;
        assert!(!r.vote(&scores, 40));
        assert!(r.result().is_none());
        scores[1] = 0.53;
        assert!(!r.vote(&scores, 40));
        assert_eq!(r.result().unwrap().to_str().unwrap(), "鳀鱼");
    }

    #[test]
    fn english_votes_require_a_complete_name_and_share_the_canonical_species() {
        let mut reader = Reader::new("鲑鱼\tbay salmon", "B\na\ny\nS\nl\nm\no\nn").unwrap();
        let scores = |ids: &[usize]| {
            let mut row = vec![0.; 10 * ids.len()];
            for (t, &id) in ids.iter().enumerate() {
                row[t * 10 + id] = 1.;
            }
            row
        };
        let mut name = scores(&[1, 2, 3, 9, 4, 2, 5, 6, 7, 8]);
        // Observed in "Golden Threadfin Bream" on Android.
        name[3 * 10 + 9] = 0.56;
        name[3 * 10] = 0.44;
        let mut weak_letter = name.clone();
        weak_letter[1] = 0.56;
        weak_letter[0] = 0.44;
        let partial = scores(&[4, 2, 5, 6, 7, 8]);
        for _ in 0..2 {
            reader.vote(&partial, 72);
            reader.vote(&weak_letter, 108);
            reader.vote(&name, 175);
        }
        reader.vote(&name, 108);
        assert!(reader.result().is_none());
        reader.vote(&scores(&[1, 2, 3, 4, 2, 5, 6, 7, 8]), 108);
        assert_eq!(reader.result().unwrap().to_str().unwrap(), "鲑鱼");
    }

    #[test]
    fn blank_separates_repeats_and_conflicting_confirmations_cancel() {
        let mut reader = reader();
        let red = [0., 1., 0., 0., 0., 0., 1., 0.];
        let pair = [0., 0., 1., 0., 1., 0., 0., 0., 0., 0., 1., 0.];
        assert!(!reader.vote(&red, 42));
        assert!(reader.result().is_none());
        assert!(!reader.vote(&red, 42));
        assert!(reader.result().is_some());
        assert!(reader.settled().is_none());
        assert!(!reader.vote(&red, 42));
        assert_eq!(reader.settled().unwrap().to_str().unwrap(), "红鱼");
        assert!(!reader.vote(&pair, 42));
        assert!(reader.settled().is_none());
        assert_eq!(reader.result().unwrap().to_str().unwrap(), "红鱼");
        assert!(reader.vote(&pair, 42));
        assert!(reader.result().is_none());
        reader.reset();
        assert!(!reader.vote(&pair, 42));
        assert!(reader.result().is_none());
        assert!(!reader.vote(&pair, 42));
        assert_eq!(reader.result().unwrap().to_str().unwrap(), "魚魚");
        assert!(reader.settled().is_none());
        assert!(!reader.vote(&pair, 42));
        assert_eq!(reader.settled().unwrap().to_str().unwrap(), "魚魚");
    }
}

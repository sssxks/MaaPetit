//! Read text from known regions, accepting only complete catalog names.
//! A crop contains a single line, even when the title wraps in the panel.
use super::FoodView;
use crate::TextLine;
use std::collections::HashMap;

pub trait LineReader {
    fn read(&mut self, line: TextLine<'_>, threshold: f32) -> Option<String>;
}

pub struct RecipeNames(HashMap<String, String>);

fn key(label: &str) -> String {
    label
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

impl RecipeNames {
    pub fn parse(tsv: &str) -> Option<Self> {
        let mut names = HashMap::new();
        for row in tsv.lines() {
            let mut fields = row.split('\t');
            let id = fields.next().filter(|s| !s.is_empty())?;
            for alias in fields.filter(|s| !s.is_empty()) {
                let name = key(alias);
                if name.is_empty() {
                    return None;
                }
                let entry = names.entry(name).or_insert_with(|| id.to_owned());
                // An ambiguous translation is not a stable stack identity.
                if entry != id {
                    entry.clear();
                }
            }
        }
        (!names.is_empty()).then_some(Self(names))
    }

    pub fn lookup(&self, name: &str) -> Option<&str> {
        self.0
            .get(&key(name))
            .filter(|id| !id.is_empty())
            .map(String::as_str)
    }
}

pub fn dish_stamina(text: &str) -> Option<u32> {
    let s: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let lower = s.to_ascii_lowercase();
    let digits = if let Some((_, amount)) = lower.split_once("strength") {
        amount
            .trim_start_matches(['+', '＋'])
            .chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
    } else {
        let amount = ["力气", "力氣", "体力", "體力"]
            .iter()
            .find_map(|unit| lower.split_once(unit).map(|t| t.0))?;
        amount[amount.trim_end_matches(|c: char| c.is_ascii_digit()).len()..].to_owned()
    };
    digits.parse().ok()
}

fn number(text: &str) -> Option<u32> {
    let s = text.trim();
    if s.starts_with('0') || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

impl FoodView<'_> {
    fn label(self, reader: &mut dyn LineReader, rect: [usize; 4]) -> Option<String> {
        reader.read(self.line(rect)?, 0.62)
    }

    pub fn sale_screen(self, reader: &mut dyn LineReader) -> bool {
        self.shop()
            && self.label(reader, [45, 21, 218, 55]).is_some_and(|s| {
                matches!(key(&s).as_str(), "glennsgoods" | "格连商店" | "格連商店")
            })
            && self
                .label(reader, [77, 503, 172, 546])
                .is_some_and(|s| matches!(key(&s).as_str(), "buy" | "买东西" | "買東西"))
    }

    pub fn clear_list(self, reader: &mut dyn LineReader) -> bool {
        self.empty()
            && [[737, 508, 854, 529], [698, 507, 850, 545]]
                .into_iter()
                .any(|rect| {
                    self.label(reader, rect).is_some_and(|s| {
                        matches!(
                            key(&s).as_str(),
                            "selectitems" | "选择出售物品" | "選擇出售物品"
                        )
                    })
                })
    }

    pub fn account(self, reader: &mut dyn LineReader) -> Option<String> {
        let s = self.label(reader, [1145, 556, 1280, 576])?;
        let folded = key(&s);
        let id = folded.strip_prefix("uid")?;
        (id.len() == 9 && id.bytes().all(|b| b.is_ascii_digit())).then(|| id.to_owned())
    }

    pub fn food_label(self, reader: &mut dyn LineReader) -> bool {
        self.filter()
            && self.label(reader, [903, 414, 1052, 438]).is_some_and(|s| {
                matches!(key(&s).as_str(), "food" | "食物" | "食品" | "料理" | "美食")
            })
    }

    pub fn title(self, reader: &mut dyn LineReader) -> Option<String> {
        let title = if self.wraps() {
            let mut first = self.label(reader, [650, 145, 908, 165])?;
            first.push_str(&self.label(reader, [650, 164, 908, 181])?);
            first
        } else {
            self.label(reader, [646, 145, 910, 180])?
        };
        title.chars().any(char::is_alphabetic).then_some(title)
    }

    pub fn strength(self, reader: &mut dyn LineReader) -> Option<u32> {
        [[707, 218, 843, 240], [703, 228, 845, 252]]
            .into_iter()
            .find_map(|rect| {
                dish_stamina(&self.label(reader, rect)?).filter(|n| *n > 0 && *n <= 1000)
            })
    }

    pub fn bill(self, reader: &mut dyn LineReader) -> Option<(usize, u64)> {
        // The number follows the slider along its arc after adjusting
        // individual servings. Locate its gold bubble, excluding the track.
        let mut bubbles = self
            .blobs([680, 349, 882, 410], |[r, g, b]| {
                r > 203 && (128..205).contains(&g) && b < 95
            })
            .into_iter()
            // A slider near minimum can detach its round knob from the
            // gold track. It is the same size as the quantity badge but
            // always below the badge's lowest position on the arc.
            .filter(|b| b.y < 378 && (27..=36).contains(&b.width) && (23..=33).contains(&b.height));
        let bubble = bubbles.next()?;
        if bubbles.next().is_some() {
            return None;
        }
        let x = bubble.x + bubble.width / 2;
        let y = bubble.y;
        let count = [27, 25].into_iter().find_map(|bottom| {
            number(&reader.read(self.line([x - 11, y - 1, x + 12, y + bottom])?, 0.83)?)
        })?;
        // The subtotal badge follows the same horizontal arc.
        // A single digit is far enough from the coin to be read in a
        // tighter crop. Do not use this fallback for a multi-digit bill.
        let mut subtotal =
            |left| number(&reader.read(self.line([left, y - 30, x + 36, y - 6])?, 0.83)?);
        let total = subtotal(x - 40).or_else(|| subtotal(x - 19).filter(|&value| value < 10))?;
        (count <= 99).then_some((count as usize, u64::from(total)))
    }
}

pub fn unit_price(crop: TextLine<'_>, reader: &mut dyn LineReader) -> Option<u32> {
    number(&reader.read(crop, 0.83)?)
}

impl super::Serving {
    pub fn unit_price(&self, view: FoodView<'_>, reader: &mut dyn LineReader) -> Option<u32> {
        unit_price(self.price(view)?, reader)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn full_labels_and_colliding_aliases() {
        let names = RecipeNames::parse("a\t鱼汤\tFish Soup\tBroth\nb\tBroth\tStew").unwrap();
        assert_eq!(names.lookup("FishSoup"), Some("a"));
        assert_eq!(names.lookup("Soup"), None);
        assert_eq!(names.lookup("BROTH"), None);
    }

    #[test]
    fn a_detached_slider_knob_is_not_a_second_quantity_badge() {
        struct Bill(std::array::IntoIter<&'static str, 2>);
        impl LineReader for Bill {
            fn read(&mut self, _: TextLine<'_>, _: f32) -> Option<String> {
                self.0.next().map(str::to_owned)
            }
        }
        let mut pixels = vec![0; 1280 * 576];
        for (x, y, width, height) in [(696, 353, 33, 29), (699, 385, 27, 25)] {
            for row in y..y + height {
                let start = row * 1280 + x;
                pixels[start..start + width].fill(0xffe4ab26);
            }
        }
        let view = FoodView::new(&pixels).unwrap();
        let mut reader = Bill(["3", "12"].into_iter());
        assert_eq!(view.bill(&mut reader), Some((3, 12)));
    }

    #[test]
    fn numbers_are_not_repaired() {
        assert_eq!(number(" 10400 "), Some(10400));
        assert_eq!(number("0400"), None);
        assert_eq!(number("4OO"), None);
        assert_eq!(dish_stamina("Strength +180"), Some(180));
        assert_eq!(dish_stamina("恢复 30 体力"), Some(30));
    }
}

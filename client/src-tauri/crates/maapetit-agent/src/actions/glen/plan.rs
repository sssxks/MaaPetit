//! Compile the daily ledger into species quotas. A draft never consumes quota.
use super::super::zh;

use serde::Deserialize;
use serde_json::Value;
use std::{collections::HashMap, sync::LazyLock};
use unicode_normalization::UnicodeNormalization;

type Species = &'static str;
type Counts = HashMap<Species, u32>;

// Each row starts with the canonical ledger name, followed by its exact UI
// names and observed OCR aliases. Do not guess clipped names at point of sale.
fn species(text: &str) -> Option<Species> {
    static FISH: LazyLock<HashMap<Species, Species>> = LazyLock::new(|| {
        let mut map = HashMap::new();
        for row in include_str!("species.txt").lines() {
            let name = row.split('|').next().unwrap();
            for word in row.split('|') {
                map.insert(word, name);
            }
        }
        map
    });
    if let Some(&name) = FISH.get(text.trim()) {
        return Some(name);
    }
    let folded = zh::normalize(&text.nfkc().collect::<String>());
    let key = if folded.is_ascii() {
        folded
            .to_ascii_lowercase()
            .replace('\'', "")
            .split(|c: char| !c.is_ascii_alphabetic())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        folded.split_whitespace().collect()
    };
    FISH.get(key.as_str()).copied()
}

fn add(counts: &mut Counts, map: &Value) {
    for (name, value) in map.as_object().into_iter().flatten() {
        let Some(name) = species(name) else {
            continue;
        };
        let Some(count) = value
            .as_u64()
            .or_else(|| value.as_str()?.trim().parse().ok())
            .and_then(|v| u32::try_from(v).ok())
        else {
            continue;
        };
        let old = counts.entry(name).or_default();
        *old = old.saturating_add(count);
    }
}

fn ordinary(day: &Value) -> Counts {
    let mut total = Counts::new();
    let mut daily = Counts::new();
    let mut sessions = Counts::new();
    add(&mut total, &day["fish"]);
    add(&mut daily, &day["radiant_fish"]);
    for session in day["sessions"].as_array().into_iter().flatten() {
        add(&mut sessions, &session["radiant_fish"]);
    }
    // V1 stores overlapping breakdowns with occasional omissions.
    total.retain(|name, count| {
        let radiant = daily
            .get(name)
            .max(sessions.get(name))
            .copied()
            .unwrap_or_default();
        *count = count.saturating_sub(radiant);
        *count > 0
    });
    total
}

#[derive(Default, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Mode {
    #[default]
    TodayQuota,
    Unlimited,
    AllSpecies,
}

#[derive(Deserialize)]
#[serde(default)]
pub(super) struct Config {
    quota_mode: Mode,
    #[serde(deserialize_with = "read_reserve")]
    reserve_count: u32,
    pub exclude_undonated: bool,
    exclude_radiant: bool,
}

fn read_reserve<'de, D: serde::Deserializer<'de>>(input: D) -> Result<u32, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Count {
        Number(u32),
        Text(String),
    }
    match Count::deserialize(input)? {
        Count::Number(n) => Ok(n),
        Count::Text(s) => s.trim().parse().map_err(serde::de::Error::custom),
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            quota_mode: Mode::TodayQuota,
            reserve_count: 1,
            exclude_undonated: true,
            exclude_radiant: true,
        }
    }
}
impl Config {
    pub fn requires_ledger(&self) -> bool {
        self.quota_mode != Mode::AllSpecies
    }
    pub fn reserve(&self) -> u32 {
        self.reserve_count.max(u32::from(!self.requires_ledger()))
    }
}

pub(super) struct Detail {
    pub name: String,
    pub category: String,
    pub stars: u8,
    pub quantity: u32,
    pub undonated: bool,
    pub radiant: bool,
}

impl Detail {
    pub fn aquatic(&self) -> bool {
        let text = &self.category;
        !["非水生", "non-aquatic", "nonaquatic"]
            .iter()
            .any(|s| text.contains(s))
            && ["水生", "aquatic"].iter().any(|s| text.contains(s))
    }
}

pub(super) struct Selection {
    pub species: Species,
    pub stars: u8,
    pub stock: u32,
    pub qty: u32,
}

pub(super) struct Plan {
    pub config: Config,
    remaining: Counts,
    pub total: u32,
    pub slots: u32,
}
impl Plan {
    pub fn new(config: Config, day: &Value) -> Self {
        Self {
            config,
            remaining: ordinary(day),
            total: 0,
            slots: 0,
        }
    }
    pub fn pending(&self) -> bool {
        !self.config.requires_ledger() || !self.remaining.is_empty()
    }
    pub fn draft(&self, detail: &Detail, tile: Option<u32>) -> Option<Selection> {
        let stock = detail.quantity;
        if !detail.aquatic()
            || !(1..=3).contains(&detail.stars)
            || tile.is_some_and(|count| count != stock)
            || (self.config.exclude_undonated && detail.undonated)
            || (self.config.exclude_radiant && detail.radiant)
        {
            return None;
        }
        let species = species(&detail.name)?;
        let surplus = stock.checked_sub(self.config.reserve())?;
        let qty = match self.config.quota_mode {
            Mode::AllSpecies => surplus,
            Mode::Unlimited => {
                self.remaining.get(species)?;
                surplus
            }
            Mode::TodayQuota => surplus.min(*self.remaining.get(species)?),
        };
        (qty > 0).then_some(Selection {
            species,
            stars: detail.stars,
            stock,
            qty,
        })
    }
    pub fn commit(&mut self, selected: Selection) {
        self.total += selected.qty;
        self.slots += 1;
        if self.config.quota_mode == Mode::TodayQuota {
            if let Some(rem) = self.remaining.get_mut(selected.species) {
                *rem -= selected.qty;
                if *rem == 0 {
                    self.remaining.remove(selected.species);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn fish() -> Detail {
        Detail {
            name: "彩虹鱊".into(),
            category: "水生生物".into(),
            stars: 1,
            quantity: 7,
            radiant: false,
            undonated: false,
        }
    }
    #[test]
    fn aliases_and_overlapping_radiants_are_deducted_once_across_stars() {
        let mut plan = Plan::new(
            Config::default(),
            &json!({
                "fish":{"rainbow shiner":9,"彩虹鱊":"2","未知鱼":4},"radiant_fish":{"彩虹鱥":2},
                "sessions":[{"radiant_fish":{"彩虹鱊":2}},{"radiant_fish":{"rainbow shiner":1}}]
            }),
        );
        let draft = plan.draft(&fish(), None).unwrap();
        assert_eq!(draft.qty, 6);
        assert!(plan.draft(&fish(), Some(8)).is_none());
        plan.commit(draft);
        let second = plan.draft(&Detail { stars: 2, ..fish() }, Some(7)).unwrap();
        assert_eq!(second.qty, 2);
        plan.commit(second);
        assert!(!plan.pending());
    }
    #[test]
    fn per_slot_reserve_and_protections() {
        let plan = Plan::new(
            Config {
                quota_mode: Mode::AllSpecies,
                reserve_count: 0,
                ..Config::default()
            },
            &Value::Null,
        );
        assert_eq!(plan.draft(&fish(), None).unwrap().qty, 6);
        for observation in [
            Detail {
                quantity: 1,
                ..fish()
            },
            Detail {
                category: "昆虫".into(),
                ..fish()
            },
            Detail {
                undonated: true,
                ..fish()
            },
            Detail {
                radiant: true,
                ..fish()
            },
            Detail { stars: 4, ..fish() },
            Detail {
                name: "未知鱼".into(),
                ..fish()
            },
        ] {
            assert!(plan.draft(&observation, None).is_none());
        }
    }
    #[test]
    fn use_only_this_accounts_ordinary_catches_from_the_native_journal() {
        use maapetit_account::{
            build_fishing_stats_readonly_in_root, Catch, CatchKind, CatchSession, SessionEnd,
        };
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let owner = "CN:101";
        let mut day = Value::Null;
        for key in ["default", owner] {
            let mut session =
                CatchSession::start(root, key, CatchKind::Fishing, "assist", "test", 1).unwrap();
            for name in ["彩虹鱥", "彩虹鱊"] {
                session
                    .record(Catch {
                        name: Some(name.into()),
                        ..Catch::default()
                    })
                    .unwrap();
            }
            if key == owner {
                session.upgrade("彩虹鱊", true, false).unwrap();
            }
            session.finish(SessionEnd::Completed, "").unwrap();
            day = session.take_commits()[0]["data"]["day_key"].clone();
        }
        let stats = build_fishing_stats_readonly_in_root(root, owner).unwrap();
        let plan = Plan::new(
            Config::default(),
            &stats["stats"]["days"][day.as_str().unwrap()],
        );
        assert_eq!(plan.draft(&fish(), None).unwrap().qty, 1);
    }
    #[test]
    fn unlimited_still_requires_ordinary_catch() {
        let plan = Plan::new(
            Config {
                quota_mode: Mode::Unlimited,
                ..Config::default()
            },
            &json!({"fish":{"彩虹鱥":1}}),
        );
        assert_eq!(plan.draft(&fish(), None).unwrap().qty, 6);
        assert!(plan
            .draft(
                &Detail {
                    name: "花鮨".into(),
                    ..fish()
                },
                None
            )
            .is_none());
    }
    #[test]
    fn option_accepts_typed_and_text_reserves_without_weakening_protection() {
        for v in [json!("3"), json!(3)] {
            let config: Config = serde_json::from_value(json!({"reserve_count":v})).unwrap();
            assert_eq!(config.reserve(), 3);
        }
        assert!(serde_json::from_value::<Config>(json!({"reserve_count":"-1"})).is_err());
    }
}

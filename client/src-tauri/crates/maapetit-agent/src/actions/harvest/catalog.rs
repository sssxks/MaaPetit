//! Desktop and mobile catches share the handbook's canonical ledger names.
use super::{CatchKind, Event, Rarity};
use maapetit_account::Catch;
use petit_task::{
    compact_creature_name as compact, CreatureCatalog as Catalog, CreatureKind as Kind,
    DesktopHarvest as Desktop, FishRarity, HarvestObservation as Observation,
};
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

fn event(
    Observation {
        species,
        radiant,
        is_new,
    }: Observation<'_>,
) -> Event {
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

fn recognizer() -> Desktop<'static> {
    Desktop {
        catalog: &BOOK,
        materials: &MATERIALS,
    }
}

pub(super) fn toast(line: &str, badge: Option<Rarity>) -> Option<Event> {
    let tier = badge.map(|b| match b {
        Rarity::Gold => FishRarity::Gold,
        Rarity::Purple => FishRarity::Purple,
        Rarity::Normal => FishRarity::Normal,
    });
    let text = super::super::zh::normalize(line.trim());
    recognizer().toast(&text, tier).map(event)
}

pub(super) fn dialogue(raw: &str) -> Option<Event> {
    recognizer()
        .dialogue(raw, &super::super::zh::normalize(raw))
        .map(event)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_species_round_trip_and_english_aliases_keep_their_category() {
        for e in petit_task::handbook() {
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

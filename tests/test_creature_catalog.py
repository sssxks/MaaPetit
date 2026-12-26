"""Data boundaries and matching priorities shared by harvest and the album."""

import json
from pathlib import Path

from maapetit.agent import creature_catalog as catalog


def test_material_roots_are_isolated_and_missing_data_only_seeds_fish(tmp_path: Path):
    empty = tmp_path / "empty"
    fish = catalog._load_catalog(empty)
    assert {e.kind for e in fish.values()} == {"fish"}
    assert "云果的草鱼" in fish
    assert "草莓蟹" not in fish

    data = tmp_path / "resource" / "data"
    data.mkdir(parents=True)
    prices = data / "material_prices.json"
    rows = [
        None,
        {"category": "coastal", "name": " 草莓蟹 ", "quality": "2"},
        {"category": "aquatic", "name": "青鱼", "quality": 3},
        {"category": "aquatic", "name": "鳕鱼", "quality": 3},
        {"category": "terrestrial", "name": "小虫", "quality": []},
        {"category": "crop", "name": "新蔬菜"},
        {"category": "crop", "name": "九孔"},
    ]
    prices.write_text(json.dumps(rows), encoding="utf-8-sig")
    local = catalog._load_catalog(tmp_path)
    assert local["草莓蟹"] == catalog.CreatureEntry("草莓蟹", "shore", "purple")
    assert local["青鱼"].rarity == "gold"
    assert local["鳕鱼"].rarity == "purple"
    assert local["小虫"].rarity == "normal"
    assert catalog.is_known_non_creature_name("新蔬菜", root=tmp_path)
    assert not catalog.is_known_non_creature_name("新蔬菜", root=empty)
    assert "九孔" not in catalog.known_non_creature_names(tmp_path)
    prices.write_text("{", encoding="utf-8")
    assert catalog._load_catalog(tmp_path) == fish


def test_match_priorities_and_script_boundaries():
    text = "剛抓到了海倫娜閃蝶，還有草魚。"
    assert catalog.match_known_creature_in_text(text) == catalog.lookup_creature("草鱼")
    assert catalog.match_known_creature_in_text(text, prefer_rightmost=False) == (
        catalog.lookup_creature("光明女神闪蝶")
    )
    assert catalog.match_known_creature_at_tail("釣到了雲果的草魚！”") == (
        catalog.lookup_creature("云果的草鱼")
    )
    assert catalog.match_known_creature_in_text("找到了九孔嗎") is None
    assert catalog.match_english_creature_in_text("my first ＳＴＲＡＷＢＥＲＲＹ-crab!") == (
        catalog.lookup_creature("草莓蟹")
    )
    assert catalog.match_english_creature_in_text("mantis shrimp", allowed_kinds={"insect"}) is None
    assert catalog.lookup_creature("Sheepshead Wrasse") == catalog.lookup_creature("黄金突额隆头鱼")

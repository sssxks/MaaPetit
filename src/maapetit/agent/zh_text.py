"""Zero-dependency Traditional-to-Simplified Chinese & zh-TW regional OCR normalization.

Registration-free module shared by `daily/runtime.py`, `fish_rarity.py`, `creature_catalog.py`,
`fishing_vision.py`, `ui_overlays.py`, `harvest_vision.py`, `stamina/vision.py`,
`network_recovery.py`, `recipe_survey.py`, `daily/ui.py`, `daily/catalog.py`,
`daily/exploration.py`, and action modules.

Design goals:
- Keep raw `OCRHit.text` intact for diagnostics, UIDs, English text, and custom player names.
- Normalize Traditional Chinese glyphs and verified official zh-TW regional terms (sourced from
  HoYoverse `zh-tw` announcements, `client/src/data/handbook/*.json`, and gameta.gg `zh-hant`
  game data) to MaaPetit's canonical Simplified Chinese keywords during text matching.
- Never alter canonical Simplified Chinese keywords or ASCII / English strings.
"""
from __future__ import annotations

import json
import re
from pathlib import Path

# Parallel Traditional -> Simplified character table (966 verified mappings,
# covering all `fish_rarity._TRAD_TO_SIMP` entries plus game UI, dialogue, handbook,
# recipe, crop, and system-modal vocabulary across zh-TW).
_terms = json.loads(Path(__file__).with_name("ocr_terms.json").read_text(encoding="utf-8"))
TRAD_TO_SIMP: dict[int, int] = str.maketrans(_terms["traditional"], _terms["simplified"])
ZH_UI_REGIONAL_ALIASES: dict[str, str] = {str(k): str(v) for k, v in _terms["ui"].items()}

_UI_ALIAS_RE = re.compile(
    "|".join(re.escape(k) for k in sorted(ZH_UI_REGIONAL_ALIASES, key=len, reverse=True))
)

# Official zh-TW -> zh-CN crop, ingredient, and cooking dish aliases (applied AFTER `to_simplified()`,
# cross-checked against `client/src/data/handbook/cookingDetails.json` and gameta.gg `zh-hant`).
ZH_RECIPE_AND_CROP_ALIASES: dict[str, str] = {
    # Crops & ingredients
    "马铃薯": "土豆",
    "凤梨": "菠萝",
    "高丽菜": "卷心菜",
    "小黄瓜": "黄瓜",
    "酪梨": "牛油果",
    "菇类": "蘑菇",
    # Dishes whose zh-TW localization differs beyond glyph simplification
    "三色果米制糕点": "三色果米糕",
    "乡村风味粥": "乡野粥",
    "云朵小饼乾": "云朵小饼干",
    "卡拉红酱炖肉": "卡拉红汁炖肉",
    "四季蔬果汤": "四时蔬果汤",
    "塔法果昔": "塔法果一杯",
    "奇迹盛宴大串烧": "奇迹盛宴大烤串",
    "奇迹盛宴串炸碗": "奇迹盛宴炸串碗",
    "家常什锦饮品": "家常什锦饮",
    "恰卡拉卡贝羹": "恰卡贝羹",
    "新春水饺": "新春饺子",
    "梦幻什锦饮品": "梦幻什锦饮",
    "梦幻冲击马铃薯派": "梦幻冲击土豆派",
    "梦幻流心凤梨塔": "梦幻流心菠萝挞",
    "梦幻番茄汤面": "梦幻番茄汤汁面",
    "梦幻草莓奶油蛋糕": "梦幻草莓奶蛋糕",
    "梦幻蒜蓉海鲜咖哩": "梦幻蒜蓉海鲜咖",
    "海岸风情串烧": "海岸风情烤串",
    "综合海鲜面": "海鲜大铺面",
    "炽汁多果串烧": "炽汁多果烤串",
    "珍稀什锦饮品": "珍稀什锦饮",
    "茄茄擂椒饭": "茄茄擂辣饭",
    "草莓奶油蛋糕": "草莓奶蛋糕",
    "凤梨烩饭": "菠萝烩饭",
    "蒜香流心奶油面包": "蒜香流心奶面包",
    "蔬山马铃薯泥": "蔬山土豆泥",
    "蔬食风烤鱼": "蔬风烤鱼",
    "蕈菇果蔬串烧": "蘑菇果蔬烤串",
    "露营简易烤鱼": "露营方便烤鱼",
    "香米制糕点": "香米糕",
}

_RECIPE_ALIAS_RE = re.compile(
    "|".join(re.escape(k) for k in sorted(ZH_RECIPE_AND_CROP_ALIASES, key=len, reverse=True))
)


def to_simplified(text: str) -> str:
    """Translate Traditional Chinese characters to Simplified Chinese (ASCII/English untouched)."""
    if not text or text.isascii():
        return text
    return text.translate(TRAD_TO_SIMP)


def normalize_zh_ocr(text: str) -> str:
    """Normalize Traditional Chinese glyphs and verified zh-TW UI terms to canonical Simplified."""
    if not text or text.isascii():
        return text
    simplified = text.translate(TRAD_TO_SIMP)
    return _UI_ALIAS_RE.sub(lambda m: ZH_UI_REGIONAL_ALIASES[m.group(0)], simplified)


def normalize_zh_recipe_name(text: str) -> str:
    """Normalize Traditional Chinese glyphs and official zh-TW dish/crop names to canonical Simplified."""
    if not text or text.isascii():
        return text
    simplified = text.translate(TRAD_TO_SIMP)
    direct = ZH_RECIPE_AND_CROP_ALIASES.get(simplified)
    if direct is not None:
        return direct
    return _RECIPE_ALIAS_RE.sub(lambda m: ZH_RECIPE_AND_CROP_ALIASES[m.group(0)], simplified)


def zh_text_matches(
    text: str,
    pattern: str,
    *,
    exact: bool = False,
    ignore_case: bool = False,
) -> bool:
    """Match OCR `text` against `pattern`, accepting both Simplified and Traditional Chinese."""
    if not text or not pattern:
        return False
    raw_text = text.casefold() if ignore_case else text
    raw_pat = pattern.casefold() if ignore_case else pattern
    if raw_text == raw_pat if exact else raw_pat in raw_text:
        return True
    if text.isascii() and pattern.isascii():
        return False
    norm_text = normalize_zh_ocr(raw_text)
    norm_pat = normalize_zh_ocr(raw_pat)
    return norm_text == norm_pat if exact else norm_pat in norm_text

"""Python OCR normalization and catalog views over the shared native fish rules."""

from __future__ import annotations

import re
import unicodedata

from maapetit import _native
from maapetit.agent.zh_text import TRAD_TO_SIMP as _TRAD_TO_SIMP

RARE_TIERS = ("gold", "purple")

_SPECIES = _native.fish_catalog()


def _names(tier: str | None) -> frozenset[str]:
    return frozenset(name for name, rarity, _ in _SPECIES if rarity == tier)


GOLD_FISH_NAMES = _names("gold")
PURPLE_FISH_NAMES = _names("purple")
NORMAL_FISH_NAMES = _names("normal")
EXTRA_FISH_NAMES = _names(None)
ACTIVE_FISH_NAMES = GOLD_FISH_NAMES | PURPLE_FISH_NAMES | NORMAL_FISH_NAMES
ALL_KNOWN_FISH_NAMES = ACTIVE_FISH_NAMES | EXTRA_FISH_NAMES
ENGLISH_FISH_ALIASES = dict(
    sorted((alias, name) for name, _, aliases in _SPECIES for alias in aliases if alias.isascii())
)
CHINESE_FISH_ALIASES = {
    alias: name for name, _, aliases in _SPECIES for alias in aliases if not alias.isascii()
}
FISH_SPECIES_CHARS = frozenset(_native.FISH_GLYPHS)


_ENGLISH_WORD_RE = re.compile(r"[^\W_]+")
_APOSTROPHE_TRANSLATION = str.maketrans("", "", "'’‘")


def normalize_english_ocr_text(text: str) -> str:
    """Fold case, whitespace and separators while keeping English word boundaries."""
    folded = unicodedata.normalize("NFKC", text).casefold().translate(_APOSTROPHE_TRANSLATION)
    return " ".join(m.group(0) for m in _ENGLISH_WORD_RE.finditer(folded))


def resolve_truncated_fish_name(
    fragment: str | None,
    *,
    observed_rarity: str | None = None,
) -> str | None:
    """Resolve an OCR-clipped toast fragment (e.g. `口鱼` -> `马口鱼`) if it uniquely matches the catalog."""
    simplified = str(fragment or "").strip().translate(_TRAD_TO_SIMP)
    return _native.clipped_fish(simplified, observed_rarity)


def normalize_fish_lookup_name(name: str | None) -> str:
    """Normalize a fish name for rarity lookup without altering stored display names."""
    cleaned = str(name or "").strip()
    if not cleaned:
        return ""
    if cleaned in ALL_KNOWN_FISH_NAMES:
        return cleaned
    english_name = ENGLISH_FISH_ALIASES.get(normalize_english_ocr_text(cleaned))
    if english_name:
        return english_name
    simplified = cleaned.translate(_TRAD_TO_SIMP)
    return CHINESE_FISH_ALIASES.get(simplified, simplified)


def lookup_species_rarity(name: str | None) -> str | None:
    """Return `"gold" | "purple" | "normal"` for a known fish species, or `None` if unknown."""
    return _native.fish_rarity(normalize_fish_lookup_name(name))


def resolve_fish_rarity(name: str | None, observed_rarity: str | None = None) -> str | None:
    """Resolve `"gold" | "purple"` rarity for a catch or species.

    Known species use their exact intrinsic game rarity so glare/toast-color noise never
    mislabels ordinary fish as purple/gold. Unknown or unidentified catches fall back to
    the runtime toast-badge rarity when it is `"gold"` or `"purple"`.
    """
    return _native.rare_catch(normalize_fish_lookup_name(name), observed_rarity)

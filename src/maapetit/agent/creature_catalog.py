"""Runtime material data and Python views of the shared creature catalog."""
from __future__ import annotations

from collections.abc import Collection, Iterator
from dataclasses import dataclass
import functools
from pathlib import Path
from typing import Literal

from maapetit import _native
from maapetit.agent.file_io import read_json
from maapetit.agent.fish_rarity import CHINESE_FISH_ALIASES, ENGLISH_FISH_ALIASES
from maapetit.agent.zh_text import (
    ZH_RECIPE_AND_CROP_ALIASES,
    normalize_zh_recipe_name,
    to_simplified,
)
from maapetit.paths import app_root

CreatureKind = Literal["fish", "shore", "insect"]
HarvestKind = Literal["shore", "insect"]

ALL_CREATURE_KINDS: tuple[CreatureKind, ...] = ("fish", "shore", "insect")
HARVEST_KINDS: tuple[HarvestKind, ...] = ("shore", "insect")

(
    TRAD_SHORE_INSECT_ALIASES,
    CHINESE_SHORE_INSECT_ALIASES,
    ENGLISH_SHORE_INSECT_ALIASES,
) = _native.CreatureCatalog.aliases()

ALL_ENGLISH_CREATURE_ALIASES: dict[str, str] = {
    **ENGLISH_FISH_ALIASES,
    **ENGLISH_SHORE_INSECT_ALIASES,
}


@dataclass(frozen=True)
class CreatureEntry:
    name: str
    kind: CreatureKind
    rarity: str


def _materials(base: Path) -> Iterator[tuple[str, str, object]]:
    raw = read_json(base / "resource" / "data" / "material_prices.json", default=None)
    items = raw.get("items") if isinstance(raw, dict) else raw
    if isinstance(items, list):
        for item in items:
            if isinstance(item, dict) and (name := str(item.get("name") or "").strip()):
                yield name, str(item.get("category") or ""), item.get("quality")


def _catalog(root: Path | None = None) -> _native.CreatureCatalog:
    rows = []
    for name, category, quality in _materials(Path(root) if root is not None else app_root()):
        if not _native.CreatureCatalog.is_creature_category(category):
            continue
        try:
            rank = int(quality) if isinstance(quality, (int, float, str)) else 0
        except (TypeError, ValueError):
            rank = 0
        rows.append((name, category, rank if 0 <= rank <= 255 else 0))
    return _native.CreatureCatalog(rows)


def _entries(catalog: _native.CreatureCatalog) -> dict[str, CreatureEntry]:
    return {name: CreatureEntry(name, kind, rarity) for name, kind, rarity in catalog.entries()}


def _load_catalog(root: Path | None = None) -> dict[str, CreatureEntry]:
    return _entries(_catalog(root))


_INDEX = _catalog()
_CATALOG = _entries(_INDEX)

SHORE_CREATURE_NAMES: frozenset[str] = frozenset(
    name for name, entry in _CATALOG.items() if entry.kind == "shore"
)
INSECT_CREATURE_NAMES: frozenset[str] = frozenset(
    name for name, entry in _CATALOG.items() if entry.kind == "insect"
)
FISH_CREATURE_NAMES: frozenset[str] = frozenset(
    name for name, entry in _CATALOG.items() if entry.kind == "fish"
)
ALL_KNOWN_CREATURE_NAMES: frozenset[str] = frozenset(_CATALOG.keys())

_CREATURE_NAME_EXCLUSIONS: frozenset[str] = frozenset(
    {
        *ALL_KNOWN_CREATURE_NAMES,
        *(to_simplified(name) for name in ALL_KNOWN_CREATURE_NAMES),
        *CHINESE_FISH_ALIASES.keys(),
        *(to_simplified(alias) for alias in CHINESE_FISH_ALIASES),
        *CHINESE_SHORE_INSECT_ALIASES.keys(),
        *(to_simplified(alias) for alias in CHINESE_SHORE_INSECT_ALIASES),
    }
)


@functools.lru_cache(maxsize=4)
def _load_non_creature_names(root: Path | None = None) -> frozenset[str]:
    """Lazily load and cache known non-creature item & recipe names from runtime data."""
    names: set[str] = set()
    base = Path(root) if root is not None else app_root()

    for name, category, _ in _materials(base):
        if not _native.CreatureCatalog.is_creature_category(category):
            names.add(name)
            names.add(to_simplified(name))

    recipes_path = base / "resource" / "data" / "cuisine_recipes.json"
    raw_recipes = read_json(recipes_path, default=None)
    if isinstance(raw_recipes, list):
        for recipe in raw_recipes:
            if not isinstance(recipe, dict):
                continue
            name = str(recipe.get("name") or "").strip()
            if name:
                names.add(name)
                names.add(to_simplified(name))

    for alias, canonical in ZH_RECIPE_AND_CROP_ALIASES.items():
        for candidate in (alias, canonical):
            cleaned = str(candidate or "").strip()
            if cleaned:
                names.add(cleaned)
                names.add(to_simplified(cleaned))

    names.difference_update(_CREATURE_NAME_EXCLUSIONS)
    return frozenset(names)


def known_non_creature_names(root: Path | None = None) -> frozenset[str]:
    """Return the cached set of known non-creature item and recipe names."""
    return _load_non_creature_names(root)


@functools.lru_cache(maxsize=1)
def _harvest_reader(index: _native.CreatureCatalog, names: frozenset[str]) -> _native.HarvestReader:
    return _native.HarvestReader(index, names, ZH_RECIPE_AND_CROP_ALIASES)


def harvest_reader() -> _native.HarvestReader:
    """Keep the reader tied to the current catalog and lazy runtime exclusions."""
    return _harvest_reader(_INDEX, known_non_creature_names())


def is_known_non_creature_name(
    name: str | None,
    *,
    root: Path | None = None,
) -> bool:
    """Return True if `name` matches a known non-creature crop, plant, flower, material, or dish."""
    raw = str(name or "").strip()
    if not raw:
        return False
    return lookup_creature(raw) is None and _is_material(raw, root)


def _is_material(raw: str, root: Path | None) -> bool:
    known = _load_non_creature_names(root)
    if raw in known:
        return True
    simplified = to_simplified(raw)
    if simplified in known:
        return True
    return normalize_zh_recipe_name(simplified) in known


def _kinds(allowed: Collection[CreatureKind] | None) -> tuple[str, ...] | None:
    return None if allowed is None else tuple(k for k in ALL_CREATURE_KINDS if k in allowed)


def _entry(key: str | None) -> CreatureEntry | None:
    return _CATALOG.get(key) if key else None


def normalize_creature_lookup_name(name: str | None) -> str:
    raw = str(name or "").strip()
    return _INDEX.lookup(raw) or raw


def lookup_creature(
    name: str | None,
    *,
    allowed_kinds: Collection[CreatureKind] | None = None,
) -> CreatureEntry | None:
    """Look up a creature in the catalog (fish / shore / insect)."""
    entry = _entry(_INDEX.lookup(str(name or "").strip()))
    return entry if entry and (allowed_kinds is None or entry.kind in allowed_kinds) else None


def resolve_creature_rarity(
    name: str | None,
    observed_rarity: str | None = None,
) -> str | None:
    """Resolve rarity (`gold` | `purple` | `normal`) from catalog or runtime toast color."""
    entry = lookup_creature(name)
    if entry is not None:
        return entry.rarity
    obs = str(observed_rarity or "").strip().lower()
    if obs in ("gold", "purple", "normal"):
        return obs
    return None


def resolve_truncated_creature_name(
    raw_name: str,
    *,
    observed_rarity: str | None = None,
    allowed_kinds: Collection[CreatureKind] | None = None,
) -> CreatureEntry | None:
    """Resolve an edge-clipped toast OCR fragment when it maps uniquely to one species."""
    raw = str(raw_name or "").strip()
    if entry := lookup_creature(raw):
        return entry if allowed_kinds is None or entry.kind in allowed_kinds else None
    if not raw or _is_material(raw, None):
        return None
    return _entry(_INDEX.clipped(raw, str(observed_rarity or ""), _kinds(allowed_kinds)))


def match_known_creature_at_tail(
    text: str,
    *,
    allowed_kinds: Collection[CreatureKind] | None = None,
) -> CreatureEntry | None:
    """Match an official creature name (or alias) anchored at the tail of `text`."""
    return _entry(_INDEX.tail(text, _kinds(allowed_kinds)))


def match_known_creature_in_text(
    text: str,
    *,
    prefer_rightmost: bool = True,
    allowed_kinds: Collection[CreatureKind] | None = None,
) -> CreatureEntry | None:
    """Match an official creature name inside `text` (rightmost & longest wins)."""
    return _entry(_INDEX.in_text(text or "", prefer_rightmost, _kinds(allowed_kinds)))


def match_english_creature_in_text(
    text: str,
    *,
    allowed_kinds: Collection[CreatureKind] | None = None,
) -> CreatureEntry | None:
    """Match an English creature name in OCR text (longest/rightmost match)."""
    return _entry(_INDEX.in_english(text or "", _kinds(allowed_kinds)))

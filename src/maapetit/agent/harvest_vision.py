"""Resident passive harvest vision (toast + catch-dialogue OCR) for 《星布谷地》(Petit Planet).

Registration-free module safe to import from `daily/exploration.py` and offline tests.

Reuses the proven left-side gain toast detector (`score_catch_toast_frame`,
`classify_catch_toast_rarity`) and bottom cream dialogue OCR crop from
`fishing_vision.py`, generalized across all 317 cataloged creatures
(`fish` / `shore` / `insect`).
"""
from __future__ import annotations

from collections.abc import Iterable, Sequence
from dataclasses import dataclass, field
from functools import lru_cache
from typing import Any, Protocol

import numpy as np

from maapetit import _native
from maapetit.agent.creature_catalog import CreatureKind, _INDEX, known_non_creature_names
from maapetit.agent.daily.runtime import OCRHit
from maapetit.agent.fishing_vision import (
    CATCH_TOAST_BOTTOM_BADGE_CY,
    CATCH_TOAST_MIN_OCR_SCORE,
    CATCH_TOAST_STACK_ROI,
    CATCH_TOAST_UPPER_BADGE_CY,
    DIALOGUE_CATCH_MIN_OCR_SCORE,
    DIALOGUE_TEXT_ROI,
    classify_catch_toast_rarity,
    is_friend_catch_toast,
    runtime_horizontal_scale,
    score_catch_toast_frame,
)
from maapetit.agent.game_view import hud_roi, ocr_roi, panel_roi, scale_bottom_anchored_roi
from maapetit.agent.img_types import Frame, MaskBool
from maapetit.agent.zh_text import ZH_RECIPE_AND_CROP_ALIASES

# Lightweight ROI slice for skipping duplicate OCR while a toast stays stationary.
_TOAST_SIG_X0 = 64
_TOAST_SIG_X1 = 320
_TOAST_SIG_Y0 = 326
_TOAST_SIG_Y1 = 454


class _HarvestOcrRuntime(Protocol):
    @property
    def capture_vertical_scale(self) -> float: ...

    def ocr(
        self,
        *,
        roi: Sequence[int] = ...,
        frame: Frame | None = None,
    ) -> Sequence[OCRHit]: ...


@dataclass(frozen=True)
class CreatureCatchObservation:
    """Single recognized creature gain (from toast or fallback catch dialogue)."""

    name: str
    kind: CreatureKind
    rarity: str
    is_radiant: bool = False
    is_new: bool = False
    source: str = "toast"
    # Shared only with the short-lived dialogue match, never serialized.
    origin: _RecentCatchRecord | None = field(default=None, compare=False, repr=False)


@dataclass(frozen=True)
class DialogueHarvestEvent:
    """Action derived from a settled catch/radiant dialogue bubble."""

    mode: str  # "upgrade" | "record"
    observation: CreatureCatchObservation


@dataclass
class _RecentCatchRecord:
    ts: float
    kind: CreatureKind
    name: str
    radiant_marked: bool = False
    new_marked: bool = False
    session_id: str | None = None
    day_key: str = ""
    account_key: str = field(default="", repr=False)


@lru_cache(maxsize=1)
def _reader_for(names: frozenset[str]) -> _native.HarvestReader:
    return _native.HarvestReader(_INDEX, names, ZH_RECIPE_AND_CROP_ALIASES)


def _reader() -> _native.HarvestReader:
    return _reader_for(known_non_creature_names())


def _hits(hits: Sequence[OCRHit]) -> list[_native._HarvestHit]:
    return [(str(hit.text or ""), float(hit.score), hit.box) for hit in hits]


def extract_creature_toast_rows(
    hits: Sequence[OCRHit],
    *,
    roi: tuple[int, int, int, int] = CATCH_TOAST_STACK_ROI,
    min_score: float = CATCH_TOAST_MIN_OCR_SCORE,
    bottom_rarity: str | None = None,
    upper_rarity: str | None = None,
    bottom_is_friend: bool = False,
    upper_is_friend: bool = False,
) -> tuple[list[CreatureCatchObservation], str, CreatureCatchObservation | None]:
    """Group `CATCH_TOAST_STACK_ROI` OCR hits into toast slots and resolve host-owned creatures.

    Filters out any toast slot attributed to a co-op friend (either by pixel layout via
    `bottom_is_friend` / `upper_is_friend`, or by an OCR friend-name sub-line inside the slot).
    Returns `(observations, bottom_raw_text, bottom_observation)`.
    """
    rows, raw, bottom = _reader().rows(
        _hits(hits), roi, min_score, ((upper_rarity, upper_is_friend), (bottom_rarity, bottom_is_friend))
    )
    return (
        [CreatureCatchObservation(*row) for row in rows],
        raw,
        CreatureCatchObservation(*bottom) if bottom else None,
    )


def extract_creature_dialogue_info(texts: Iterable[str]) -> CreatureCatchObservation | None:
    """Recognize a completed catch sentence from ordered dialogue fragments."""
    row = _reader().dialogue([str(text or "") for text in texts])
    return CreatureCatchObservation(*row, source="dialogue") if row else None


def _compute_toast_text_mask(
    frame: Frame,
    *,
    horizontal_scale: float = 1.0,
) -> MaskBool | None:
    """Compute a downsampled neutral-white glyph mask inside the left toast text strip.

    Insensitive to 3D world movement behind the translucent pill while catching any new,
    stacked, or swapped toast line in <0.05ms so stationary non-creature toasts skip OCR.
    On ultrawide the left-anchored toast is squeezed towards the screen edge, so the
    reference strip is mapped with `hud_roi` instead of being sampled at fixed x.
    """
    if frame.ndim != 3:
        return None
    x0, x1, y0, y1 = _TOAST_SIG_X0, _TOAST_SIG_X1, _TOAST_SIG_Y0, _TOAST_SIG_Y1
    if horizontal_scale < 0.999:
        x0, y0, w, h = hud_roi(
            (_TOAST_SIG_X0, _TOAST_SIG_Y0, _TOAST_SIG_X1 - _TOAST_SIG_X0, _TOAST_SIG_Y1 - _TOAST_SIG_Y0),
            horizontal_scale,
        )
        x1, y1 = x0 + w, y0 + h
    if frame.shape[0] < y1 or frame.shape[1] < x1:
        return None
    small = frame[y0:y1:2, x0:x1:2]
    packed = _native.HarvestWatcher.mask(small.tobytes(), small.shape[2])
    return np.frombuffer(packed, dtype=np.bool_).reshape(small.shape[:2])


class ResidentHarvestWatcher:
    """Bridge frame capture and mutable ledger records to the native watcher."""

    TOAST_RESET_GRACE = _native.HarvestWatcher.TOAST_RESET_GRACE
    BOTTOM_REEMIT_GUARD = _native.HarvestWatcher.BOTTOM_REEMIT_GUARD
    RECENT_CATCH_WINDOW = _native.HarvestWatcher.RECENT_CATCH_WINDOW
    FISH_SUPPRESS_WINDOW = _native.HarvestWatcher.FISH_SUPPRESS_WINDOW
    DIALOGUE_DEDUP_WINDOW = _native.HarvestWatcher.DIALOGUE_DEDUP_WINDOW

    def __init__(self) -> None:
        self._state = _native.HarvestWatcher()
        self._recent_catches: list[_RecentCatchRecord] = []

    def _record(self, row: _native._HarvestReading, now: float, source: str) -> CreatureCatchObservation:
        name, kind, _, radiant, is_new = row
        origin = _RecentCatchRecord(now, kind, name, radiant, is_new)
        self._recent_catches.append(origin)
        return CreatureCatchObservation(*row, source=source, origin=origin)

    def bind_session_account(self, session_id: str, account_key: str) -> None:
        for record in self._recent_catches:
            if record.session_id == session_id:
                record.account_key = account_key

    def suppress_fish(self, fish_name: str | None, now: float) -> None:
        """Suppress passive fish counting briefly after `Assist_Fishing` already recorded a catch."""
        self._state.begin(now, self._recent_catches)
        self._state.suppress_fish(fish_name, now)

    def reset_dialogue_sig(self) -> None:
        self._state.reset_dialogue_sig()

    def observe_toast(
        self,
        runtime: _HarvestOcrRuntime,
        frame: Frame,
        now: float,
    ) -> list[CreatureCatchObservation]:
        """Inspect one frame for newly arrived creature gain toasts.

        Runs a `<0.1ms` geometry gate before invoking OCR, and deduplicates persistent
        or stacked toasts while preserving rapid consecutive captures.
        """
        self._state.begin(now, self._recent_catches)
        h_scale = runtime_horizontal_scale(runtime)
        score = score_catch_toast_frame(frame, horizontal_scale=h_scale)
        if not self._state.visible_toast(score, now):
            return []

        bottom_rarity_raw, _ = classify_catch_toast_rarity(
            frame, center_y=CATCH_TOAST_BOTTOM_BADGE_CY, horizontal_scale=h_scale,
        )
        upper_rarity_raw, _ = classify_catch_toast_rarity(
            frame, center_y=CATCH_TOAST_UPPER_BADGE_CY, horizontal_scale=h_scale,
        )
        bottom_rarity = bottom_rarity_raw if bottom_rarity_raw in ("gold", "purple", "normal") else None
        upper_rarity = upper_rarity_raw if upper_rarity_raw in ("gold", "purple", "normal") else None
        bottom_is_friend = is_friend_catch_toast(
            frame, center_y=CATCH_TOAST_BOTTOM_BADGE_CY, horizontal_scale=h_scale,
        )
        upper_is_friend = is_friend_catch_toast(
            frame, center_y=CATCH_TOAST_UPPER_BADGE_CY, horizontal_scale=h_scale,
        )

        text_mask = _compute_toast_text_mask(frame, horizontal_scale=h_scale)
        flags = ((upper_rarity, upper_is_friend), (bottom_rarity, bottom_is_friend))
        mask = ((text_mask.shape[0], text_mask.shape[1]), text_mask.tobytes()) if text_mask is not None else None
        if not self._state.read_toast(flags, mask):
            return []

        stack_roi = hud_roi(CATCH_TOAST_STACK_ROI, h_scale)
        hits = ocr_roi(runtime.ocr, roi=CATCH_TOAST_STACK_ROI, frame=frame, anchor="hud")
        data = (_hits(hits), stack_roi, CATCH_TOAST_MIN_OCR_SCORE)
        return [self._record(row, now, "toast") for row in self._state.toast(_reader(), data, flags, now)]

    def observe_dialogue(
        self,
        runtime: _HarvestOcrRuntime,
        frame: Frame,
        now: float,
        *,
        dialogue_sig: Any = None,
        sig_changed: bool = True,
    ) -> DialogueHarvestEvent | None:
        """Inspect a settled cream dialogue bubble for radiant (`焕彩`) or first-time catch info.

        If the same creature was already logged via left-side toast within `RECENT_CATCH_WINDOW`,
        returns an `upgrade` event (annotating radiant/new without double-counting).
        Otherwise returns a fallback `record` event.
        """
        self._state.begin(now, self._recent_catches)
        signed = dialogue_sig is not None
        if not self._state.read_dialogue(signed, sig_changed):
            return None

        ref_roi = scale_bottom_anchored_roi(
            DIALOGUE_TEXT_ROI,
            runtime.capture_vertical_scale,
            pad_y=4,
        )
        h_scale = runtime_horizontal_scale(runtime)
        if h_scale < 0.999:
            # Centred cream bubble: squeeze towards the centre and pin the anchor so
            # `Runtime.ocr` searches exactly the mapped panel instead of a wider union.
            roi = panel_roi(ref_roi, h_scale)
            anchor = "world"
        else:
            roi = ref_roi
            anchor = "auto"
        hits = ocr_roi(runtime.ocr, roi=roi, frame=frame, anchor=anchor)
        data = (_hits(hits), roi, DIALOGUE_CATCH_MIN_OCR_SCORE)
        result = self._state.dialogue(_reader(), data, signed, now, self._recent_catches)
        if result is None:
            return None
        row, index = result
        if index is None:
            return DialogueHarvestEvent("record", self._record(row, now, "dialogue"))
        origin = self._recent_catches[index]
        return DialogueHarvestEvent("upgrade", CreatureCatchObservation(*row, source="dialogue", origin=origin))

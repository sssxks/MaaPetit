"""Resident passive harvest vision (toast + catch-dialogue OCR) for 《星布谷地》(Petit Planet).

Registration-free module safe to import from `daily/exploration.py` and offline tests.

Reuses the proven left-side gain toast detector (`score_catch_toast_frame`,
`classify_catch_toast_rarity`) and bottom cream dialogue OCR crop from
`fishing_vision.py`, generalized across all 317 cataloged creatures
(`fish` / `shore` / `insect`).
"""
from __future__ import annotations

from collections import Counter
from collections.abc import Iterable, Sequence
from dataclasses import dataclass, field, replace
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
    filter_catch_ocr_hits,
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
_TOAST_SIG_MIN_BRIGHT_PX = 12
_TOAST_SIG_MAX_XOR_RATIO = 0.10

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
    ch_min = np.min(small, axis=2)
    ch_max = np.max(small, axis=2)
    mask: MaskBool = np.asarray((ch_min >= 185) & ((ch_max - ch_min) <= 45), dtype=np.bool_)
    return mask


_ToastSignature = tuple[MaskBool, str | None, str | None, bool, bool]


def _is_same_toast_signature(
    prev: _ToastSignature | None,
    cur: _ToastSignature | None,
) -> bool:
    if prev is None or cur is None:
        return False
    prev_mask, prev_bottom_rarity, prev_upper_rarity, prev_bottom_friend, prev_upper_friend = prev
    cur_mask, cur_bottom_rarity, cur_upper_rarity, cur_bottom_friend, cur_upper_friend = cur
    if (
        prev_bottom_rarity != cur_bottom_rarity
        or prev_upper_rarity != cur_upper_rarity
        or prev_bottom_friend != cur_bottom_friend
        or prev_upper_friend != cur_upper_friend
    ):
        return False
    if prev_mask.shape != cur_mask.shape:
        return False
    union_px = int(np.count_nonzero(prev_mask | cur_mask))
    if union_px < _TOAST_SIG_MIN_BRIGHT_PX:
        return False
    xor_px = int(np.count_nonzero(prev_mask ^ cur_mask))
    return xor_px <= max(8, int(round(union_px * _TOAST_SIG_MAX_XOR_RATIO)))


class ResidentHarvestWatcher:
    """Stateful low-overhead passive watcher for resident fish / shore / insect gains."""

    TOAST_RESET_GRACE = 0.35
    BOTTOM_REEMIT_GUARD = 0.45
    RECENT_CATCH_WINDOW = 6.0
    FISH_SUPPRESS_WINDOW = 4.5
    DIALOGUE_DEDUP_WINDOW = 5.0

    def __init__(self) -> None:
        self._toast_absent_since: float | None = None
        self._prev_stack_counts: Counter[str] = Counter()
        self._prev_bottom_raw: str = ""
        self._last_emitted_at: dict[str, float] = {}
        self._recent_catches: list[_RecentCatchRecord] = []
        self._suppressed_fish: list[tuple[float, str | None]] = []
        self._last_dialogue_sig: Any = None
        self._ambiguous_dialogue: tuple[str, str] | None = None
        self._visible_dialogue: tuple[str, str, bool, bool] | None = None
        self._last_dialogue_event: tuple[float, str, bool, bool] | None = None
        self._last_toast_sig: _ToastSignature | None = None

    def bind_session_account(self, session_id: str, account_key: str) -> None:
        for record in self._recent_catches:
            if record.session_id == session_id:
                record.account_key = account_key

    def suppress_fish(self, fish_name: str | None, now: float) -> None:
        """Suppress passive fish counting briefly after `Assist_Fishing` already recorded a catch."""
        self._prune(now)
        self._suppressed_fish.append((now, str(fish_name or "").strip() or None))

    def _is_fish_suppressed(self, fish_name: str, now: float) -> bool:
        self._prune(now)
        for ts, suppressed_name in self._suppressed_fish:
            if (now - ts) <= self.FISH_SUPPRESS_WINDOW:
                if suppressed_name is None or suppressed_name == fish_name:
                    return True
        return False

    def _prune(self, now: float) -> None:
        self._recent_catches = [
            rec for rec in self._recent_catches if (now - rec.ts) <= self.RECENT_CATCH_WINDOW
        ]
        self._suppressed_fish = [
            item for item in self._suppressed_fish if (now - item[0]) <= self.FISH_SUPPRESS_WINDOW
        ]

    def reset_dialogue_sig(self) -> None:
        self._last_dialogue_sig = None
        self._ambiguous_dialogue = None
        self._visible_dialogue = None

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
        self._prune(now)
        h_scale = runtime_horizontal_scale(runtime)
        score = score_catch_toast_frame(frame, horizontal_scale=h_scale)
        if score <= 0.0:
            self._last_toast_sig = None
            if self._toast_absent_since is None:
                self._toast_absent_since = now
            elif (now - self._toast_absent_since) >= self.TOAST_RESET_GRACE:
                self._prev_stack_counts.clear()
                self._prev_bottom_raw = ""
            return []

        self._toast_absent_since = None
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
        cur_toast_sig: _ToastSignature | None = (
            (text_mask, bottom_rarity, upper_rarity, bottom_is_friend, upper_is_friend)
            if text_mask is not None
            else None
        )
        if _is_same_toast_signature(self._last_toast_sig, cur_toast_sig):
            return []
        self._last_toast_sig = cur_toast_sig

        stack_roi = hud_roi(CATCH_TOAST_STACK_ROI, h_scale)
        hits = ocr_roi(runtime.ocr, roi=CATCH_TOAST_STACK_ROI, frame=frame, anchor="hud")
        observations, bottom_raw, bottom_obs = extract_creature_toast_rows(
            hits,
            roi=stack_roi,
            min_score=CATCH_TOAST_MIN_OCR_SCORE,
            bottom_rarity=bottom_rarity,
            upper_rarity=upper_rarity,
            bottom_is_friend=bottom_is_friend,
            upper_is_friend=upper_is_friend,
        )

        current_counts: Counter[str] = Counter(obs.name for obs in observations)
        by_name: dict[str, CreatureCatchObservation] = {}
        for obs in observations:
            prev = by_name.get(obs.name)
            if prev is None or (obs.is_radiant and not prev.is_radiant):
                by_name[obs.name] = obs

        emitted: list[CreatureCatchObservation] = []
        emitted_names: set[str] = set()

        # 1. Emit count increases across the visible toast stack (covers fresh & rapid duplicate catches).
        for name, cur_qty in current_counts.items():
            delta = cur_qty - self._prev_stack_counts.get(name, 0)
            if delta > 0:
                obs = by_name[name]
                for _ in range(delta):
                    emitted.append(obs)
                emitted_names.add(name)

        # 2. Emit when the bottom slot visibly switched from a different text (e.g. non-creature item)
        #    back to a creature whose older copy just scrolled off the top of the stack.
        if (
            bottom_obs is not None
            and bottom_obs.name not in emitted_names
            and bottom_raw
            and self._prev_bottom_raw
            and bottom_raw != self._prev_bottom_raw
            and (now - self._last_emitted_at.get(bottom_obs.name, -1e9)) >= self.BOTTOM_REEMIT_GUARD
        ):
            emitted.append(bottom_obs)
            emitted_names.add(bottom_obs.name)

        self._prev_stack_counts = current_counts
        if bottom_raw:
            self._prev_bottom_raw = bottom_raw

        accepted: list[CreatureCatchObservation] = []
        for obs in emitted:
            if obs.kind == "fish" and self._is_fish_suppressed(obs.name, now):
                continue
            self._last_emitted_at[obs.name] = now
            self._recent_catches.append(
                _RecentCatchRecord(
                    ts=now,
                    kind=obs.kind,
                    name=obs.name,
                    radiant_marked=obs.is_radiant,
                    new_marked=obs.is_new,
                )
            )
            accepted.append(replace(obs, origin=self._recent_catches[-1]))
        return accepted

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
        self._prune(now)
        if dialogue_sig is not None and not sig_changed and self._last_dialogue_sig is not None:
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
        texts = filter_catch_ocr_hits(
            hits,
            roi=roi,
            min_score=DIALOGUE_CATCH_MIN_OCR_SCORE,
            single_line=False,
        )
        obs = extract_creature_dialogue_info(texts)
        if dialogue_sig is not None:
            self._last_dialogue_sig = dialogue_sig
        if obs is None:
            return None

        # The active dialogue loop re-reads one bubble. Expiring a toast cannot
        # disambiguate its owner while that same bubble is still on screen.
        identity = (obs.kind, obs.name)
        if self._ambiguous_dialogue == identity:
            return None
        self._ambiguous_dialogue = None
        content = (obs.kind, obs.name, obs.is_radiant, obs.is_new)
        if self._visible_dialogue == content:
            return None
        self._visible_dialogue = content
        if obs.kind == "fish" and self._is_fish_suppressed(obs.name, now):
            return None

        if self._last_dialogue_event is not None:
            prev_ts, prev_name, prev_rad, prev_new = self._last_dialogue_event
            if (
                (now - prev_ts) <= self.DIALOGUE_DEDUP_WINDOW
                and prev_name == obs.name
                and prev_rad == obs.is_radiant
                and prev_new == obs.is_new
            ):
                return None

        # Check whether this creature was just logged via toast -> upgrade in-place without double count.
        matches = [rec for rec in self._recent_catches if rec.kind == obs.kind and rec.name == obs.name]
        # A name shared by two recent sessions cannot identify the original catch.
        if len({rec.session_id for rec in matches}) > 1:
            self._ambiguous_dialogue = identity
            return None
        if matches:
            rec = matches[-1]
            need_radiant = obs.is_radiant and not rec.radiant_marked
            need_new = obs.is_new and not rec.new_marked
            self._last_dialogue_event = (now, obs.name, obs.is_radiant, obs.is_new)
            if not need_radiant and not need_new:
                return None
            if need_radiant:
                rec.radiant_marked = True
            if need_new:
                rec.new_marked = True
            return DialogueHarvestEvent(
                mode="upgrade",
                observation=CreatureCatchObservation(
                    name=obs.name,
                    kind=obs.kind,
                    rarity=obs.rarity,
                    is_radiant=need_radiant,
                    is_new=need_new,
                    source="dialogue",
                    origin=rec,
                ),
            )

        # Fallback: toast was missed/clipped, record directly from dialogue.
        self._last_dialogue_event = (now, obs.name, obs.is_radiant, obs.is_new)
        self._last_emitted_at[obs.name] = now
        self._recent_catches.append(
            _RecentCatchRecord(
                ts=now,
                kind=obs.kind,
                name=obs.name,
                radiant_marked=obs.is_radiant,
                new_marked=obs.is_new,
            )
        )
        return DialogueHarvestEvent(mode="record", observation=replace(obs, origin=self._recent_catches[-1]))

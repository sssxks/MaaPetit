from __future__ import annotations

from collections.abc import Mapping
from dataclasses import dataclass
from typing import Literal

from maapetit.agent.coastal_samples import CoastalSampleCollector
from maapetit.agent.coastal_vision import COAST_RED_LINE_ROI
from maapetit.agent.fishing_shared import (
    CastEscaped,
    CastMiss,
    CastReelPolicy,
    FishingModeConfig,
)
from maapetit.agent.img_types import Frame


class _NoopSampleCollector(CoastalSampleCollector):
    """Disabled sample collector used during pier shuttle tests to suppress telemetry uploads."""

    def __init__(self) -> None:
        self.enabled = False

    def submit(
        self,
        frame: Frame | None,
        event: str,
        *,
        meta: Mapping[str, object] | None = None,
        priority: bool | None = None,
    ) -> bool:
        return False

    def maybe_capture_lighting_shift(self, frame: Frame) -> bool:
        return False


@dataclass
class CastStats:
    casts: int = 0
    eats: int = 0
    escaped: int = 0
    misses: int = 0
    hooked_lost: int = 0
    empty_casts: int = 0
    aim_s: float = 0.0
    last_catch_at: float | None = None
    post_catch_wait_total: float = 0.0
    post_catch_wait_count: int = 0

    def begin_aim(self, now: float) -> None:
        if self.last_catch_at is not None:
            self.post_catch_wait_total += max(0.0, now - self.last_catch_at)
            self.post_catch_wait_count += 1
            self.last_catch_at = None

    def record_loss(self, outcome: CastEscaped | CastMiss) -> Literal["escaped", "miss"]:
        if isinstance(outcome, CastEscaped):
            self.escaped += 1
            return "escaped"
        self.misses += 1
        if outcome.after_bite:
            self.hooked_lost += 1
        else:
            self.empty_casts += 1
        return "miss"


@dataclass
class _WalkClock:
    elapsed: float = 0.0

    def advance(self, dt: float) -> None:
        self.elapsed += dt


_COASTAL_CAST_REEL_POLICY = CastReelPolicy(
    unconfirmed_cast_log_fmt="第 {cast_idx} 次抛竿未确认入水，恢复巡逻。",
    escaped_retract_log_fmt="第 {cast_idx} 竿落点附近鱼影已游走，提前收竿重寻。",
    incomplete_reel_log_fmt="第 {cast_idx} 竿收线未完成（{reel_outcome}），恢复巡逻。",
    red_line_bounds=COAST_RED_LINE_ROI,
)


@dataclass(frozen=True)
class _AimCancelled:
    pass


@dataclass(frozen=True)
class _CastLoopStop:
    stop_reason: str


@dataclass(frozen=True)
class _CastTargetLost:
    pass


_COASTAL_MODE_CONFIG = FishingModeConfig(mode_label="海岸巡逻钓鱼")

"""Bind PC capture, input and accounting to the native single-target cast flow."""
from __future__ import annotations

from collections.abc import Callable
from dataclasses import dataclass
from functools import partial

from maapetit._native import FishingTarget
from maapetit.agent.coastal_vision import (
    RECAST_SEARCH_RADIUS_PX,
    AimResult,
    CoastalAdaptiveTracker,
    CoastalCastStrategySpec,
    CoastalVision,
    FishShadow,
    detect_runtime_reticle,
    reacquire_nearby_fish,
)
from maapetit.agent.daily.runtime import Runtime
from maapetit.agent.fishing_shared import (
    CastCaught,
    CastDurationReached,
    CastEscaped,
    CastMiss,
    CastReelOutcome,
    CastStamina,
    FallbackEatBlocked,
    FallbackEatOutcome,
    FallbackEatRecovered,
    FallbackEatStopped,
    FallbackEatUnconfirmed,
)
from maapetit.agent.fishing_vision import FishingVision
from maapetit.agent.game_view import horizontal_scale_of
from maapetit.agent.img_types import Frame
from maapetit.agent.navigation.controller import ForegroundInput
from maapetit.agent.task_control import task_time
from maapetit.agent.time_budget import timed

from . import casting
from .observations import PatrolObservations
from .state import CastStats, _AimCancelled, _CastLoopStop, _CastTargetLost
from .steering import _hs_kwargs


@dataclass(frozen=True, slots=True)
class TargetResult:
    outcome: CastReelOutcome | _AimCancelled | _CastLoopStop | _CastTargetLost
    aim: AimResult | None
    target: FishShadow
    frame: Frame
    meta: dict[str, str]
    recast_used: bool


@dataclass(slots=True, kw_only=True)
class PcCastSession:
    """Run-scoped services. The patrol supplies its current tracker after any pier recovery."""

    runtime: Runtime
    adapter: ForegroundInput
    coastal: CoastalVision
    fishing: FishingVision
    observations: PatrolObservations
    strategy: CoastalCastStrategySpec
    target_quality: str
    motion_lead: bool
    adaptive_predict: bool
    independent_tracker: CoastalAdaptiveTracker | None
    stats: CastStats
    timed_stop: Callable[[], str | None]
    legacy_aim: Callable[..., AimResult]
    reel: Callable[..., CastReelOutcome]
    eat: Callable[..., FallbackEatOutcome]
    submit: Callable[..., None]
    save_progress: Callable[[], None]

    def _aim(self, target: FishShadow, side: str, tracker: CoastalAdaptiveTracker) -> AimResult:
        strategy = self.strategy
        self.stats.begin_aim(task_time.monotonic())
        if strategy.key == "flick_cast":
            tracker.begin_flick(self.runtime, "coastal")
        with timed("cast"):
            start = task_time.monotonic()
            try:
                scale = horizontal_scale_of(self.runtime)
                if self.independent_tracker is not None:
                    from maapetit.agent.cast_aim_entry import aim_and_cast_reticle_v2

                    aim = partial(
                        aim_and_cast_reticle_v2,
                        calibration_mode="coastal",
                        session_tracker=self.independent_tracker,
                        adaptive_predict=self.adaptive_predict,
                        horizontal_scale=scale,
                    )
                else:
                    aim = partial(
                        self.legacy_aim,
                        tracker=tracker,
                        motion_lead=self.motion_lead,
                        adaptive_mode="coastal" if strategy.key == "adaptive_flick" else None,
                        **_hs_kwargs(scale),
                    )
                result = aim(
                    self.runtime, self.adapter, self.coastal, self.fishing,
                    mode="strict", initial_target=target, ocean_side=side,
                    target_quality=self.target_quality,
                    abort_check=lambda _frame, _ret: self.timed_stop(),
                    verify_fish_before_release=strategy.verify_fish_before_release,
                    predictive_lead=strategy.predictive_lead,
                    direct_first_move=strategy.direct_first_move,
                )
            finally:
                self.stats.aim_s += max(0.0, task_time.monotonic() - start)
        if strategy.key == "flick_cast":
            tracker.finish_flick(self.runtime, result)
        return result

    def record_outcome(self, result: TargetResult, *, before_recast: bool = False) -> None:
        """Count losses and submit samples. Flush intermediate losses before switching targets."""
        assert result.aim is not None
        submit = partial(
            self.submit, result.aim, pre_aim_frame=result.frame, target=result.target, extra_meta=result.meta,
        )
        outcome = result.outcome
        if not before_recast and result.aim.status != "hit_cast":
            submit(collect_out_of_range=True)
        if isinstance(outcome, CastCaught):
            submit(
                bite_outcome="caught", catch_name=outcome.name,
                catch_rarity=outcome.rarity, catch_badge_bgr=outcome.badge_bgr,
            )
        elif isinstance(outcome, (CastEscaped, CastMiss)):
            tag = self.stats.record_loss(outcome)
            if before_recast:
                self.save_progress()
            submit(bite_outcome=tag)

    def fish_target(
        self,
        best_fish: FishShadow,
        pre_aim_frame: Frame,
        frame: Frame,
        ocean_side: str,
        tracker: CoastalAdaptiveTracker,
        *,
        retrying_range: bool,
    ) -> TargetResult | None:
        """Follow one verified fish through stamina recovery and at most one local recast."""
        runtime, stats = self.runtime, self.stats
        exhausted_recoveries = 0
        cast = FishingTarget(retrying_range)
        aim_res: AimResult | None = None
        aim_extra_meta: dict[str, str] = {}
        loop_outcome: CastReelOutcome | _AimCancelled | _CastLoopStop | _CastTargetLost
        action = cast.advance()
        while True:
            if action in ("aim", "eat", "search"):
                action = cast.advance(expired=self.timed_stop() is not None)
            if action == "aim":
                aim_res = self._aim(best_fish, ocean_side, tracker)
                action = cast.aim(aim_res.status, runtime.stopped, aim_res.cancel_reason)
                if action == "eat":
                    loop_outcome = CastStamina(frame=aim_res.frame)
                elif action == "record":
                    loop_outcome = _AimCancelled()
            elif action == "reel":
                assert aim_res is not None
                loop_outcome = self.reel(
                    cast_idx=stats.casts + 1, drop_xy=aim_res.drop_xy, tracker=tracker,
                    detect_reticle=(
                        (lambda img: detect_runtime_reticle(self.coastal, runtime, img))
                        if self.coastal.reticle_ready else None
                    ),
                )
                action = casting.observe_reel(cast, loop_outcome)
            elif action == "eat":
                assert isinstance(loop_outcome, CastStamina)
                with timed("eat"):
                    eat_res = self.eat(
                        loop_outcome.frame if loop_outcome.frame is not None else frame,
                        exhausted_recoveries=exhausted_recoveries,
                    )
                exhausted_recoveries = eat_res.next_recoveries
                action = cast.ate(
                    isinstance(eat_res, FallbackEatRecovered),
                    isinstance(eat_res, FallbackEatStopped) or runtime.stopped,
                )
                if isinstance(eat_res, (FallbackEatUnconfirmed, FallbackEatBlocked)):
                    loop_outcome = _CastLoopStop(eat_res.stop_reason)
                elif action == "refresh":
                    assert isinstance(eat_res, FallbackEatRecovered)
                    stats.eats += eat_res.eaten
                    runtime.log("体力已恢复，原地重新确认刚才的鱼影。", detail=True)
            elif action == "refresh":
                refreshed = reacquire_nearby_fish(runtime, best_fish, self.observations.retry_candidates)
                action = cast.found(refreshed is not None)
                if refreshed is not None:
                    best_fish, pre_aim_frame = refreshed
            elif action == "record":
                stats.casts += int(cast.counted)
                if self.independent_tracker is not None:
                    casting.record_release(runtime, self.independent_tracker, caught=cast.caught)
                action = cast.advance(stopped=runtime.stopped)
                if action == "stop":
                    continue
                aim_extra_meta = {
                    "target_quality": self.target_quality,
                    "cast_strategy": self.strategy.key,
                    "ocean_side": ocean_side,
                    "ocean_mode": tracker.last_ocean_mode,
                }
            elif action == "adapt":
                assert aim_res is not None
                adapt_note = tracker.record_aim_outcome(
                    aim_res,
                    candidate=best_fish,
                    now=task_time.monotonic(),
                )
                if adapt_note:
                    runtime.log(adapt_note, detail=True)
                action = cast.advance()
            elif action == "search":
                assert isinstance(loop_outcome, (CastEscaped, CastMiss))
                refreshed = reacquire_nearby_fish(
                    runtime, best_fish, self.observations.retry_candidates,
                    first_frame=loop_outcome.frame, search_radius_px=RECAST_SEARCH_RADIUS_PX,
                )
                action = cast.found(refreshed is not None)
            elif action == "save_loss":
                assert refreshed is not None and aim_res is not None
                assert isinstance(loop_outcome, (CastEscaped, CastMiss))
                self.record_outcome(
                    TargetResult(loop_outcome, aim_res, best_fish, pre_aim_frame, aim_extra_meta, cast.recast_used),
                    before_recast=True,
                )
                runtime.log(f"第 {stats.casts} 竿收竿后重新找到附近鱼影，原地补抛。", detail=True)
                best_fish, pre_aim_frame = refreshed
                action = cast.advance()
            elif action == "stop":
                return None
            elif action == "deadline":
                loop_outcome = CastDurationReached()
                break
            elif action == "lost":
                loop_outcome = _CastTargetLost()
                break
            elif action == "done":
                break
            else:
                raise AssertionError(action)
        return TargetResult(loop_outcome, aim_res, best_fish, pre_aim_frame, aim_extra_meta, cast.recast_used)

from __future__ import annotations

from collections.abc import Callable
from pathlib import Path

from maapetit._native import DesktopEscape, DesktopVerify, FishingTarget
from maapetit.agent import video_annotations
from maapetit.agent.client_events import emit_radiant_catch
from maapetit.agent.coastal_vision import (
    COASTAL_FISH_MAX_Y,
    CastReticle,
    CoastalAdaptiveTracker,
    FishShadow,
    detect_fish_shadows,
    segment_open_ocean,
    select_fish_shadows,
)
from maapetit.agent.daily.runtime import Runtime
from maapetit.agent.fishing_shared import (
    CastCaught,
    CastDurationReached,
    CastEscaped,
    CastMiss,
    CastNetworkFailed,
    CastNetworkRecovered,
    CastStamina,
    CastStopped,
    CastReelOutcome,
    _never_expired,
    finish_cast_and_reel,
)
from maapetit.agent.fishing_vision import is_map_overlay_frame
from maapetit.agent.game_view import horizontal_scale_of
from maapetit.agent.img_types import Frame
from maapetit.agent.navigation import controller as _nav_ctrl
from maapetit.agent.navigation.controller import ForegroundInput
from maapetit.agent.network_recovery import NetworkReconnectGuard
from maapetit.agent.protocols import (
    DialogueDetectorProtocol,
    FishingVisionProtocol,
    FoodVisionProtocol,
    ForegroundInputProtocol,
    RuntimeProtocol,
)

from .host import CoastalPatrolHost
from .steering import _hs_kwargs
from .state import _COASTAL_CAST_REEL_POLICY


def _dismiss_stuck_map_overlay(runtime: Runtime, frame: Frame) -> bool:
    """Close an accidentally lingering `M` world map safely: press `M` first, click close only if OCR re-confirms."""
    if not is_map_overlay_frame(frame):
        return False
    from maapetit.agent.navigation.beacon_nav import MAP_CLOSE_PT, VK_M, _is_map_open

    if not _is_map_open(runtime, frame):
        return False
    runtime.log("检测到 M 地图意外滞留（OCR 二次确认），优先按 M 键关闭恢复巡逻。", detail=True)
    runtime.press_key(VK_M, post_delay=0.38)
    if not runtime.stopped:
        after_m = runtime.capture()
        if _is_map_open(runtime, after_m):
            runtime.click(MAP_CLOSE_PT[0], MAP_CLOSE_PT[1], post_delay=0.32)
    return True


def _is_reachable_fish(fish: FishShadow) -> bool:
    return 115.0 <= fish.cy <= COASTAL_FISH_MAX_Y and fish.dist_to_player <= 535.0


def _verify_fish_multi_angle(
    self: CoastalPatrolHost,
    runtime: Runtime,
    adapter: ForegroundInput,
    ocean_side: str,
    candidate: FishShadow,
    *,
    target_quality: str = "all",
    tracker: CoastalAdaptiveTracker,
) -> tuple[FishShadow | None, int]:
    """Check the same fish after braking and once more from the ocean side."""
    verify = DesktopVerify()
    adapter.check()
    yaw = 0
    while True:
        runtime.sleep(verify.delay)
        if yaw and runtime.stopped:
            return (None, yaw)
        shadows = detect_fish_shadows(
            runtime.capture(), max_y=COASTAL_FISH_MAX_Y, tracker=tracker,
            **_hs_kwargs(horizontal_scale_of(runtime)),
        )
        fish = verify.candidate(candidate, select_fish_shadows(shadows, target_quality=target_quality))
        match verify.observe(fish is not None):
            case "shift":
                assert fish is not None
                candidate = fish
                yaw = verify.yaw(ocean_side == "left")
                _nav_ctrl.relative_camera(runtime.controller, yaw, 0)
            case "recheck":
                continue
            case "accepted":
                return (fish, yaw)
            case "rejected":
                return (None, 0)
            case "restore":
                _nav_ctrl.relative_camera(runtime.controller, -yaw, 0)
                runtime.sleep(0.08)
                return (None, 0)


def _finish_cast_and_reel(
    self: CoastalPatrolHost,
    runtime: RuntimeProtocol,
    adapter: ForegroundInputProtocol,
    vision: FishingVisionProtocol,
    detector: DialogueDetectorProtocol,
    food_vision: FoodVisionProtocol,
    *,
    bite_timeout: float,
    reel_timeout: float,
    record_harvest: bool,
    cast_idx: int,
    screenshot_dir: Path | None = None,
    mask_screenshot_uid: bool = True,
    drop_xy: tuple[int, int] | None = None,
    tracker: CoastalAdaptiveTracker,
    detect_reticle: Callable[[Frame], CastReticle | None] | None = None,
    duration_expired_fn: Callable[[], bool] = _never_expired,
    network_guard: NetworkReconnectGuard,
) -> CastReelOutcome:
    """Confirm cast, wait for golden hook bite, reel in, and settle catch dialogue/OCR."""
    escape = DesktopEscape()

    def _reset_escape() -> None:
        escape.sample(True)

    def _check_coastal_escape(frame: Frame, now_b: float, bite_start: float) -> bool:
        if drop_xy is None:
            return False
        video_annotations.publish_focus(video_annotations.Focus.FLOAT, drop_xy)
        if not escape.due(now_b, bite_start):
            return False
        dx0, dy0 = drop_xy
        ocean_b = segment_open_ocean(frame, tracker=tracker, **_hs_kwargs(horizontal_scale_of(runtime)))
        detected_b = detect_fish_shadows(
            frame, ocean_mask=ocean_b, max_y=COASTAL_FISH_MAX_Y, tracker=tracker,
            **_hs_kwargs(horizontal_scale_of(runtime)),
        )
        nearby = any((f.cx - dx0) ** 2 + (f.cy - dy0) ** 2 <= 185.0 ** 2 for f in detected_b)
        return escape.sample(nearby)

    outcome = finish_cast_and_reel(
        runtime,
        adapter,
        vision,
        detector,
        food_vision,
        policy=_COASTAL_CAST_REEL_POLICY,
        bite_timeout=bite_timeout,
        reel_timeout=reel_timeout,
        record_harvest=record_harvest,
        cast_idx=cast_idx,
        detect_radiant=True,
        screenshot_dir=screenshot_dir,
        mask_screenshot_uid=mask_screenshot_uid,
        detect_reticle=detect_reticle,
        duration_expired_fn=duration_expired_fn,
        network_guard=network_guard,
        check_escape=_check_coastal_escape,
        reset_escape=_reset_escape,
    )
    if (
        isinstance(outcome, CastCaught)
        and outcome.is_radiant
        and not outcome.stopped
    ):
        emit_radiant_catch(mode="coastal", fish_name=outcome.name, cast_index=cast_idx)
    return outcome


def observe_reel(cast: FishingTarget, outcome: CastReelOutcome) -> str:
    match outcome:
        case CastCaught():
            return cast.reel("caught", stopped=outcome.stopped)
        case CastMiss() | CastEscaped():
            return cast.reel("loss", has_frame=outcome.frame is not None)
        case CastStopped():
            return cast.reel("stopped")
        case CastStamina():
            return cast.reel("stamina")
        case CastDurationReached():
            return cast.reel("deadline")
        case CastNetworkFailed() | CastNetworkRecovered():
            return cast.reel("network")


def record_release(runtime: Runtime, tracker: CoastalAdaptiveTracker, *, caught: bool) -> None:
    """Only a catch confirms motion speed. Losing the shadow near the bobber proves no escape."""
    if not caught:
        tracker.clear_release_attempt()
        return
    promoted = tracker.confirm_cast_caught()
    if promoted is not None:
        runtime.log(
            "移动抛竿速度档自学习：实际钓获，"
            "直接档≤"
            f"{tracker.moving_speed_range.direct_max_speed_px_s:.0f}px/s，"
            "预判档≤"
            f"{tracker.moving_speed_range.predict_max_speed_px_s:.0f}px/s。",
            detail=True,
        )

"""PC coast acquisition shared by first entry and recovery after a pier visit."""
from __future__ import annotations

from collections.abc import Callable
from dataclasses import dataclass
from typing import Protocol, assert_never

from maapetit.agent.claim_assist import HudFootprintsClaimResult
from maapetit.agent.coastal_vision import CoastalAdaptiveTracker
from maapetit.agent.daily.runtime import Runtime
from maapetit.agent.fishing_stop import FishingStopController
from maapetit.agent.img_types import Frame
from maapetit.agent.navigation.controller import ForegroundInput
from maapetit.agent.network_recovery import (
    NetworkFatal, NetworkOk, NetworkRecovered, NetworkRecoveryOutcome, NetworkStopped,
)

from .host import CoastalPatrolHost
from .observations import PatrolObservations
from .steering import _tracker_px_per_deg_kwargs


@dataclass(frozen=True, slots=True)
class PierFailure:
    reason: str


class _Visit(Protocol):
    def __call__(
        self, runtime: Runtime, /, *, expired: Callable[[], bool], for_fishing: bool, star_code: str | None,
    ) -> bool: ...


class _Pitch(Protocol):
    def __call__(self, *, steps: int, dy_step: int) -> None: ...


class _MapReturn(Protocol):
    def __call__(
        self, *, player_name: str | None, segment_fn: Callable[[Frame], Frame],
        px_per_deg: float | None = ...,
    ) -> tuple[str | None, bool, str | None]: ...


@dataclass(frozen=True, slots=True, kw_only=True)
class PcCoastSearch:
    runtime: Runtime
    adapter: ForegroundInput
    host: CoastalPatrolHost
    observations: PatrolObservations
    stop: FishingStopController
    allow_start_map_return: bool
    equip: Callable[[], bool] | None
    claim: Callable[[Frame], HudFootprintsClaimResult] | None
    pitch: _Pitch
    network: Callable[[Frame], NetworkRecoveryOutcome]
    dismiss: Callable[[Frame], tuple[bool, Frame]]
    map_return: _MapReturn

    def _timed_stop_pending(self) -> bool:
        return self.stop.timed_stop() is not None

    def _segment(self, frame: Frame) -> tuple[Frame, Frame | None]:
        return self.observations.open_ocean(frame), None

    def _map_ocean(self, frame: Frame) -> Frame:
        return self.observations.scan(frame).ocean

    def recover(
        self, trigger: str, *, star_code: str | None, visit: _Visit,
        reset_patrol: Callable[[], CoastalAdaptiveTracker], check_stop: Callable[[], str | None],
    ) -> str | PierFailure | NetworkFatal | None:
        """Return a side, a failure, or None when the session ended during recovery."""
        runtime = self.runtime
        route = "使用指定星空码拜访" if star_code is not None else "拜访好友"
        runtime.log(f"{trigger}，开始码头自动脱离：{route}后回家。")
        recovered = visit(runtime, expired=self.stop.is_duration_reached, for_fishing=True, star_code=star_code)
        if runtime.stopped or check_stop() is not None:
            return None
        if not recovered:
            return PierFailure("码头自动脱离失败")

        runtime.log("已走出码头，重新进入海岸巡逻，开始环视寻岸。")
        tracker = reset_patrol()
        fresh = self.prepare(after_pier=True)
        if isinstance(fresh, NetworkFatal):
            # The caller must record a fatal network error even if a deadline also expired.
            return fresh
        if runtime.stopped or check_stop() is not None:
            return None
        if fresh is None:
            return PierFailure("码头脱离后未能装备钓竿")
        side, _ = self.find(fresh, tracker, after_pier=True)
        if runtime.stopped or check_stop() is not None:
            return None
        if side is None:
            return PierFailure("码头脱离后环视和地图返岸均失败")
        return side

    def prepare(self, *, after_pier: bool) -> Frame | NetworkFatal | None:
        runtime, observations = self.runtime, self.observations
        stop_pending = self.stop.is_duration_reached if after_pier else self._timed_stop_pending
        # Auto-equip fishing rod via Tab tool wheel if holding another tool at startup.
        if self.equip is not None and not self.equip():
            return None
        if runtime.stopped:
            return None

        if not after_pier and self.claim is not None:
            self.claim(runtime.capture())
            if runtime.stopped:
                return None

        # Lock camera down to full top-down angle (generous stroke for low-DPI mice) and detect initial ocean side.
        self.pitch(steps=12, dy_step=240)
        if runtime.stopped:
            return None

        init_frame = runtime.capture()
        match self.network(init_frame):
            case NetworkFatal() as fatal:
                return fatal
            case NetworkStopped():
                return None
            case NetworkRecovered() | NetworkOk() if runtime.stopped:
                return None
            case NetworkRecovered():
                if self.equip is not None and not self.equip():
                    return None
                self.pitch(steps=6, dy_step=200)
                init_frame = runtime.capture()
            case NetworkOk():
                pass
            case _ as unreachable:
                assert_never(unreachable)
        call_xy = observations.incoming_call(init_frame)
        if call_xy is not None and not runtime.stopped and not stop_pending():
            runtime.log("寻岸前检测到友邻来电，挂断后重新获取游戏画面。")
            runtime.click(*call_xy, post_delay=0.45, hold_alt=True)
            if runtime.stopped:
                return None
            init_frame = runtime.capture()
        if observations.popup(init_frame) or (
            observations.hud_checkable() and not observations.idle(init_frame)
        ):
            cleared_init, _ = self.dismiss(init_frame)
            if cleared_init and not runtime.stopped:
                self.pitch(steps=3, dy_step=180)
                init_frame = runtime.capture()
        return init_frame

    def find(
        self, frame: Frame, tracker: CoastalAdaptiveTracker, *, after_pier: bool = False,
    ) -> tuple[str | None, Frame]:
        runtime, observations = self.runtime, self.observations
        stop_pending = self.stop.is_duration_reached if after_pier else self._timed_stop_pending
        side = observations.ocean_side(frame)
        if after_pier and side is not None and not runtime.stopped and not stop_pending():
            # The last sidestep can leave the shore visible for one frame only.
            # A miss here must fall through to the complete startup sweep.
            runtime.sleep(0.18)
            if runtime.stopped or stop_pending():
                return None, frame
            frame = runtime.capture()
            side = observations.ocean_side(frame)
        if side is not None:
            return side, frame

        for raised in (False, True):
            if runtime.stopped or stop_pending():
                break
            self.adapter.check()
            side, ok, seen = self.host._scan_360_in_place(
                runtime, self.adapter, scan_sign=1, fallback_side="right",
                raised=raised, tracker=tracker, segment_fn=self._segment,
            )
            if ok and side is not None:
                return side, seen if seen is not None else frame
        if (after_pier or self.allow_start_map_return) and not runtime.stopped and not stop_pending():
            runtime.log("环视未找到海岸，尝试用 M 地图返岸。")
            map_side, map_ok, updated_name = self.map_return(
                player_name=self.host._cached_player_name,
                segment_fn=self._map_ocean,
                **_tracker_px_per_deg_kwargs(tracker),
            )
            if updated_name:
                self.host._cached_player_name = updated_name
            if map_ok and map_side is not None and not runtime.stopped and not stop_pending():
                return map_side, runtime.capture()
        return None, frame

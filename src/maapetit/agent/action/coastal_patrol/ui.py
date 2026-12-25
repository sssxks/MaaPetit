"""PC interruptions checked before coastal movement and casting."""
from __future__ import annotations

from collections.abc import Callable
from dataclasses import dataclass
from enum import Enum, auto
from typing import TYPE_CHECKING, assert_never

from maapetit.agent.daily.runtime import Runtime
from maapetit.agent.fishing_shared import EnsureStaminaOutcome, pitch_to_top_down
from maapetit.agent.fishing_vision import (
    CENTER_TOAST_ROI,
    MULTIPLAYER_VITALITY_EXHAUSTED_KEYWORDS,
    FishingVision,
    dismiss_fishing_blocking_popup,
    ensure_fishing_rod_equipped,
    recover_unknown_fishing_overlay,
    retract_cast_and_wait,
)
from maapetit.agent.img_types import Frame
from maapetit.agent.navigation.controller import ForegroundInput
from maapetit.agent.network_recovery import (
    NetworkFatal, NetworkOk, NetworkReconnectGuard, NetworkRecovered, NetworkStopped,
)
from maapetit.agent.stamina import StaminaReady, dismiss_overeat_confirm
from maapetit.agent.task_control import task_time
from maapetit.agent.time_budget import timed

from .state import _COASTAL_MODE_CONFIG

if TYPE_CHECKING:
    from .observations import PatrolObservations


class Interruption(Enum):
    SKIPPED = auto()
    CHOICE = auto()
    DIALOGUE_POPUP = auto()
    CALL = auto()
    MAP = auto()
    POPUP = auto()
    PATROL_WAIT = auto()
    RETRACTED = auto()
    RETRACT_FAILED = auto()
    RESTORED = auto()
    BLOCKED = auto()
    STOPPED = auto()


class HudStatus(Enum):
    CLEAR = auto()
    IDLE_AFTER_DISMISS = auto()
    TRANSIENT = auto()


@dataclass(frozen=True, slots=True)
class HudResult:
    stamina: EnsureStaminaOutcome
    hud: HudStatus


@dataclass(frozen=True, slots=True)
class UnknownOverlay:
    frame: Frame


@dataclass(slots=True, kw_only=True)
class PcPatrolUi:
    runtime: Runtime
    adapter: ForegroundInput
    vision: FishingVision
    observations: PatrolObservations
    network: NetworkReconnectGuard
    patrol_only: bool
    pause: Callable[[], None]
    brake: Callable[[Frame, float], None]
    dismiss_map: Callable[[Runtime, Frame], bool]
    stamina: Callable[[Frame], EnsureStaminaOutcome]
    _skips: int = 0
    _last_call: float = 0.0
    _next_popup: float = -1e9
    _blurred: int = 0

    def vitality_exhausted(self, frame: Frame) -> bool:
        return self.runtime.find_text(
            MULTIPLAYER_VITALITY_EXHAUSTED_KEYWORDS, roi=CENTER_TOAST_ROI, frame=frame, ignore_case=True,
        ) is not None

    def _restore_pitch(self) -> None:
        if not self.runtime.stopped:
            pitch_to_top_down(self.runtime, self.adapter, _COASTAL_MODE_CONFIG, steps=2, dy_step=160)

    def reconnected(self) -> bool:
        if not self.patrol_only and not ensure_fishing_rod_equipped(self.runtime, self.adapter, self.vision):
            return False
        pitch_to_top_down(self.runtime, self.adapter, _COASTAL_MODE_CONFIG, steps=6, dy_step=200)
        self._skips = 0
        return True

    def _check_stamina(self, frame: Frame, status: HudStatus) -> HudResult:
        return HudResult(StaminaReady(frame) if self.patrol_only else self.stamina(frame), status)

    def inspect(self, frame: Frame, now: float) -> HudResult | UnknownOverlay | Interruption:
        hit = self.observations.dialogue(frame)
        if hit is not None:
            self.pause()
            if hit.kind == "choice" and dismiss_overeat_confirm(self.runtime, frame):
                self._skips = 0
                return Interruption.CHOICE
            self._skips += 1
            # A monthly card can look like dialogue even after repeated skips.
            if self._skips >= 3 and dismiss_fishing_blocking_popup(self.runtime, frame)[0]:
                self._skips = 0
                self._restore_pitch()
                return Interruption.DIALOGUE_POPUP
            self.runtime.press_key("skip", post_delay=0.45)
            return Interruption.SKIPPED
        self._skips = 0

        if now - self._last_call >= 1.5:
            self._last_call = now
            call = self.observations.incoming_call(frame)
            if call is not None:
                self.pause()
                self.runtime.log("检测到右上角「友邻来电」弹窗，自动按住 Alt 点击挂断恢复巡逻。")
                self.runtime.click(*call, post_delay=0.45, hold_alt=True)
                if self.runtime.stopped:
                    return Interruption.STOPPED
                self._restore_pitch()
                return Interruption.CALL

        # Resolve full-screen modals before zero-hunger detection.
        check_popup = now >= self._next_popup
        hud = self.observations.hud(frame, check_popup=check_popup)
        self._blurred = self._blurred + 1 if hud.rod_occluded else 0
        if not (hud.hidden or hud.popup or self._blurred >= 4):
            return self._check_stamina(frame, HudStatus.CLEAR)
        self.brake(frame, now)
        self.pause()
        self.runtime.sleep(0.22)
        if self.runtime.stopped:
            return Interruption.STOPPED
        fresh = self.runtime.capture()
        if self.runtime.stopped:
            return Interruption.STOPPED
        if self.dismiss_map(self.runtime, fresh):
            return Interruption.MAP
        if self.observations.dialogue(fresh) is not None:
            return Interruption.PATROL_WAIT
        popup = check_popup and self.observations.popup(fresh)
        if self.observations.idle(fresh) and not popup and self._blurred < 4:
            return self._check_stamina(fresh, HudStatus.TRANSIENT)

        cleared, fresh = dismiss_fishing_blocking_popup(
            self.runtime, fresh, defer_monthly_card_with_skip=True,
        )
        if cleared:
            self._restore_pitch()
            self._blurred = 0
            return Interruption.POPUP
        if hud.popup or popup:
            self._next_popup = task_time.monotonic() + 5.0
        if self.observations.idle(fresh):
            self._blurred = 0
            return self._check_stamina(fresh, HudStatus.IDLE_AFTER_DISMISS)
        if self.patrol_only:
            self._blurred = 0
            return Interruption.PATROL_WAIT
        # Clicking during an eating animation would cast an idle rod.
        if not self.observations.cast_active(fresh):
            return UnknownOverlay(fresh)
        self.runtime.log("检测到鱼线仍处于抛出状态，先自动收竿再继续巡逻。", detail=True)
        if retract_cast_and_wait(self.runtime, self.adapter, self.vision, timeout_s=2.6, retries=1):
            return Interruption.RETRACTED
        return Interruption.RETRACT_FAILED

    def recover(self, overlay: UnknownOverlay) -> NetworkFatal | NetworkRecovered | Interruption:
        runtime = self.runtime
        result = self.network.check_and_recover(
            runtime, overlay.frame, fishing_vision=self.vision, adapter=self.adapter, force_ocr=True,
            dismiss_overlay_fn=lambda img: bool(dismiss_fishing_blocking_popup(runtime, img)[0]),
        )
        match result:
            case NetworkFatal():
                return result
            case NetworkStopped():
                return Interruption.STOPPED
            case NetworkRecovered() | NetworkOk() if runtime.stopped:
                return Interruption.STOPPED
            case NetworkRecovered():
                return result if self.reconnected() else Interruption.STOPPED
            case NetworkOk():
                pass
            case _ as unreachable:
                assert_never(unreachable)
        runtime.diagnostic("coastal_hidden_hud_stuck", "主界面工具栏持续被未知界面遮挡")
        recovered = recover_unknown_fishing_overlay(
            runtime, overlay.frame,
            is_blocked=lambda img: not (self.observations.idle(img) or self.observations.cast_active(img)),
        )
        if runtime.stopped:
            return Interruption.STOPPED
        return Interruption.RESTORED if recovered else Interruption.BLOCKED

    def settle_meal(self, frame: Frame) -> None:
        if self.observations.hud_checkable():
            deadline = task_time.monotonic() + 1.8
            with timed("eat"):
                while task_time.monotonic() < deadline and not self.runtime.stopped:
                    if self.observations.idle(frame):
                        break
                    self.runtime.sleep(0.15)
                    frame = self.runtime.capture()

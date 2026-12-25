"""Observations used by coastal patrol. Capture, timing and input stay in the action."""
from __future__ import annotations

from collections.abc import Callable, Iterator
from dataclasses import dataclass
from typing import Protocol

import numpy as np

from maapetit.agent.coastal_ai import PierObstacle
from maapetit.agent.coastal_vision import (
    COASTAL_FISH_MAX_Y,
    CoastalAdaptiveTracker,
    CoastlineState,
    FishShadow,
    ShoreFeatures,
)
from maapetit.agent.daily.exploration_detectors import DialogueHit
from maapetit.agent.fishing_vision import FishingVision
from maapetit.agent.img_types import Frame

from .steering import _hs_kwargs


@dataclass(frozen=True, slots=True)
class PatrolScan:
    """Strict deep water and pier from one segmentation pass."""

    ocean: Frame
    pier: Frame | None


@dataclass(frozen=True, slots=True)
class FishSightings:
    raw: list[FishShadow]
    castable: list[FishShadow]


@dataclass(frozen=True, slots=True)
class ShoreObservation:
    steering_water: Frame
    coast: CoastlineState


@dataclass(frozen=True, slots=True)
class PatrolHud:
    hidden: bool
    popup: bool
    rod_occluded: bool


class PatrolObservations(Protocol):
    def open_ocean(self, frame: Frame) -> Frame: ...
    def ocean_side(self, frame: Frame) -> str | None: ...
    def scan(self, frame: Frame) -> PatrolScan: ...
    def fish(self, frame: Frame, scene: PatrolScan, *, target_quality: str) -> FishSightings: ...
    def retry_candidates(self, frame: Frame) -> Iterator[FishShadow]: ...
    def shore(self, frame: Frame, scene: PatrolScan, side: str, offset_px: float) -> ShoreObservation: ...
    def pier_obstacle(self, mask: Frame | None, /) -> PierObstacle: ...
    def pier_underfoot(self, mask: Frame | None) -> float: ...
    def landmarks(self, frame: Frame, water: Frame) -> ShoreFeatures: ...
    def progress(self, old: ShoreFeatures, current: ShoreFeatures, /) -> tuple[bool, int, float, float, float]: ...
    def motion(self, previous: Frame, frame: Frame, side: str, scene: PatrolScan) -> float: ...
    def dialogue(self, frame: Frame, /) -> DialogueHit | None: ...
    def incoming_call(self, frame: Frame, /) -> tuple[int, int] | None: ...
    def hud(self, frame: Frame, *, check_popup: bool) -> PatrolHud: ...
    def hud_checkable(self) -> bool: ...
    def popup(self, frame: Frame, /) -> bool: ...
    def idle(self, frame: Frame) -> bool: ...
    def cast_active(self, frame: Frame) -> bool: ...


@dataclass(slots=True, kw_only=True)
class PcPatrolObservations:
    """Bind PC detectors at run start. Recovery can replace the live tracker."""

    tracker: Callable[[], CoastalAdaptiveTracker]
    horizontal_scale: Callable[[], float]
    vision: FishingVision
    patrol_only: bool
    reachable: Callable[[FishShadow], bool]
    segment_open_ocean: Callable[..., Frame]
    detect_ocean_side: Callable[..., str | None]
    segment_coastal_scene: Callable[..., tuple[Frame, Frame | None]]
    detect_fish_shadows: Callable[..., list[FishShadow]]
    select_fish_shadows: Callable[..., list[FishShadow]]
    extend_ocean_with_surf: Callable[..., Frame]
    analyze_coastline: Callable[..., CoastlineState]
    pier_obstacle: Callable[[Frame | None], PierObstacle]
    extract_shore_features: Callable[..., ShoreFeatures]
    progress: Callable[[ShoreFeatures, ShoreFeatures], tuple[bool, int, float, float, float]]
    coastal_scene_motion: Callable[..., float]
    dialogue: Callable[[Frame], DialogueHit | None]
    incoming_call: Callable[[Frame], tuple[int, int] | None]
    popup: Callable[[Frame], bool]
    is_idle_hud: Callable[[FishingVision, Frame], bool]
    is_cast_line_active: Callable[[FishingVision, Frame], bool]

    def open_ocean(self, frame: Frame) -> Frame:
        return self.segment_open_ocean(frame, tracker=self.tracker(), **_hs_kwargs(self.horizontal_scale()))

    def ocean_side(self, frame: Frame) -> str | None:
        return self.detect_ocean_side(frame, ocean_mask=self.open_ocean(frame))

    def scan(self, frame: Frame) -> PatrolScan:
        ocean, pier = self.segment_coastal_scene(frame, tracker=self.tracker(), **_hs_kwargs(self.horizontal_scale()))
        return PatrolScan(ocean, pier)

    def fish(self, frame: Frame, scene: PatrolScan, *, target_quality: str) -> FishSightings:
        raw = self.detect_fish_shadows(
            frame, ocean_mask=scene.ocean, max_y=COASTAL_FISH_MAX_Y,
            tracker=self.tracker(), pier_mask=scene.pier, **_hs_kwargs(self.horizontal_scale()),
        )
        selected = self.select_fish_shadows(raw, target_quality=target_quality)
        return FishSightings(raw, [
            fish for fish in selected
            if 130.0 <= fish.cy <= COASTAL_FISH_MAX_Y and fish.dist_to_player <= 515.0
        ])

    def retry_candidates(self, frame: Frame) -> Iterator[FishShadow]:
        # Reacquiring a known fish uses a wider reach envelope than initial selection.
        fishes = self.detect_fish_shadows(
            frame, max_y=COASTAL_FISH_MAX_Y, tracker=self.tracker(), **_hs_kwargs(self.horizontal_scale()),
        )
        return (fish for fish in fishes if self.reachable(fish))

    def shore(self, frame: Frame, scene: PatrolScan, side: str, offset_px: float) -> ShoreObservation:
        # Surf counts as water only for steering. Never feed it back into fish detection.
        water = self.extend_ocean_with_surf(
            frame, scene.ocean, pier_mask=scene.pier, **_hs_kwargs(self.horizontal_scale()),
        )
        coast = self.analyze_coastline(frame, side, desired_offset_px=offset_px, ocean_mask=water)
        return ShoreObservation(water, coast)

    @staticmethod
    def pier_underfoot(mask: Frame | None) -> float:
        if mask is None or mask.shape[0] < 460 or mask.shape[1] < 690:
            return 0.0
        return float(np.mean(mask[390:460, 590:690] > 0))

    def landmarks(self, frame: Frame, water: Frame) -> ShoreFeatures:
        return self.extract_shore_features(frame, ocean_mask=water, **_hs_kwargs(self.horizontal_scale()))

    def motion(self, previous: Frame, frame: Frame, side: str, scene: PatrolScan) -> float:
        return self.coastal_scene_motion(
            previous, frame, ocean_side=side, ocean_mask=scene.ocean, **_hs_kwargs(self.horizontal_scale()),
        )

    def hud_checkable(self) -> bool:
        return self.vision.tool_tab_ready or (not self.patrol_only and self.vision.rod_action_ready)

    def idle(self, frame: Frame) -> bool:
        return self.is_idle_hud(self.vision, frame)

    def cast_active(self, frame: Frame) -> bool:
        return self.is_cast_line_active(self.vision, frame)

    def hud(self, frame: Frame, *, check_popup: bool) -> PatrolHud:
        popup = check_popup and self.popup(frame)
        # A blurred modal can leave Tab visible while obscuring the idle rod.
        occluded = (
            not self.patrol_only
            and self.vision.tool_tab_ready
            and self.vision.rod_action_ready
            and self.vision.is_tool_visible(frame)
            and not self.vision.is_fishing_rod_equipped(frame)
        )
        return PatrolHud(self.hud_checkable() and not self.idle(frame), popup, occluded)

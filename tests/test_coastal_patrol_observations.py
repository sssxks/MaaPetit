"""Behavior at the PC coastal patrol observation boundary."""
from types import SimpleNamespace
from unittest.mock import Mock

import numpy as np

from maapetit.agent.action import coastal_fishing as cf
from maapetit.agent.action.coastal_patrol.observations import PatrolHud
from maapetit.agent.coastal_vision import FishShadow
from maapetit.agent.game_view import GameViewport


def _fish(y: float, distance: float, *, gold: bool = False) -> FishShadow:
    return FishShadow(600, y, 80, 12, (595, int(y), 10, 8), distance, is_gold=gold)


def test_patrol_shares_strict_masks_and_preserves_retry_reach(monkeypatch):
    frame = np.zeros((720, 1280, 3), np.uint8)
    ocean, pier, surf = (np.zeros(frame.shape[:2], np.uint8) for _ in range(3))
    pier[390:425, 590:690] = 255
    ordinary = _fish(130, 515)
    gold = _fish(665, 515, gold=True)
    retry_only = _fish(115, 535, gold=True)
    raw = [ordinary, retry_only, gold, _fish(300, 516), _fish(300, 536)]
    segment = Mock(return_value=(ocean, pier))
    detect = Mock(return_value=raw)
    analyze = Mock()
    monkeypatch.setattr(cf, "segment_coastal_scene", segment)
    monkeypatch.setattr(cf, "detect_fish_shadows", detect)
    monkeypatch.setattr(cf, "extend_ocean_with_surf", Mock(return_value=surf))
    monkeypatch.setattr(cf, "analyze_coastline", analyze)
    runtime = SimpleNamespace()
    tracker = cf.CoastalAdaptiveTracker()
    port = cf.CoastalFishingAction()._patrol_observations(
        runtime, lambda: tracker, Mock(), Mock(), patrol_only=False,
    )
    scene = port.scan(frame)
    segment.assert_called_once_with(frame, tracker=tracker)
    assert port.pier_underfoot(scene.pier) == 0.5
    assert port.pier_underfoot(None) == 0
    assert port.pier_underfoot(pier[:400]) == 0

    shore = port.shore(frame, scene, "right", 45)
    assert shore.steering_water is surf
    assert analyze.call_args.kwargs["ocean_mask"] is surf
    sightings = port.fish(frame, scene, target_quality="gold_priority")
    assert sightings.raw is raw
    assert sightings.castable == [gold, ordinary]
    assert detect.call_args.kwargs["ocean_mask"] is ocean
    assert detect.call_args.kwargs["pier_mask"] is pier
    assert port.fish(frame, scene, target_quality="gold_only").castable == [gold]
    segment.assert_called_once()

    # A new island and a resized viewport must take effect without rebuilding the port.
    tracker = cf.CoastalAdaptiveTracker()
    runtime.frame_viewport = GameViewport((1280, 576), 0, 576)
    assert list(port.retry_candidates(frame)) == raw[:-1]
    assert detect.call_args.kwargs["tracker"] is tracker
    assert detect.call_args.kwargs["horizontal_scale"] == runtime.frame_viewport.horizontal_scale
    assert "ocean_mask" not in detect.call_args.kwargs


def test_hud_respects_popup_throttle_and_patrol_only_readiness(monkeypatch):
    frame = np.zeros((1, 1, 3), np.uint8)
    popup = Mock(return_value=True)
    idle = Mock(return_value=False)
    monkeypatch.setattr(cf, "has_fishing_blocking_popup_cue", popup)
    monkeypatch.setattr(cf, "is_idle_hud", idle)
    vision = Mock(tool_tab_ready=False, rod_action_ready=True)
    action = cf.CoastalFishingAction()
    patrol = action._patrol_observations(Mock(), Mock(), vision, Mock(), patrol_only=True)
    assert patrol.hud(frame, check_popup=False) == PatrolHud(False, False, False)
    popup.assert_not_called()
    idle.assert_not_called()

    vision.tool_tab_ready = True
    vision.is_tool_visible.return_value = True
    vision.is_fishing_rod_equipped.return_value = False
    fishing = action._patrol_observations(Mock(), Mock(), vision, Mock(), patrol_only=False)
    assert fishing.hud(frame, check_popup=True) == PatrolHud(True, True, True)
    popup.assert_called_once_with(frame)
    idle.assert_called_once_with(vision, frame)

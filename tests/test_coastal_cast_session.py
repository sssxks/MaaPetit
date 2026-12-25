from dataclasses import replace
from unittest.mock import Mock, patch

import numpy as np

from maapetit.agent.action.coastal_patrol.session import PcCastSession
from maapetit.agent.action.coastal_patrol.state import CastStats
from maapetit.agent.coastal_vision import AimResult, FishShadow, resolve_coastal_cast_strategy
from maapetit.agent.fishing_shared import CastCaught, CastDurationReached, CastMiss, FallbackEatRecovered


def _session(io: Mock, strategy: str = "flick_cast") -> PcCastSession:
    io.runtime.stopped = False
    io.coastal.reticle_ready = False
    io.timed_stop.return_value = None
    io.tracker.last_ocean_mode = "ai_seg"
    io.tracker.record_aim_outcome.return_value = None
    spec = resolve_coastal_cast_strategy(strategy)
    return PcCastSession(
        runtime=io.runtime, adapter=io.adapter, coastal=io.coastal, fishing=io.fishing,
        observations=io.observations, strategy=spec, target_quality="all",
        motion_lead=False, adaptive_predict=True,
        independent_tracker=io.independent if spec.aim_engine == "independent" else None,
        stats=CastStats(), timed_stop=io.timed_stop, legacy_aim=io.aim,
        reel=io.reel, eat=io.eat, submit=io.submit, save_progress=io.save,
    )


FISH = FishShadow(640, 260, 500, 50, (620, 245, 40, 30), 130)


def test_recast_flushes_loss_with_original_frame_before_second_aim() -> None:
    io = Mock()
    session = _session(io)
    first = np.zeros((4, 4, 3), dtype=np.uint8)
    nearby = first.copy()
    moved = replace(FISH, cx=660)
    io.aim.return_value = AimResult("hit_cast", first, drop_xy=(640, 260))
    io.reel.side_effect = [CastMiss(frame=nearby, after_bite=True), CastCaught(name="月光鱼")]
    io.observations.retry_candidates.return_value = iter([moved])
    saved = []
    io.save.side_effect = lambda: saved.append((session.stats.casts, session.stats.hooked_lost, io.aim.call_count))

    result = session.fish_target(FISH, first, first, "left", io.tracker, retrying_range=False)
    assert result is not None and result.recast_used
    assert result.target is moved and result.frame is nearby
    assert saved == [(1, 1, 1)]
    assert session.stats.casts == 2 and session.stats.misses == 1
    assert [call.kwargs["cast_idx"] for call in io.reel.call_args_list] == [1, 2]
    assert io.aim.call_args.kwargs["initial_target"] is moved
    assert io.tracker.finish_flick.call_count == 2
    session.record_outcome(result)
    loss, catch = [call.kwargs for call in io.submit.call_args_list]
    assert loss["bite_outcome"] == "miss" and loss["target"] is FISH and loss["pre_aim_frame"] is first
    assert catch["catch_name"] == "月光鱼" and catch["target"] is moved and catch["pre_aim_frame"] is nearby


def test_independent_aim_refreshes_after_stamina_and_counts_only_release() -> None:
    io = Mock()
    session = _session(io, "independent_reticle")
    fallback = np.zeros((4, 4, 3), dtype=np.uint8)
    fresh = fallback.copy()
    moved = replace(FISH, cx=660)
    io.runtime.capture.return_value = fresh
    io.observations.retry_candidates.return_value = iter([moved])
    io.eat.return_value = FallbackEatRecovered(eaten=2, next_recoveries=1)
    io.reel.return_value = CastCaught()
    io.independent.confirm_cast_caught.return_value = None
    with patch("maapetit.agent.cast_aim_entry.aim_and_cast_reticle_v2") as aim:
        aim.side_effect = [AimResult("stamina", None), AimResult("hit_cast", fresh)]
        result = session.fish_target(FISH, fresh, fallback, "right", io.tracker, retrying_range=False)
    assert result is not None and result.target is moved
    assert session.stats.eats == 2 and session.stats.casts == 1
    assert io.eat.call_args.args[0] is fallback
    assert aim.call_args.kwargs["initial_target"] is moved
    assert aim.call_args.kwargs["session_tracker"] is io.independent
    assert io.reel.call_args.kwargs["tracker"] is io.tracker
    io.independent.confirm_cast_caught.assert_called_once_with()
    io.aim.assert_not_called()


def test_expired_target_never_starts_aim() -> None:
    io = Mock()
    session = _session(io)
    io.timed_stop.return_value = "no_catch_reached"
    frame = np.zeros((4, 4, 3), dtype=np.uint8)
    result = session.fish_target(FISH, frame, frame, "right", io.tracker, retrying_range=False)
    assert result is not None and isinstance(result.outcome, CastDurationReached)
    assert session.stats.casts == 0
    io.aim.assert_not_called()
    io.reel.assert_not_called()

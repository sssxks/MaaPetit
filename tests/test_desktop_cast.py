"""Exercise the PC host's actual native extension, including outcome translation."""

import pytest

from maapetit._native import DesktopEscape, DesktopVerify, FishingTarget
from maapetit.agent.action.coastal_patrol.casting import observe_reel
from maapetit.agent.fishing_shared import (
    CastCaught,
    CastDurationReached,
    CastEscaped,
    CastMiss,
    CastNetworkFailed,
    CastNetworkRecovered,
    CastStamina,
    CastStopped,
)


def released(*, retrying_range: bool = False) -> FishingTarget:
    cast = FishingTarget(retrying_range)
    assert cast.advance() == "aim"
    assert cast.aim("hit_cast", False, None) == "reel"
    return cast


def test_recovery_preserves_recast_and_only_reacquired_loss_is_saved():
    cast = released()
    assert observe_reel(cast, CastStamina(None)) == "eat"
    assert not cast.counted
    assert cast.ate(True, False) == "refresh"
    assert cast.found(True) == "aim"
    assert cast.aim("fallback_cast", False, None) == "reel"
    assert cast.reel("loss", has_frame=True) == "record"
    assert cast.counted and not cast.caught
    assert cast.advance() == "adapt"
    assert cast.advance() == "search"
    assert not cast.recast_used
    assert cast.found(True) == "save_loss"
    assert cast.recast_used
    assert cast.advance() == "aim"
    assert cast.aim("stamina", False, None) == "eat"
    assert cast.ate(True, False) == "refresh"
    assert cast.found(True) == "aim"
    assert cast.aim("hit_cast", False, None) == "reel"
    assert cast.reel("loss", has_frame=True) == "record"
    assert cast.advance() == "adapt"
    assert cast.advance() == "done"


@pytest.mark.parametrize("expired", [True, False])
def test_search_failure_or_deadline_keeps_final_loss_for_patrol(expired):
    cast = released()
    assert cast.reel("loss", has_frame=True) == "record"
    assert cast.advance() == "adapt"
    assert cast.advance() == "search"
    assert (cast.advance(expired=True) if expired else cast.found(False)) == "done"
    assert not cast.recast_used


def test_range_retry_and_frameless_losses_skip_search():
    for outcome in (CastMiss(), CastEscaped()):
        cast = released()
        assert observe_reel(cast, outcome) == "record"
        assert cast.advance() == "adapt"
        assert cast.advance() == "done"
    cast = released(retrying_range=True)
    assert cast.reel("loss", has_frame=True) == "record"
    assert cast.advance() == "adapt"
    assert cast.advance() == "done"


def test_interruption_preserves_catch_and_counts_stopped_reel():
    for outcome, stopped, action in (
        (CastStopped(), False, "stop"),
        (CastCaught(stopped=True), False, "done"),
        (CastCaught(), True, "done"),
        (CastMiss(), True, "stop"),
    ):
        cast = released()
        assert observe_reel(cast, outcome) == "record"
        assert cast.counted
        assert cast.caught == isinstance(outcome, CastCaught)
        assert cast.advance(stopped=stopped) == action


def test_unreleased_cancel_and_interruptions():
    for reason in ("duration_reached", "no_catch_reached"):
        assert FishingTarget(False).aim("cancelled", False, reason) == "deadline"
    cast = FishingTarget(False)
    assert cast.aim("cancelled", False, "out_of_range") == "record"
    assert not cast.counted
    assert cast.advance() == "adapt"
    assert cast.advance() == "done"
    assert FishingTarget(False).aim("hit_cast", True, None) == "stop"
    for outcome in (CastNetworkRecovered(), CastNetworkFailed("offline"), CastDurationReached()):
        cast = released()
        assert observe_reel(cast, outcome) == ("deadline" if isinstance(outcome, CastDurationReached) else "done")
        assert not cast.counted


def test_stamina_stop_and_target_lost():
    for recovered, stopped, action in ((True, True, "stop"), (False, False, "done"), (True, False, "refresh")):
        cast = FishingTarget(False)
        assert cast.aim("stamina", False, None) == "eat"
        assert cast.ate(recovered, stopped) == action
        if action == "refresh":
            assert cast.found(False) == "lost"
    cast = released()
    assert observe_reel(cast, CastStamina(None)) == "eat"
    assert cast.advance(expired=True) == "deadline"


def test_shifted_camera_rechecks_once_then_restores_only_on_failure():
    assert DesktopVerify().observe(False) == "rejected"
    for matched in (True, False):
        verify = DesktopVerify()
        assert verify.observe(True) == "shift"
        assert verify.observe(False) == "recheck"
        assert verify.observe(matched) == ("accepted" if matched else "restore")


def test_escape_requires_three_spaced_absences_after_grace_period():
    escape = DesktopEscape()
    assert not escape.due(107.49, 100)
    assert escape.due(107.5, 100)
    assert not escape.sample(False)
    assert not escape.due(107.94, 100)
    assert escape.due(108, 100)
    assert not escape.sample(True)
    for now in (108.5, 109, 109.5):
        assert escape.due(now, 100)
        assert escape.sample(False) == (now == 109.5)

"""Regression cases for the native session feedback and motion adapters."""
from dataclasses import replace
import math

import pytest

from maapetit.agent.flick_calibration import (
    FlickModel, FlickObservation, MotionContext, PondMotion, _remaining_fraction, _REST_SECONDS, _SWIM_SECONDS,
)
from maapetit.agent.pond_response import PondResponse


def test_windows_remain_live_after_native_updates():
    device = PondResponse()
    delays = device.latencies
    delays.extend([10., 9., 0.5, 0.1, 0.2, 0.3, 0.4])
    assert device.delay(1.) == 0.3
    delays.clear()
    assert device.delay(-1.) == -1.

    device.record_lock((3., 4.), True)
    locks = device.locks
    locks.append((5., False))
    assert device.margin() == 0.
    for _ in range(16):
        device.record_lock((-6., 8.), True)
    assert device.margin() == 10.
    assert list(locks) == [(10., True)] * 16


def test_packet_split_and_replacement_of_axis_evidence():
    device = PondResponse()
    device.observe_axis(-2, 100., -60, -12.)
    samples = device.axes[0]
    samples.extend([(100., 5.), (300., 2.), (300., 2.)])
    assert device._curve(0) == (100., 300., 5., 2.)
    assert device.command(-230.25, 0., 4., 4., 1) == (-460, 0)
    assert device.command(-230.26, 0., 4., 4., 1) is None
    for _ in range(16):
        device.observe_axis(0, 300., 60, 30.)
    assert device.command(-230.25, 0., 4., 4., 1) is None


def test_delay_preserves_short_window_order_with_unordered_samples():
    device = PondResponse()
    device.latencies.extend([0.3, math.nan, 0.1])
    assert math.isnan(device.delay(1.))
    device.latencies.extend([0.2, 0.4])
    assert device.delay(1.) == 0.1


def test_duration_boundaries_and_zero_horizon():
    assert _remaining_fraction(_SWIM_SECONDS, 14., 0.) == 1.
    assert _remaining_fraction(_REST_SECONDS, 6., 0.) == 0.
    assert _remaining_fraction(((0., 2.),), 1., -0.1) == 1.
    assert _remaining_fraction(((0., 2.),), 1., 2.) == 0.25
    with pytest.raises(ZeroDivisionError):
        _remaining_fraction(_SWIM_SECONDS, 0., 0.)


def test_zero_motion_with_history_keeps_partial_state_on_division_error():
    motion = PondMotion(velocity=(1., 2.), ahead=(1., 1.), horizon=0.3)
    with pytest.raises(ZeroDivisionError):
        motion.advance(FlickModel().snapshot(), (0., 0.), (5e-324, 0.), 0.25, min_speed=0., max_lead=52.)
    assert motion.velocity == (2e-323, 0.)
    assert motion.ahead == (0., 0.)
    assert motion.horizon == 0.3


def test_first_feedback_window_and_subclass_dispatch():
    class Capped(PondMotion):
        def advance(self, *args, max_lead, **kwargs):
            super().advance(*args, max_lead=min(max_lead, 3.), **kwargs)

    before = FlickObservation(1, 0., 1, (0., 0.), (200., 300.), "miss", True)
    trial = FlickModel().snapshot()
    trial.pending = MotionContext(before, (0, 0), 360., 720, 1., (0., 0.), True)
    device = PondResponse()
    device.latencies.append(0.4)
    for cls, expected in [(PondMotion, 20.), (Capped, 3.)]:
        motion = cls(last=before, device=device, first_at=0.)
        for dt, lead in [(0.8, expected), (math.nextafter(0.8, 1.), 0.)]:
            tracked = replace(motion)
            after = replace(before, frame_id=2, captured_at=dt, fish_xy=(230., 300.), reticle_state="hit")
            tracked.observe(trial, after, (-10., 0.), min_speed=26., max_lead=52.)
            assert tracked.last is after
            assert tracked.device is device
            assert tracked.ahead == (lead, 0.)

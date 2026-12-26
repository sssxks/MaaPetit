"""Regression cases for the native session feedback and motion adapters."""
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

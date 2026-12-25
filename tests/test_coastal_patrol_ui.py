from types import SimpleNamespace
from unittest.mock import Mock

import numpy as np
import pytest

from maapetit.agent.action.coastal_patrol import ui
from maapetit.agent.network_recovery import NetworkOk, NetworkRecovered
from maapetit.agent.stamina import StaminaReady


@pytest.fixture
def host(monkeypatch):
    monkeypatch.setattr(ui, "pitch_to_top_down", Mock())
    monkeypatch.setattr(ui, "dismiss_fishing_blocking_popup", Mock())
    monkeypatch.setattr(ui, "retract_cast_and_wait", Mock())
    frame = np.zeros((2, 2, 3), np.uint8)
    runtime = Mock(stopped=False)
    runtime.capture.return_value = frame
    obs = Mock()
    obs.dialogue.return_value = obs.incoming_call.return_value = None
    obs.popup.return_value = obs.idle.return_value = obs.cast_active.return_value = False
    obs.hud.return_value = SimpleNamespace(hidden=True, popup=False, rod_occluded=False)
    return ui.PcPatrolUi(
        runtime=runtime, adapter=Mock(), vision=Mock(), observations=obs, network=Mock(),
        patrol_only=False, pause=Mock(), brake=Mock(), dismiss_map=Mock(return_value=False),
        stamina=Mock(side_effect=lambda f: StaminaReady(f, released=True)),
    )


def test_repeated_dialogue_escalates_before_hunger(host):
    host.observations.dialogue.return_value = SimpleNamespace(kind="bubble")
    ui.dismiss_fishing_blocking_popup.return_value = True, None
    frame = host.runtime.capture()
    assert [host.inspect(frame, n) for n in range(4)] == [
        ui.Interruption.SKIPPED, ui.Interruption.SKIPPED, ui.Interruption.DIALOGUE_POPUP, ui.Interruption.SKIPPED,
    ]
    assert host.runtime.press_key.call_count == 3
    ui.dismiss_fishing_blocking_popup.assert_called_once_with(host.runtime, frame)
    host.stamina.assert_not_called()


def test_incoming_call_throttle_and_stop(host):
    host.observations.incoming_call.return_value = (12, 34)
    host.observations.hud.return_value = SimpleNamespace(hidden=False, popup=False, rod_occluded=False)
    frame = host.runtime.capture()
    assert host.inspect(frame, 2) is ui.Interruption.CALL
    host.runtime.click.assert_called_once_with(12, 34, post_delay=0.45, hold_alt=True)
    assert host.inspect(frame, 3.49).hud is ui.HudStatus.CLEAR
    host.runtime.stopped = True
    assert host.inspect(frame, 3.5) is ui.Interruption.STOPPED
    ui.pitch_to_top_down.assert_called_once()


def test_blurred_rod_requires_four_frames_then_checks_fresh_hunger(host):
    host.observations.hud.return_value = SimpleNamespace(hidden=False, popup=False, rod_occluded=True)
    host.observations.idle.return_value = True
    fresh = host.runtime.capture()
    frame = fresh.copy()
    ui.dismiss_fishing_blocking_popup.return_value = False, fresh
    for n in range(3):
        assert host.inspect(frame, n).hud is ui.HudStatus.CLEAR
    host.brake.assert_not_called()
    result = host.inspect(frame, 3)
    assert result.hud is ui.HudStatus.IDLE_AFTER_DISMISS
    assert result.stamina.frame is fresh and result.stamina.released
    host.brake.assert_called_once_with(frame, 3)
    assert host.inspect(frame, 4).hud is ui.HudStatus.CLEAR


def test_hidden_hud_requires_positive_cast_evidence(host):
    frame = host.runtime.capture()
    ui.dismiss_fishing_blocking_popup.return_value = False, frame
    assert isinstance(host.inspect(frame, 1), ui.UnknownOverlay)
    ui.retract_cast_and_wait.assert_not_called()
    host.observations.cast_active.return_value = True
    host.patrol_only = True
    assert host.inspect(frame, 2) is ui.Interruption.PATROL_WAIT
    ui.retract_cast_and_wait.assert_not_called()
    host.patrol_only = False
    assert host.inspect(frame, 3) is ui.Interruption.RETRACTED
    ui.retract_cast_and_wait.assert_called_once()
    host.stamina.assert_not_called()


def test_unknown_overlay_checks_network_before_recovery(host, monkeypatch):
    recover = Mock(return_value=False)
    monkeypatch.setattr(ui, "recover_unknown_fishing_overlay", recover)
    monkeypatch.setattr(ui, "ensure_fishing_rod_equipped", Mock(return_value=True))
    frame = host.runtime.capture()
    reconnect = NetworkRecovered(frame, 1)
    host.network.check_and_recover.side_effect = [reconnect, NetworkOk(frame)]
    assert host.recover(ui.UnknownOverlay(frame)) is reconnect
    assert host.network.check_and_recover.call_args.kwargs["force_ocr"]
    recover.assert_not_called()
    assert host.recover(ui.UnknownOverlay(frame)) is ui.Interruption.BLOCKED
    recover.assert_called_once()


def test_transient_overlay_uses_only_the_rechecked_frame_for_stamina(host):
    initial = np.ones_like(host.runtime.capture.return_value)
    host.observations.idle.return_value = True
    result = host.inspect(initial, 1)
    assert result.hud is ui.HudStatus.TRANSIENT
    assert result.stamina.frame is host.runtime.capture.return_value


def test_dialogue_or_stop_during_recheck_prevents_stamina_input(host):
    frame = host.runtime.capture.return_value
    host.observations.dialogue.side_effect = [None, SimpleNamespace(kind="bubble"), None]
    assert host.inspect(frame, 1) is ui.Interruption.PATROL_WAIT
    host.runtime.sleep.side_effect = lambda _: setattr(host.runtime, "stopped", True)
    assert host.inspect(frame, 2) is ui.Interruption.STOPPED
    host.runtime.capture.assert_called_once()
    host.stamina.assert_not_called()

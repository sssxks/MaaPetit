from types import SimpleNamespace
from unittest.mock import Mock, patch

import cv2
import numpy as np
import pytest

from android.adb_phone import BUTTON, Phone
from android.coastal import Cast, observe
from maapetit._native import (
    RED_HOLD_S,
    RED_RELEASE_S,
    BiteWait,
    FishingCast,
    FishingHud,
    FishingReel,
)


@pytest.fixture
def phone():
    with patch("android.adb_phone.subprocess.check_output", return_value="test-device"):
        return Phone("adb")


def test_focus_loss_blocks_drag_but_allows_release(phone):
    active = "cur=2400x1080 app=2400x1080\nmCurrentFocus=Window{123 u0 com.HoYoverse.Planet/Game}"
    switched = active.replace("com.HoYoverse.Planet", "other.app")
    with (
        patch(
            "android.adb_phone.subprocess.check_output", side_effect=[active, switched]
        ),
        patch("android.adb_phone.subprocess.run") as send,
    ):
        phone.touch(BUTTON)
        with pytest.raises(RuntimeError):
            phone.touch((2100, 800))
        phone.touch(None)
        assert [call.args[0][-3] for call in send.call_args_list] == ["DOWN", "UP"]


def frame(*, ready=False, bite=False, reel=False, red=False):
    image = np.zeros((576, 1280, 3), np.uint8)
    white = (255, 255, 255)
    if ready:
        cv2.line(image, (1120, 452), (1128, 428), white, 4)
        cv2.line(image, (1128, 428), (1152, 412), white, 4)
        cv2.circle(image, (1162, 286), 27, white, 4)
    if bite:
        icon = cv2.imread("resource/image/fishing/bite_icon.png")
        image[100:120, 100:120] = cv2.resize(icon, (20, 20))
    if reel:
        cv2.circle(image, (1138, 419), 20, white, 6)
    if red:
        cv2.line(image, (300, 200), (500, 200), (45, 45, 255), 2)
    return image


def test_desktop_and_touch_follow_the_same_hook_and_red_pulses():
    desktop = BiteWait(24.0)
    touch = FishingCast()
    ready = observe(frame(ready=True))
    assert touch.step(0, ready, False, 0, fish=True) == "aim"
    assert touch.step(1200, ready, True, 1200, hit=True) == "release"
    assert desktop.step(2.0, False, True) == "wait"
    assert touch.step(3200, ready, False, 2000) == "wait"
    hook = observe(frame(bite=True))
    assert desktop.step(2.1, hook.bite, False) == "hook"
    assert touch.step(3300, hook, False, 2100) == "hold"

    reel = FishingReel()
    safe = observe(frame(reel=True))
    red = observe(frame(reel=True, red=True))
    for elapsed, held, hud, expected in [
        (1300, 1300, safe, "hold"),
        (1400, 1400, red, "entry"),
        (1545, 100, red, "hold"),
        (1605, 160, red, "pulse"),
        (1840, 190, safe, "hold"),
    ]:
        decision = reel.sample(elapsed / 1000, hud.red, held / 1000, RED_HOLD_S, None)
        assert decision == expected
        mobile = touch.step(3300 + elapsed, hud, True, held)
        assert mobile == ("hold" if decision == "hold" else "rest")
        if mobile == "rest":
            delay = round(RED_RELEASE_S * 1000)
            assert touch.step(3300 + elapsed + delay - 1, hud, False, delay - 1) == "rest"
            assert touch.step(3300 + elapsed + delay, hud, False, delay) == "hold"
    assert reel.events == 1
    assert not reel.observe_idle(True)
    assert touch.step(5300, ready, True, 350) == "rest"
    assert reel.observe_idle(True)
    assert touch.step(5400, ready, False, 100) == "finished"


def test_hud_rejects_invalid_layout():
    with pytest.raises(ValueError):
        FishingHud(frame().tobytes())
    with pytest.raises(ValueError):
        observe(frame().transpose(1, 0, 2))


@pytest.fixture
def game(phone):
    with (
        patch.object(phone, "check_game") as check,
        patch("android.adb_phone.subprocess.run") as send,
        patch("android.coastal.get_fish_detector") as detector,
        patch("android.coastal.CoastalVision") as vision,
        patch("android.coastal.sleep"),
        patch("android.coastal.now_ms") as clock,
    ):
        detector.return_value.detect.return_value = [SimpleNamespace(cx=600, cy=300)]
        ring = vision.return_value.detect_cast_reticle
        ring.return_value = SimpleNamespace(state="hit", cx=600, cy=300)
        clock.return_value = 0
        read = Mock()
        yield SimpleNamespace(
            cast=Cast(phone, read),
            read=read,
            send=send,
            check=check,
            clock=clock,
            ring=ring,
            fish=detector.return_value.detect,
        )


@pytest.mark.parametrize("case", ["probe", "no_fish", "not_ready", "lost_ready"])
def test_preflight_never_touches(game, case):
    if case == "no_fish":
        game.fish.return_value = []
    game.read.side_effect = [frame(ready=case != "not_ready"), frame()]
    game.cast.run(case != "probe", None)
    game.send.assert_not_called()
    assert game.read.call_count == (2 if case == "lost_ready" else 1)


@pytest.mark.parametrize("hooked", [False, True])
def test_capture_failure_releases_touch(game, hooked):
    frames = [frame(ready=True), frame(ready=True)]
    if hooked:
        frames.extend([frame(), frame(bite=True)])
    game.read.side_effect = [*frames, EOFError()]
    with pytest.raises(EOFError):
        game.cast.run(True, None)
    assert [c.args[0][-3] for c in game.send.call_args_list] == ["DOWN", "UP"] * (
        2 if hooked else 1
    )


def test_idle_after_cast_stops_before_stale_bite(game, capsys):
    ready = frame(ready=True)
    game.read.side_effect = [ready, ready, frame(), ready, ready, ready, frame(bite=True)]
    game.clock.side_effect = [0, 0, 1200, 1200, 3000, 3100, 3200]
    game.cast.run(True, None)
    assert [c.args[0][-3] for c in game.send.call_args_list] == ["DOWN", "UP"]
    assert "鱼竿已收回" in capsys.readouterr().out


def test_late_bite_does_not_press_again(game, tmp_path, capsys):
    ready = frame(ready=True)
    game.read.side_effect = [ready, ready, frame(), frame(bite=True)]
    game.clock.side_effect = [0, 0, 7000, 7000, 31000]
    game.ring.return_value = None
    result = tmp_path / "result.png"
    game.cast.run(True, result)
    assert [c.args[0][-3] for c in game.send.call_args_list] == ["DOWN", "UP"]
    assert "等待咬钩超时" in capsys.readouterr().out
    assert not result.exists()


@pytest.mark.parametrize(("first_red_ms", "release_ms"), [(60, 160), (100, 100)])
def test_cast_adjust_tension_and_evidence(game, tmp_path, capsys, first_red_ms, release_ms):
    game.ring.side_effect = [
        SimpleNamespace(state="miss", cx=500, cy=200),
        SimpleNamespace(state="hit", cx=600, cy=300),
    ]
    ready = frame(ready=True)
    tension = frame(reel=True, red=True)
    tension[285:375, :240] = 123

    sent_at = []

    def sent(*args, **kwargs):
        sent_at.append(game.clock.return_value)
        game.clock.return_value += 300

    game.send.side_effect = sent
    frames = iter(
        [
            ready,
            ready,
            frame(),
            frame(),
            frame(),
            frame(bite=True),
            tension,
            tension,
            frame(reel=True),
            frame(),
            frame(),
            *[frame()] * 10,
        ]
    )

    def read():
        image = next(frames)
        elapsed = first_red_ms if image is tension and game.clock.return_value == sent_at[3] + 300 else 100
        game.clock.return_value += elapsed
        return image

    game.read.side_effect = read
    result = tmp_path / "result.png"
    game.cast.run(True, result)
    events = [c.args[0][-3:] for c in game.send.call_args_list]
    assert events[1] == ["MOVE", "2194", "851"]
    assert [e[0] for e in events] == ["DOWN", "MOVE", "UP", "DOWN", "UP", "DOWN", "UP"]
    # Count from completed DOWN. First red at 60 ms is too early for entry relief,
    # so wait for the 160 ms pulse. First red at 100 ms releases immediately.
    assert sent_at[4] - sent_at[3] == 300 + release_ms
    assert "收线结束 finished" in capsys.readouterr().out
    assert game.check.call_count == 14
    sheet = cv2.imread(str(result))
    # Earlier release advances the fake transport clock across another 250 ms sampling point.
    samples = 15 if release_ms == 100 else 14
    assert sheet.shape == (samples * 90, 240, 3)
    assert np.all(sheet[:90] == 123)

from unittest.mock import patch

import pytest

from android.adb_phone import BUTTON, Phone
from android.coastal import Cast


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


def test_reel_releases_when_capture_fails(phone):
    def stopped():
        raise EOFError

    with (
        patch.object(phone, "check_game"),
        patch("android.adb_phone.subprocess.run") as send,
        patch("android.coastal.get_fish_detector"),
    ):
        with pytest.raises(EOFError):
            Cast(phone, stopped).reel(None)
        assert [call.args[0][-3] for call in send.call_args_list] == ["DOWN", "UP"]

"""Resident OCR boundaries and ledger identity through the real PyO3 adapter."""
from __future__ import annotations

import numpy as np
import pytest

from maapetit.agent import harvest_vision as vision
from maapetit.agent.img_types import OCRHit


def test_unicode_controls_and_radiant_label_survive_ocr_splitting():
    hits = [
        OCRHit("  Crab (Radİant) ×1\x1c", (175, 399, 152, 24)),
        OCRHit("\x1fReceıved\x1cStrawberry", (70, 398, 100, 24)),
    ]
    rows, raw, bottom = vision.extract_creature_toast_rows(hits)
    assert raw == "Receıved\x1cStrawberryCrab (Radİant) ×1"
    assert len(rows) == 1 and rows[0] is bottom
    assert bottom is not None and bottom.name == "草莓蟹" and bottom.is_radiant
    dialogue = vision.extract_creature_dialogue_info(["第一次抓到\x1c了草莓蟹！"])
    assert dialogue is not None and dialogue.name == bottom.name and dialogue.is_new


def test_friend_threshold_uses_half_pixels_but_slot_uses_integer_center():
    main = OCRHit("草莓蟹", (70, 391, 84, 24))
    friend = OCRHit("好友", (72, 409, 48, 12), 0.35)
    upper = OCRHit("獨角仙", (70, 370, 84, 23))
    rows, raw, bottom = vision.extract_creature_toast_rows([friend, main, upper])
    assert [r.name for r in rows] == ["独角仙"]
    assert raw == "__friend__:草莓蟹" and bottom is None
    # 11.5 px below the main line falls short of the 12 px friend cutoff.
    near = OCRHit("好友", (72, 409, 48, 11), 0.35)
    rows, _, _ = vision.extract_creature_toast_rows([near, main, upper])
    assert [r.name for r in rows] == ["独角仙", "草莓蟹"]


class Runtime:
    capture_vertical_scale = 1.0

    def __init__(self):
        self.calls = 0
        self.response = None

    def ocr(self, **kwargs):
        self.calls += 1
        if self.response is None:
            raise RuntimeError("OCR unavailable")
        return self.response


def test_ocr_failure_commits_toast_but_retries_bubble(monkeypatch):
    monkeypatch.setattr(vision, "score_catch_toast_frame", lambda *a, **kw: 1.0)
    monkeypatch.setattr(vision, "classify_catch_toast_rarity", lambda *a, **kw: ("normal", 1.0))
    monkeypatch.setattr(vision, "is_friend_catch_toast", lambda *a, **kw: False)
    frame = np.full((720, 1280, 3), 230, dtype=np.uint8)
    runtime = Runtime()
    watcher = vision.ResidentHarvestWatcher()
    with pytest.raises(RuntimeError, match="OCR unavailable"):
        watcher.observe_toast(runtime, frame, 0.0)
    assert watcher.observe_toast(runtime, frame, 0.3) == []
    assert runtime.calls == 1
    with pytest.raises(RuntimeError, match="OCR unavailable"):
        watcher.observe_dialogue(runtime, frame, 0.4, dialogue_sig="bubble")
    runtime.response = [
        OCRHit("獨角仙！", (590, 546, 120, 24)),
        OCRHit("第一次抓到了", (390, 550, 170, 24)),
    ]
    event = watcher.observe_dialogue(runtime, frame, 0.5, dialogue_sig="bubble", sig_changed=False)
    assert event is not None and event.mode == "record"
    assert event.observation.name == "独角仙" and event.observation.is_new
    owner = event.observation.origin
    assert owner is not None
    owner.session_id = "old"
    watcher.bind_session_account("old", "A")
    assert watcher.observe_dialogue(runtime, frame, 0.6, dialogue_sig="bubble", sig_changed=False) is None
    assert runtime.calls == 3
    runtime.response = [OCRHit("第一次抓到了独角仙的焕彩个体！", (390, 550, 350, 24))]
    upgrade = watcher.observe_dialogue(runtime, frame, 6.5)
    assert upgrade is not None and upgrade.mode == "upgrade"
    assert upgrade.observation.is_radiant and not upgrade.observation.is_new
    assert upgrade.observation.origin is owner and owner.account_key == "A"


@pytest.mark.parametrize("dtype", [np.uint8, np.uint16, np.float32, np.float64])
def test_mask_on_strided_frames_and_color_thresholds(dtype):
    frame = np.zeros((454, 640, 3), dtype=dtype)[:, ::2]
    frame[326, 64:72:2] = [(185, 230, 210), (185, 231, 210), (184, 184, 184), (255, 255, 255)]
    mask = vision._compute_toast_text_mask(frame)
    assert mask is not None and mask.shape == (64, 128)
    assert mask[0, :4].tolist() == [True, False, False, True]
    assert vision._compute_toast_text_mask(frame[:-1]) is None

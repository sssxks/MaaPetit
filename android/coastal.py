"""Single-cast field test. Run from the repository root with python -m android.coastal."""

import argparse
from collections.abc import Callable
from pathlib import Path
from time import monotonic, sleep

import cv2
import numpy as np

from android.adb_phone import BUTTON, Phone
from maapetit._native import FishingReel
from maapetit.agent.coastal_ai import get_fish_detector
from maapetit.agent.coastal_vision import CoastalVision
from maapetit.agent.fishing_vision import FishingVision
from maapetit.agent.img_types import Frame


def view(frame: Frame) -> Frame:
    # Existing detectors use a 16:9 viewport. Touch HUD probes use the full 20:9 frame.
    return cv2.resize(frame[:, 128:1152], (1280, 720))


def button_pixels(frame: Frame) -> int:
    return int(np.count_nonzero(frame[394:446, 1114:1166].min(2) > 165))


def ready(frame: Frame) -> bool:
    tool = np.count_nonzero(frame[265:305, 1142:1182].min(2) > 165)
    return tool > 700 and 300 < button_pixels(frame) < 650


class Cast:
    def __init__(self, phone: Phone, read: Callable[[], Frame]):
        self.phone = phone
        self.read = read
        detector = get_fish_detector()
        if detector is None:
            raise RuntimeError("无法加载鱼影检测模型")
        self.fish = detector
        self.coast = CoastalVision()
        self.vision = FishingVision()

    def aim(self) -> bool:
        x, y = BUTTON
        self.phone.touch(BUTTON)
        try:
            sleep(1.15)
            for _ in range(10):
                scene = view(self.read())
                ring = self.coast.detect_cast_reticle(scene)
                if ring and ring.state == "hit":
                    return True
                fish = self.fish.detect(scene)
                if ring and fish:
                    target = min(
                        fish,
                        key=lambda t: (t.cx - ring.cx) ** 2 + (t.cy - ring.cy) ** 2,
                    )
                    # Calibrated drag in physical pixels per viewport pixel.
                    x = max(1910, min(2350, round(x + (target.cx - ring.cx) * 0.59)))
                    y = max(530, min(971, round(y + (target.cy - ring.cy) * 0.61)))
                    self.phone.touch((x, y))
                sleep(0.47)
            return False
        finally:
            self.phone.touch(None)

    def reel(self, crops: list[Frame] | None) -> str:
        reel = FishingReel()
        self.phone.touch(BUTTON)
        start = changed = monotonic()
        try:
            while True:
                frame = self.read()
                red = self.vision.detect_red_line(view(frame)) is not None
                held = self.phone.point is not None
                now = monotonic()
                # Short encounters may skip the reel HUD altogether.
                if (
                    crops is not None
                    and now - start < 2
                    and now - start >= len(crops) * 0.25
                ):
                    crops.append(frame[285:375, :240].copy())
                action = reel.update(
                    int((now - start) * 1000),
                    button_pixels(frame) > 1000,
                    red,
                    held,
                    int((now - changed) * 1000),
                )
                if action not in ("hold", "rest"):
                    return action
                if (action == "hold") != held:
                    self.phone.touch(BUTTON if action == "hold" else None)
                    changed = monotonic()
        finally:
            self.phone.touch(None)

    def run(self, cast: bool, result: Path | None):
        frame = self.read()
        fish = self.fish.detect(view(frame))
        print(f"鱼影 {len(fish)}，鱼竿就绪 {ready(frame)}", flush=True)
        if not cast or not fish or not ready(frame):
            return
        if not ready(self.read()):
            return
        print("准星命中" if self.aim() else "准星未确认，等待实际咬钩", flush=True)
        deadline = monotonic() + 24
        while monotonic() < deadline:
            if self.vision.detect_bite(view(self.read())):
                print("咬钩", flush=True)
                crops: list[Frame] = []
                status = self.reel(crops if result else None)
                print(f"收线结束 {status}，请以游戏获得提示为准", flush=True)
                if result:
                    for _ in range(10):
                        sleep(0.25)
                        self.phone.check_game()
                        crops.append(self.read()[285:375, :240].copy())
                    with result.open("xb") as output:
                        output.write(
                            cv2.imencode(".png", np.vstack(crops))[1].tobytes()
                        )
                return
        print("等待咬钩超时，请检查是否需要手动收竿")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--adb", default="adb")
    parser.add_argument("--cast", action="store_true", help="有鱼且鱼竿就绪时抛一次竿")
    parser.add_argument(
        "--result", type=Path, help="将收线后的获得提示区域保存为 PNG，不覆盖已有文件"
    )
    args = parser.parse_args()
    if args.result and args.result.exists():
        parser.error("结果文件已存在")
    phone = Phone(args.adb)
    with phone.stream() as read:
        Cast(phone, read).run(args.cast, args.result)


if __name__ == "__main__":
    main()

"""Single-cast field test. Run from the repository root with python -m android.coastal."""

import argparse
from collections.abc import Callable
from pathlib import Path
from time import monotonic_ns, sleep

import cv2
import numpy as np

from android.adb_phone import BUTTON, Phone
from maapetit._native import FishingCast, FishingHud
from maapetit.agent.coastal_ai import get_fish_detector
from maapetit.agent.coastal_vision import CastReticle, CoastalVision
from maapetit.agent.img_types import Frame


def view(frame: Frame) -> Frame:
    # Existing detectors use a 16:9 viewport. Touch HUD probes use the full 20:9 frame.
    return cv2.resize(frame[:, 128:1152], (1280, 720))


def observe(frame: Frame) -> FishingHud:
    if frame.shape != (576, 1280, 3) or frame.dtype != np.uint8:
        raise ValueError("expected a 1280x576 BGR frame")
    return FishingHud(cv2.cvtColor(frame, cv2.COLOR_BGR2BGRA).tobytes())


def now_ms() -> int:
    return monotonic_ns() // 1_000_000


class Cast:
    def __init__(self, phone: Phone, read: Callable[[], Frame]):
        self.phone = phone
        self.read = read
        detector = get_fish_detector()
        if detector is None:
            raise RuntimeError("无法加载鱼影检测模型")
        self.fish = detector
        self.coast = CoastalVision()

    def adjust(self, centers: list[tuple[float, float]], ring: CastReticle) -> None:
        point = self.phone.point
        if point is None:
            return
        target = FishingCast.drag(point, (ring.cx, ring.cy), centers)
        if target is not None:
            self.phone.touch(target)

    def save_result(self, result: Path, crops: list[Frame]) -> None:
        for _ in range(10):
            sleep(0.25)
            self.phone.check_game()
            crops.append(self.read()[285:375, :240].copy())
        with result.open("xb") as output:
            output.write(cv2.imencode(".png", np.vstack(crops))[1].tobytes())

    def run(self, cast: bool, result: Path | None) -> None:
        frame = self.read()
        ready = observe(frame).ready
        fish = self.fish.detect(view(frame))
        print(f"鱼影 {len(fish)}，鱼竿就绪 {ready}", flush=True)
        if not cast or not ready or not fish:
            return

        core = FishingCast()
        # Confirm readiness on a fresh frame after potentially slow fish detection.
        hud = observe(self.read())
        action = core.step(now_ms(), hud, False, 0, fish=bool(fish))
        if action != "aim":
            return

        crops: list[Frame] = []
        hooked: int | None = None
        try:
            self.phone.touch(BUTTON)
            changed = now_ms()
            sleep(1.15)
            while True:
                frame = self.read()
                hud = observe(frame)
                scene = view(frame) if action in ("aim", "adjust") else None
                ring = (
                    self.coast.detect_cast_reticle(scene) if scene is not None else None
                )
                centers = (
                    [(f.cx, f.cy) for f in self.fish.detect(scene)]
                    if scene is not None and ring is not None else []
                )
                hit = (
                    ring is not None and ring.state == "hit"
                    and FishingCast.aligned((ring.cx, ring.cy), centers)
                )
                point = self.phone.point
                now = now_ms()
                if (
                    result
                    and hooked is not None
                    and len(crops) * 250 <= now - hooked < 2000
                ):
                    # Short encounters may skip the reel HUD altogether.
                    crops.append(frame[285:375, :240].copy())
                action = core.step(now, hud, point is not None, now - changed, hit=hit)
                if action == "adjust":
                    if ring is not None and scene is not None:
                        self.adjust(centers, ring)
                        if self.phone.point != point:
                            changed = now_ms()
                    sleep(0.47)
                elif action == "wait":
                    continue
                elif action in ("release", "hold", "rest"):
                    target = BUTTON if action == "hold" else None
                    if target != point:
                        self.phone.touch(target)
                        changed = now_ms()
                    if action == "release":
                        print(
                            "准星命中" if hit else "准星未确认，等待实际咬钩",
                            flush=True,
                        )
                    elif action == "hold" and hooked is None:
                        hooked = changed
                        print("咬钩", flush=True)
                elif action == "cancelled":
                    print("鱼竿已收回，未等到咬钩")
                    return
                elif action == "no_bite":
                    print("等待咬钩超时，请检查是否需要手动收竿")
                    return
                else:
                    break
        finally:
            self.phone.touch(None)

        print(f"收线结束 {action}，请以游戏获得提示为准", flush=True)
        if result:
            self.save_result(result, crops)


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

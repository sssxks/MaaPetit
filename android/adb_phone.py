"""ADB transport for the 2400×1080 landscape game layout."""

import subprocess
from contextlib import contextmanager
from queue import Empty, Queue
from threading import Thread

import numpy as np

from maapetit._native import ROD_BUTTON
from maapetit.agent.img_types import Frame

BUTTON = ROD_BUTTON


class Phone:
    def __init__(self, adb: str):
        serial = subprocess.check_output(
            [adb, "get-serialno"], text=True, timeout=5
        ).strip()
        self.command = [adb, "-s", serial]
        self.point: tuple[int, int] | None = None

    def check_game(self):
        window = subprocess.check_output(
            [*self.command, "shell", "dumpsys window | grep -E 'mCurrentFocus|cur='"],
            text=True,
            timeout=4,
        )
        focused = any(
            "mCurrentFocus=" in line and " com.HoYoverse.Planet/" in line
            for line in window.splitlines()
        )
        if not focused or "cur=2400x1080" not in window.split():
            raise RuntimeError("需要在前台打开星布谷地，横屏分辨率 2400×1080")

    def touch(self, point: tuple[int, int] | None):
        if point == self.point:
            return
        if point is None:
            action = "UP"
        else:
            self.check_game()
            action = "DOWN" if self.point is None else "MOVE"
        x, y = point or self.point or BUTTON
        if point is not None:
            self.point = point
        subprocess.run(
            [*self.command, "shell", "input", "motionevent", action, str(x), str(y)],
            check=True,
            timeout=3,
        )
        self.point = point

    @contextmanager
    def stream(self):
        self.check_game()
        record = [
            *self.command,
            "exec-out",
            "screenrecord",
            "--output-format=h264",
            "--size",
            "1280x576",
            "--bit-rate",
            "6000000",
            "--time-limit",
            "90",
            "-",
        ]
        decode = [
            "ffmpeg",
            "-loglevel",
            "error",
            "-probesize",
            "32",
            "-analyzeduration",
            "0",
            "-flags",
            "low_delay",
            "-threads",
            "1",
            "-f",
            "h264",
            "-i",
            "pipe:0",
            "-pix_fmt",
            "bgr24",
            "-f",
            "rawvideo",
            "pipe:1",
        ]
        with subprocess.Popen(record, stdout=subprocess.PIPE) as source:
            try:
                with subprocess.Popen(
                    decode, stdin=source.stdout, stdout=subprocess.PIPE
                ) as decoder:
                    assert source.stdout and decoder.stdout
                    source.stdout.close()
                    frames = Frames()
                    reader = Thread(
                        target=frames.read, args=(decoder.stdout,), daemon=True
                    )
                    reader.start()
                    try:
                        yield frames.next
                    finally:
                        decoder.kill()
                        reader.join(timeout=2)
            finally:
                source.kill()
                self.touch(None)


class Frames:
    def __init__(self):
        self.queue: Queue[Frame] = Queue(maxsize=1)

    def read(self, pipe):
        size = 1280 * 576 * 3
        while len(raw := pipe.read(size)) == size:
            # Drop stale video while the controller is waiting for a drag to settle.
            try:
                self.queue.get_nowait()
            except Empty:
                pass
            self.queue.put(np.frombuffer(raw, np.uint8).reshape(576, 1280, 3))

    def next(self) -> Frame:
        try:
            return self.queue.get(timeout=2)
        except Empty as exc:
            raise RuntimeError("手机视频流中断") from exc

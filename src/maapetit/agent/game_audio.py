"""Game audio capture shared by audio-driven features.

`GameAudioCapture` records what the game plays through WASAPI loopback and hands out
mono 48 kHz blocks of 20 ms. petit-audio owns the WASAPI stream, converts packets
and tracks the stream clock on the capture thread.

Sources
-------
- ``"process"``: only the game (process loopback through `ActivateAudioInterfaceAsync`
  in its "include process tree" mode, Windows 10 version 2004 (build 19041) or later).
  Music, voice chat and notification sounds from other programs are not captured.
  In tests it covered the target process and its direct children, not grandchildren.
  It paused for 25 to 80 ms when the target's first stream started or its last one ended. When the target
  exits, the stream keeps delivering silence: watch the game process yourself.
- ``"system"``: the default playback device, that is everything the user hears. Used
  when no process id is given, and as the fallback when process loopback cannot be
  opened. ``system_fallback=False`` rules it out in both cases: `start()` then fails.
  A later change of the default device is not followed.

Block contract
--------------
- ``samples``: `BLOCK_SAMPLES` (960) mono float64 samples at `SAMPLE_RATE` (48 kHz),
  clipped to [-1, 1]. They are the mean of all channels, so stereo sound is 12 dB
  lower on a 7.1 device: use relative levels. The array is read-only because every
  reader gets the same object.
- ``index``: counts blocks from 0 and never repeats.
- ``position``: stream position of the first sample, in 48 kHz samples. Within one run
  of continuous audio consecutive blocks are exactly 960 apart; across a gap it jumps
  by the missing time. Use it for sample arithmetic.
- ``t``: `time.perf_counter()` time of the first sample, taken from the audio engine's
  QPC stamps and smoothed; it only ever increases. Within a stream, time differences
  between blocks are right to tens of microseconds. The offset to the sound leaving
  the speakers is unknown and differs by device and source (process loopback stamps
  the same sound 9 to 19 ms later than system loopback, fixed while both streams
  run), so calibrate once per session when absolute alignment with frames or key
  presses matters. The agent's frame times use `time.monotonic()`, a different clock:
  take the times to compare with `time.perf_counter()`.
- ``gap``: this block starts a run: the capture started, the source stopped delivering
  audio for a while, or data was lost. No silence is invented for missing audio, and
  the incomplete block before a gap (under 20 ms) is dropped. A pause under 30 ms is
  only certain three packets later: until then up to 20 ms of audio go out with times
  early by the length of the pause.

Threading
---------
One capture thread sleeps on the stream's WASAPI event, wakes once per audio packet
(typically every 10 ms) and keeps the last ``history_sec`` seconds in a ring. Readers
(`AudioReader`) are independent cursors, safe to use from any thread. `start()` and
`stop()` belong to the owner. Capture errors never propagate to callers: the capture
stops and `error` says why.

Usage::

    from maapetit.agent.game_audio import GameAudioCapture, window_process_id

    with GameAudioCapture(window_process_id(hwnd)) as capture:
        if capture.start(stopped=stopped):
            reader = capture.reader()
            while capture.running and not stopped():
                for block in reader.read(timeout=0.05):
                    handle(block.samples, block.position, block.t)
        if capture.error:
            log(capture.error)

Run ``python -m maapetit.agent.game_audio --help`` for a self-check on this machine.
"""
from __future__ import annotations

from collections import deque
from collections.abc import Callable
from dataclasses import dataclass
import itertools
import logging
import math
import sys
import threading
import time
from typing import Literal

import numpy as np
from numpy.typing import NDArray

from maapetit import _native

_LOG = logging.getLogger(__name__)

SAMPLE_RATE = 48_000
BLOCK_SAMPLES = 960
BLOCK_SEC = BLOCK_SAMPLES / SAMPLE_RATE
# Microsoft lists build 20348 for AUDIOCLIENT_ACTIVATION_PARAMS, but process loopback
# works from Windows 10 2004 (19041) in practice. Match OBS and fall back to system
# loopback by default if activation or opening the stream fails.
PROCESS_LOOPBACK_MIN_BUILD = 19041

type Samples = NDArray[np.float64]
type Source = Literal["process", "system"]

# ------------------------------------------------------------------ tunables
# Step of the waits in `start()`, so that a stop request is seen in time.
_POLL_SEC = 0.05
# How long `stop()` waits for the thread to release the device.
_STOP_TIMEOUT = 2.0

# ------------------------------------------------------------------ public types


# eq=False: blocks compare and hash by identity (an array field has no usable == or hash).
@dataclass(frozen=True, slots=True, eq=False)
class AudioBlock:
    """One 20 ms block of captured audio (see the module docstring for the contract)."""

    index: int
    t: float
    position: int
    samples: Samples
    gap: bool


@dataclass(frozen=True, slots=True)
class MixFormat:
    """Sample format delivered by the WASAPI stream, before conversion."""

    rate: int
    channels: int
    bits: int
    is_float: bool
    block_align: int


# ------------------------------------------------------------------ conversion


def _to_mono(raw: bytes, frames: int, fmt: MixFormat) -> Samples:
    data = _native.audio_mono(raw, frames, max(1, fmt.channels), fmt.bits, fmt.is_float)
    return np.frombuffer(data, dtype=np.float64)


class _Resampler:
    def __init__(self, rate: int) -> None:
        self._inner = _native.AudioResampler(rate)
        self.rate = rate
        self.step = self._inner.step
        self.delay = self._inner.delay

    def reset(self) -> None:
        self._inner.reset()

    def process(self, x: Samples) -> Samples:
        if self.rate == SAMPLE_RATE or x.size == 0:
            return x
        return np.frombuffer(self._inner.process(x), dtype=np.float64)


class _Timeline:
    def __init__(self) -> None:
        self._inner = _native.AudioTimeline()

    def begin_stream(self, rate: int) -> None:
        self._inner.begin_stream(rate)

    def push(self, mono: Samples, qpc: float | None, discontinuity: bool,
             received: float) -> list[tuple[float, int, Samples, bool]]:
        blocks = self._inner.push(mono, qpc, discontinuity, received)
        return [(t, position, np.frombuffer(data, dtype=np.float64), gap)
                for t, position, data, gap in blocks]


def _check_process(pid: int) -> None:
    build = sys.getwindowsversion().build
    if build < PROCESS_LOOPBACK_MIN_BUILD:
        raise OSError(f"process loopback needs Windows build {PROCESS_LOOPBACK_MIN_BUILD} or later "
                      f"(this is {build})")
    if not 0 < pid <= 0xFFFFFFFF:
        raise OSError(f"invalid process id {pid}")


def window_process_id(hwnd: int | None) -> int | None:
    """Process id owning window ``hwnd`` (``None`` if unknown or not on Windows)."""
    if sys.platform != "win32" or not hwnd:
        return None
    return _native.audio_window_process_id(hwnd)


# ------------------------------------------------------------------ capture


class AudioReader:
    """An independent cursor over one capture's blocks."""

    def __init__(self, capture: GameAudioCapture, next_index: int, min_t: float | None) -> None:
        self._capture = capture
        self._next = next_index
        self._min_t = min_t
        self._closed = False
        # Blocks skipped because the reader fell more than ``history_sec`` behind.
        self.missed = 0

    @property
    def closed(self) -> bool:
        return self._closed

    def read(self, timeout: float = 0.05) -> list[AudioBlock]:
        """Blocks after the cursor; waits up to ``timeout`` s for at least one.

        Returns ``[]`` on timeout or once the reader is closed. It also waits out the
        timeout while the capture is stopped, so a polling loop never spins.
        """
        return self._capture._read(self, timeout)

    def close(self) -> None:
        """Release a thread blocked in `read`; later reads return ``[]`` at once."""
        self._capture._close_reader(self)


class GameAudioCapture:
    """Loopback capture of the game (or the default playback device) as 20 ms blocks."""

    def __init__(self, process_id: int | None = None, *, system_fallback: bool = True,
                 history_sec: float = 6.0) -> None:
        if not history_sec > 0.0:
            raise ValueError("history_sec must be positive")
        self.process_id = process_id
        self.system_fallback = system_fallback
        self._cond = threading.Condition()
        self._blocks: deque[AudioBlock] = deque(maxlen=max(1, math.ceil(history_sec / BLOCK_SEC)))
        self._next_index = 0
        self._timeline = _Timeline()
        self._stop = threading.Event()
        self._ready = threading.Event()
        self._thread: threading.Thread | None = None
        self._running = False
        self._opened = False
        self._error: str | None = None
        self._process_error: str | None = None
        self._source: Source | None = None
        self._format: MixFormat | None = None

    # ---------------------------------------------------------------- state
    @property
    def running(self) -> bool:
        """``True`` while the capture is active, ``False`` once it failed or was stopped."""
        return self._running and self._error is None and not self._stop.is_set()

    @property
    def error(self) -> str | None:
        """Why the capture is not running, if it failed or died."""
        return self._error

    @property
    def process_error(self) -> str | None:
        """Why process loopback was not used although a process id was given."""
        return self._process_error

    @property
    def source(self) -> Source | None:
        """``"process"`` or ``"system"`` once started."""
        return self._source

    @property
    def mix_format(self) -> MixFormat | None:
        """The stream's sample format before conversion to mono 48 kHz."""
        return self._format

    # ---------------------------------------------------------------- lifecycle
    def start(self, timeout: float = 4.0, *, stopped: Callable[[], bool] = lambda: False) -> bool:
        """Open the source and start capturing; ``False`` (see `error`) if it cannot be opened.

        ``True`` means the capture is running. If it fails later (device removed, ...)
        `running` turns off, `error` says why, and `start` can be called again. Opening
        normally takes a fraction of a second; if the audio service does not answer, this
        gives up after about ``timeout`` s. Meanwhile ``stopped`` is called every 50 ms, and
        `start` gives up as soon as it returns true. If it raises (``TaskStopped``, ...),
        `start` gives up the same way and lets the exception through.
        """
        if self.running:
            return True
        deadline = time.perf_counter() + timeout
        previous = self._thread
        if previous is not None:
            # It failed, was stopped or gave up, but may still hold the device.
            self._stop.set()
            while previous.is_alive():
                if stopped() or time.perf_counter() >= deadline:
                    self._error = "the previous capture is still shutting down"
                    return False
                previous.join(_POLL_SEC)
        self._error = None
        self._process_error = None
        self._source = None
        self._format = None
        self._opened = False
        self._stop.clear()
        self._ready.clear()
        self._thread = threading.Thread(target=self._run, name="game-audio", daemon=True)
        self._thread.start()
        try:
            while not self._ready.wait(_POLL_SEC):
                if stopped():
                    reason = "stopped while the audio source was opening"
                elif time.perf_counter() >= deadline:
                    reason = f"opening the audio source took longer than {timeout:g} s"
                else:
                    continue
                self._stop.set()
                self._error = reason
                return False
        except BaseException:
            # The opening thread must not go on to capture for a caller that may never
            # call stop().
            self._stop.set()
            self._error = "stopped while the audio source was opening"
            raise
        return self._opened

    def stop(self) -> None:
        """Stop capturing and release the device; blocks already captured stay readable."""
        self._stop.set()
        thread = self._thread
        if thread is not None:
            thread.join(_STOP_TIMEOUT)
            if not thread.is_alive():
                self._thread = None

    def __enter__(self) -> GameAudioCapture:
        return self

    def __exit__(self, *_exc: object) -> None:
        self.stop()

    # ---------------------------------------------------------------- reading
    def reader(self, since: float | None = None) -> AudioReader:
        """A cursor starting at the first block with ``t >= since`` (default: the next block)."""
        with self._cond:
            if since is not None:
                for block in self._blocks:
                    if block.t >= since:
                        return AudioReader(self, block.index, None)
            return AudioReader(self, self._next_index, since)

    def blocks_since(self, t_min: float) -> list[AudioBlock]:
        """Blocks in the history whose first sample is at ``t >= t_min``."""
        with self._cond:
            return [block for block in self._blocks if block.t >= t_min]

    def _read(self, reader: AudioReader, timeout: float) -> list[AudioBlock]:
        deadline = time.perf_counter() + max(0.0, timeout)
        with self._cond:
            while not reader._closed:
                if self._next_index > reader._next:
                    blocks = self._take(reader)
                    if blocks:
                        return blocks
                    continue
                remaining = deadline - time.perf_counter()
                if remaining <= 0.0:
                    break
                self._cond.wait(remaining)
        return []

    def _take(self, reader: AudioReader) -> list[AudioBlock]:
        first = self._blocks[0]  # _read() only calls this once there are blocks
        oldest = first.index
        if reader._next < oldest:
            missed = oldest - reader._next
            if reader._min_t is not None:
                # Blocks from before ``since`` were never wanted, so they are not missed.
                missed = min(missed, max(0, math.floor((first.t - reader._min_t) / BLOCK_SEC + 1e-6)))
            reader.missed += missed
            reader._next = oldest
        blocks = list(itertools.islice(self._blocks, reader._next - oldest, None))
        reader._next = self._next_index
        if reader._min_t is not None:
            blocks = [block for block in blocks if block.t >= reader._min_t]
            if blocks:
                reader._min_t = None
        return blocks

    def _close_reader(self, reader: AudioReader) -> None:
        with self._cond:
            reader._closed = True
            self._cond.notify_all()

    # ---------------------------------------------------------------- capture thread
    def _capture(self, pid: int | None) -> None:
        if sys.platform != "win32":
            raise OSError("game audio capture needs Windows (WASAPI)")
        if pid is None:
            _native.audio_system_loopback(self._timeline._inner, self._stop.is_set,
                                          self._opened_system, self._publish, self._failed)
        else:
            _check_process(pid)
            _native.audio_process_loopback(self._timeline._inner, pid, self._stop.is_set,
                                           self._opened_process, self._publish, self._failed)

    def _opened_process(self, rate: int, channels: int, bits: int, is_float: bool, align: int) -> None:
        self._begin("process", MixFormat(rate, channels, bits, is_float, align))

    def _opened_system(self, rate: int, channels: int, bits: int, is_float: bool, align: int) -> None:
        self._begin("system", MixFormat(rate, channels, bits, is_float, align))

    def _begin(self, source: Source, fmt: MixFormat) -> None:
        self._source = source
        self._format = fmt
        if not self._stop.is_set():
            self._opened = self._running = True
            self._ready.set()

    def _run(self) -> None:
        try:
            pid = self.process_id
            if pid is not None:
                try:
                    self._capture(pid)
                    return
                except OSError as exc:
                    # Only an opening failure permits fallback. A device error
                    # after Start must never widen the recording scope.
                    if self._source is not None:
                        raise
                    self._process_error = str(exc) or type(exc).__name__
                    if not self.system_fallback or self._stop.is_set():
                        raise
                    _LOG.warning("进程回环不可用，改为录制默认播放设备的全部声音：%s", exc)
            elif not self.system_fallback:
                raise OSError("no process id was given and recording the whole playback device is not allowed")
            self._capture(None)
        except Exception as exc:  # the capture must never take the agent down
            self._failed(exc)
        finally:
            self._running = False
            self._ready.set()

    def _failed(self, exc: Exception) -> None:
        if not self._stop.is_set():  # keep start()'s own message
            self._error = str(exc) or type(exc).__name__
            if self._running:
                _LOG.warning("游戏音频采集中断：%s", exc)

    def _publish(self, t: float, position: int, data: bytearray, gap: bool) -> None:
        samples = np.frombuffer(data, dtype=np.float64)
        # Float streams and the low-pass can overshoot full scale, and a NaN
        # would stay in a reader's running averages for good.
        np.clip(samples, -1.0, 1.0, out=samples)
        samples[np.isnan(samples)] = 0.0
        samples.setflags(write=False)
        with self._cond:
            self._blocks.append(AudioBlock(self._next_index, t, position, samples, gap))
            self._next_index += 1
            self._cond.notify_all()


# ------------------------------------------------------------------ self-check


def _main(argv: list[str] | None = None) -> int:
    import argparse

    parser = argparse.ArgumentParser(
        prog="python -m maapetit.agent.game_audio",
        description="Capture game audio for a while and print the source, level and timing.",
    )
    parser.add_argument("--seconds", type=float, default=10.0, help="how long to capture (default 10)")
    parser.add_argument("--pid", type=int, default=None,
                        help="game process id: capture only its process tree")
    parser.add_argument("--no-fallback", action="store_true",
                        help="fail instead of falling back to the default playback device")
    args = parser.parse_args(argv)

    with GameAudioCapture(args.pid, system_fallback=not args.no_fallback) as capture:
        if not capture.start():
            print(f"capture failed: {capture.error}")
            return 1
        fmt = capture.mix_format
        print(f"source: {capture.source}" + (f" (process loopback: {capture.process_error})"
                                               if capture.process_error else ""))
        if fmt is not None:
            kind = "float" if fmt.is_float else "PCM"
            print(f"stream format: {fmt.rate} Hz, {fmt.channels} ch, {fmt.bits}-bit {kind}")
        reader = capture.reader()
        blocks: list[AudioBlock] = []
        delays: list[float] = []
        cpu_start = time.process_time()
        wall_start = time.perf_counter()
        end = wall_start + max(0.1, args.seconds)
        while capture.running and time.perf_counter() < end:
            got = reader.read(timeout=0.2)
            now = time.perf_counter()
            delays.extend(now - block.t for block in got)
            blocks.extend(got)
        wall = max(1e-9, time.perf_counter() - wall_start)
        cpu = (time.process_time() - cpu_start) / wall
        error = capture.error
    if not blocks:
        print("no audio blocks arrived" + (f": {error}" if error else ""))
        return 1
    samples = np.concatenate([block.samples for block in blocks])
    rms = float(np.sqrt(np.mean(samples ** 2)))
    peak = float(np.max(np.abs(samples)))
    gaps = sum(1 for block in blocks[1:] if block.gap)
    steps = [b.t - a.t for a, b in zip(blocks, blocks[1:]) if not b.gap]
    jitter = max((abs(step - BLOCK_SEC) for step in steps), default=0.0)
    delays.sort()

    def db(value: float) -> str:
        return f"{20.0 * math.log10(value):.1f} dBFS" if value > 0.0 else "silent"

    print(f"blocks: {len(blocks)} in {wall:.1f} s (expected about {wall / BLOCK_SEC:.0f}), "
          f"gaps: {gaps}, missed: {reader.missed}")
    print(f"level: rms {db(rms)}, peak {db(peak)}")
    print("delivery after t: p50 {:.1f} ms, p99 {:.1f} ms, max {:.1f} ms".format(
        delays[len(delays) // 2] * 1e3, delays[int(0.99 * (len(delays) - 1))] * 1e3, delays[-1] * 1e3))
    print(f"block spacing: max deviation from 20 ms {jitter * 1e6:.1f} us")
    # process_time counts in 15.6 ms ticks on Windows, so short runs say little.
    print(f"cpu: about {cpu * 100:.1f} % of one core (whole process; use a longer --seconds for a better figure)")
    if error:
        print(f"capture stopped early: {error}")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(_main())

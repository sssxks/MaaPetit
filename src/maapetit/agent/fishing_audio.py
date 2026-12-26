"""Hook-knock sound detection for pond fishing.

Before biting, a fish bumps the hook once or several times and every bump plays
a short knock.  When a cast lands outside the bite range the fish stays put and
never knocks, so the vision-only flow has to wait for the full 20 s bite
timeout.  With a working audio gate pond fishing can retract and re-cast after
a few seconds of silence.  The audio gate only decides whether the cast landed
near a fish; reeling is still driven by the visual bite icon, and vision's own
"fish left the spot" retract is left unchanged.

Capture goes through the shared `maapetit.agent.game_audio.GameAudioCapture`
(process loopback for the game's own audio when a window process id is known
and supported, otherwise the default playback device's loopback).  Detection
uses short-time band energy with an adaptive background estimate plus a shape
check (double bounce and duration) that rejects landing splashes and ambient
clicks.  Everything is best-effort: unsupported platforms, a missing endpoint,
muted audio or a capture failure mark the gate unavailable so callers keep the
existing vision-only flow.
"""
from __future__ import annotations

from collections import deque
from collections.abc import Callable
from threading import Event, Lock, Thread, current_thread
import time
from typing import Final, Protocol

import numpy as np
import numpy.typing as npt

from maapetit import _native
from maapetit.agent.game_audio import SAMPLE_RATE, AudioReader, GameAudioCapture

#: A cast with no knock for this many seconds is treated as out of bite range.
KNOCK_SILENCE_SECONDS: Final = 8.0
#: The cast flies and splashes for this long after mouse release; the silence
#: timer starts once the bobber has landed and the splash sound is over.
KNOCK_IGNORE_AFTER_RELEASE_S: Final = 0.9

#: Loopback RMS above which the system audio counts as audible.
_SIGNAL_RMS_MIN: Final = 1e-5
#: Grace on top of landing delay + silence window for audio-activity checks.
_SIGNAL_GRACE_S: Final = 1.0


class KnockGateProtocol(Protocol):
    """What the shared bite loop needs from the per-cast knock gate."""

    silence_seconds: float

    @property
    def available(self) -> bool: ...

    def knocks(self) -> int: ...

    def silent_seconds(self) -> float: ...


class KnockDetector:
    """Streaming detector turning mono PCM into absolute knock sample indices.

    `feed` returns sample offsets (counted from the start of the stream) of
    accepted knock events; callers turn them into wall-clock timestamps.
    Frames are only judged once their future lookahead audio has arrived, so
    feed chunk sizes do not change the result.
    """

    def __init__(self, sample_rate: int) -> None:
        self._detector = _native.KnockDetector(sample_rate)
        self.sample_rate = sample_rate

    @property
    def _win(self) -> int:
        return self._detector._win

    @property
    def _lookahead(self) -> int:
        return self._detector._lookahead

    @property
    def _pending_start(self) -> int:
        return self._detector._pending_start

    @property
    def _total(self) -> int:
        return self._detector._total

    def feed(self, samples: npt.NDArray[np.float32] | npt.NDArray[np.float64]) -> list[int]:
        if samples.size == 0:
            return []
        return self._detector.feed(np.asarray(samples, dtype=np.float32).reshape(-1))


class KnockMonitor:
    """Background reader over a `GameAudioCapture`, recording knock times.

    The monitor owns the capture and a reader thread.  Events are
    `time.perf_counter()` timestamps (the same clock as `AudioBlock.t`).
    """

    def __init__(self, process_id: int | None = None) -> None:
        self.process_id = process_id
        self._lock = Lock()
        self._stop = Event()
        self._thread: Thread | None = None
        self._capture: GameAudioCapture | None = None
        self._reader: AudioReader | None = None
        self._events: list[float] = []
        self._last_signal_at: float | None = None
        self._failure_reason: str | None = None
        self._source: str | None = None

    # -- lifecycle --------------------------------------------------------
    def start(self, *, stopped: Callable[[], bool] = lambda: False) -> None:
        """Open the capture and start reading.  ``stopped`` lets a stop request
        interrupt the up-to-4 s audio-device open."""
        if self._thread is not None or self._capture is not None:
            return
        capture = GameAudioCapture(self.process_id)
        if not capture.start(stopped=stopped):
            self._failure_reason = capture.error or "无法打开游戏音频采集"
            self._capture = capture
            return
        self._capture = capture
        self._source = capture.source
        self._thread = Thread(target=self._run, name="maapetit-knock-audio", daemon=True)
        self._thread.start()

    def stop(self) -> None:
        self._stop.set()
        reader = self._reader
        if reader is not None:
            try:
                reader.close()
            except (OSError, ValueError):
                pass
        capture = self._capture
        if capture is not None:
            capture.stop()
        thread = self._thread
        if thread is not None and thread is not current_thread():
            thread.join(timeout=2.0)

    # -- state ------------------------------------------------------------
    @property
    def running(self) -> bool:
        capture = self._capture
        return bool(capture is not None and capture.running)

    @property
    def source(self) -> str | None:
        return self._source

    @property
    def failure_reason(self) -> str | None:
        return self._failure_reason

    def signal_age(self) -> float | None:
        """Seconds since audio above the audible threshold was last observed."""
        last = self._last_signal_at
        if last is None:
            return None
        return max(0.0, time.perf_counter() - last)

    def events(self) -> list[float]:
        with self._lock:
            return list(self._events)

    # -- thread -----------------------------------------------------------
    def _run(self) -> None:
        capture = self._capture
        if capture is None:
            return
        reader = capture.reader()  # start from the next block
        self._reader = reader
        detector = KnockDetector(SAMPLE_RATE)
        # (first sample of the block in fed-sample space, sample count, block start time)
        timeline: deque[tuple[int, int, float]] = deque(maxlen=32)
        fed = 0
        try:
            while not self._stop.is_set() and capture.running:
                blocks = reader.read(timeout=0.05)
                for block in blocks:
                    if self._stop.is_set():
                        break
                    samples = block.samples
                    if samples.size == 0:
                        continue
                    if float(np.sqrt(np.mean(samples * samples))) >= _SIGNAL_RMS_MIN:
                        self._last_signal_at = time.perf_counter()
                    timeline.append((fed, int(samples.size), block.t))
                    found = detector.feed(samples)
                    if found:
                        with self._lock:
                            for sample_index in found:
                                self._events.append(self._event_time(sample_index, timeline))
                            if len(self._events) > 64:
                                del self._events[: len(self._events) - 64]
                    fed += int(samples.size)
            if not self._stop.is_set() and capture.error:
                self._failure_reason = capture.error
        except (OSError, ValueError, IndexError):
            self._failure_reason = "碰钩声检测处理音频时出错"
        finally:
            try:
                reader.close()
            except (OSError, ValueError):
                pass

    def _event_time(self, sample_index: int, timeline: deque[tuple[int, int, float]]) -> float:
        for start, count, block_t in reversed(timeline):
            if start <= sample_index < start + count:
                return block_t + (sample_index - start) / SAMPLE_RATE
        # Should not happen (lookahead keeps events within the retained blocks).
        return time.perf_counter()


class KnockGate:
    """Per-cast rhythm gate over a running `KnockMonitor`."""

    #: A gap between two gate checks longer than this (e.g. a focus-lost pause)
    #: restarts the cast window instead of counting paused time as silence.
    _CHECK_GAP_S: Final = 1.5

    def __init__(
        self,
        monitor: KnockMonitor,
        *,
        silence_seconds: float = KNOCK_SILENCE_SECONDS,
        landing_delay: float = KNOCK_IGNORE_AFTER_RELEASE_S,
    ) -> None:
        self._monitor = monitor
        self.silence_seconds = silence_seconds
        #: The splash/cast sound plays during this landing window; the silence
        #: timer and knock recording start after it (the cast has landed).
        self.landing_delay = max(0.0, landing_delay)
        self._armed_at: float | None = None
        self._silence_anchor: float | None = None
        self._last_check_at: float | None = None

    def arm(self, released_at: float | None = None) -> None:
        """Start a fresh cast window at mouse-release time."""
        now = time.perf_counter() if released_at is None else released_at
        self._armed_at = now
        self._silence_anchor = now + self.landing_delay
        # No check has happened yet for this cast: the first one usually comes
        # after cast confirmation, which is not a pause.
        self._last_check_at = None

    def _touch(self) -> None:
        now = time.perf_counter()
        armed_at = self._armed_at
        if armed_at is None:
            return
        previous = self._last_check_at
        if previous is None:
            # First check of a cast: the wait loop starts after cast
            # confirmation, so allow the landing delay plus up to one silence
            # window.  Anything longer means we could not observe the window.
            baseline = armed_at + self.landing_delay
            limit = self.silence_seconds
        else:
            # The wait loop polls every few dozen ms; a longer gap means it was
            # paused (focus lost) or stalled, so restart the silence anchor
            # instead of counting paused time as silence.  The landing floor is
            # kept so knocks right after the pause are still counted.
            baseline = previous
            limit = self._CHECK_GAP_S
        if now - baseline > limit:
            self._silence_anchor = now
        self._last_check_at = now

    @property
    def available(self) -> bool:
        if self._armed_at is None:
            return False
        monitor = self._monitor
        if not monitor.running:
            return False
        age = monitor.signal_age()
        if age is None:
            return False
        return age <= self.landing_delay + self.silence_seconds + _SIGNAL_GRACE_S

    def _knock_times(self) -> list[float]:
        armed_at = self._armed_at
        if armed_at is None:
            return []
        floor = armed_at + self.landing_delay
        return [t for t in self._monitor.events() if t >= floor]

    def knocks(self) -> int:
        return len(self._knock_times())

    def last_knock_at(self) -> float | None:
        knocks = self._knock_times()
        return knocks[-1] if knocks else None

    def silent_seconds(self) -> float:
        self._touch()
        anchor = self._silence_anchor
        if anchor is None:
            return 0.0
        last = self.last_knock_at()
        since = last if last is not None and last > anchor else anchor
        return max(0.0, time.perf_counter() - since)

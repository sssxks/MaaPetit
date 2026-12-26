"""Fish-relative, per-device flick response. All positions are recognition pixels."""
from __future__ import annotations

from dataclasses import asdict, dataclass, field
import json
import math
import os
from pathlib import Path
import tempfile
from typing import Literal, cast

from maapetit import _native
from maapetit.paths import app_root
from maapetit.agent.pond_response import PondResponse

XY = tuple[float, float]
_CACHE_VERSION = 5
# Adaptive v2 keyed on resized captures and v3 could learn camera-follow speed.
_ADAPTIVE_VERSION = 4
ADAPTIVE_GAIN_MAX = 40.0
GainPair = tuple[float | None, float | None]


def normalized_z(y_norm: float) -> float:
    return _native.flick_normalized_z(y_norm)


def plan_z(start_y: float, aim_y: float, frame_h: float) -> float:
    return _native.flick_plan_z(start_y, aim_y, frame_h)


@dataclass(frozen=True)
class FlickObservation:
    frame_id: int
    captured_at: float
    track_epoch: int
    reticle_xy: XY
    fish_xy: XY
    reticle_state: str
    association_valid: bool


@dataclass(frozen=True)
class MotionContext:
    before: FlickObservation
    sent: tuple[int, int]
    aim_y: float
    frame_h: int
    vertical_scale: float
    expected: XY
    direct: bool
    probing: bool = False
    retry: bool = False
    speed: XY = (0.0, 0.0)
    perspective: float = 0.0


@dataclass(frozen=True)
class Sample:
    u: int
    d: float
    z: float
    expected: float
    sigma: float
    direct: bool
    frame_span: float = 720.0
    perspective: float = 0.0

    @property
    def quality(self) -> float:
        return _native.flick_quality(self.expected, self.sigma)

    def _state(self) -> _native._WeightedSample:
        # Six-pond LightSample overrides quality without changing the dataclass fields.
        quality = None if type(self) is Sample else self.quality
        return (self.u, self.d, self.z, self.expected, self.sigma, self.direct,
                self.frame_span, self.perspective), quality


@dataclass
class Axis:
    # Normal equations for D/u on [1,z]. Input leverage is normalized to
    # expected travel in units of measurement noise and saturates at one.
    weight: float = 0.0
    weight_sq: float = 0.0
    az: float = 0.0
    azz: float = 0.0
    b: float = 0.0
    bz: float = 0.0
    residual_scale: float = 0.0
    accepted_casts: int = 0
    # X uses z=p/u, value=D/u. Its second response moment sets the
    # ridge scale in pixels²/count² and permits a joint PSD check.
    x_second: float = 0.0

    def _state(self) -> _native._FlickAxis:
        return (self.weight, self.weight_sq, self.az, self.azz, self.b, self.bz,
                self.residual_scale, self.accepted_casts, self.x_second)

    @property
    def coupling(self) -> float:
        return _native.flick_coupling(self._state())

    @property
    def effective(self) -> float:
        return _native.flick_effective(self._state())

    def predict(self, z: float) -> tuple[float, float]:
        return _native.flick_predict(self._state(), z)

    def confidence(self, z: float) -> int:
        return _native.flick_confidence(self._state(), z)

    def update(self, sample: Sample, z: float, *, horizontal: bool = False) -> float:
        updated, weight = _native.flick_update(self._state(), sample._state(), z, horizontal)
        (self.weight, self.weight_sq, self.az, self.azz, self.b, self.bz,
         self.residual_scale, self.accepted_casts, self.x_second) = updated
        return weight

    def rescaled(self, ratio: float) -> Axis:
        return Axis(*_native.flick_rescaled(self._state(), ratio))

    @classmethod
    def decode(cls, data: object, vertical: bool) -> Axis:
        if data is None:
            return cls()
        if not isinstance(data, dict) or set(data) != set(cls.__annotations__):
            raise ValueError
        if any(isinstance(v, bool) or not isinstance(v, (int, float)) or not math.isfinite(v) for v in data.values()):
            raise ValueError
        values = cast(dict[str, float | int], data)
        count = values["accepted_casts"]
        if type(count) is not int:
            raise ValueError
        obj = cls(*(float(values[k]) for k in ("weight", "weight_sq", "az", "azz", "b", "bz", "residual_scale")),
                  accepted_casts=count, x_second=float(values["x_second"]))
        if not 0 < count < 2**64 or not _native.flick_valid(obj._state(), vertical):
            raise ValueError
        return obj


@dataclass
class FlickChangeDetector:
    # Each entry is an independent cast, before robust weighting.
    evidence: list[tuple[float, float, int]] = field(default_factory=list)
    candidate: Axis | None = None

    def _state(self) -> _native._FlickDetector:
        return self.evidence, self.candidate._state() if self.candidate is not None else None

    def _restore(self, state: _native._FlickDetector) -> None:
        evidence, candidate = state
        self.evidence[:] = evidence
        self.candidate = Axis(*candidate) if candidate is not None else None

    def observe(self, axis: Axis, sample: Sample, z: float, success: bool) -> str:
        change, state = _native.flick_observe(self._state(), axis._state(), sample._state(), z, success)
        self._restore(state)
        return change


class FlickModel:
    def __init__(self, x: Axis | None = None, y: Axis | None = None):
        self.axes = [x or Axis(), y or Axis()]
        self.detectors = [FlickChangeDetector(), FlickChangeDetector()]

    def _state(self) -> tuple[list[_native._FlickAxis], list[_native._FlickDetector]]:
        return [a._state() for a in self.axes], [d._state() for d in self.detectors]

    def snapshot(self) -> FlickTrial:
        frozen, uncertain = _native.flick_snapshot(*self._state())
        return FlickTrial(tuple(Axis(*a) for a in frozen), tuple(uncertain))

    def commit(self, trial: FlickTrial, success: bool) -> list[str]:
        reports = []
        for i, report in enumerate(_native.flick_commit(*self._state(), trial._samples(), success)):
            if report is None:
                continue
            change, weight, effective, updated, detector = report
            self.detectors[i]._restore(detector)
            # StableModel detects a committed fit by axis identity.
            if updated is not None:
                self.axes[i] = Axis(*updated)
            reports.append(f"{'XY'[i]} {change} w={weight:.4f} N_eff={effective:.2f}")
        return reports


# Approximate ranges for ordinary river paths (distance / speed) and pauses.
# No size classifier: give each profile the same prior, not a fixed cycle.
_SWIM_SECONDS = ((0.8 / 0.50, 1.0 / 0.33), (0.8 / 0.40, 1.0 / 0.20), (2 / 0.30, 4 / 0.30))
_REST_SECONDS = ((2.0, 4.0), (3.0, 6.0), (2.0, 3.0))
POND_MAX_SPEED = 220.0
POND_MAX_INTERVAL = 0.60


def _remaining_fraction(ranges: tuple[XY, ...], elapsed: float, horizon: float) -> float:
    """Mean fraction of the next interval still in this state, given survival so far.

    Approximate durations as uniform within each range. Elapsed time is only
    the observed part of a run, so this is a prior, never a forced transition.
    """
    mass = travel = 0.0
    for low, high in ranges:
        start = max(low, elapsed)
        if start >= high:
            continue
        weight = (high - start) / (high - low)
        mass += weight
        # Integrate min(1, (duration - elapsed) / horizon) over surviving durations.
        end = min(high, max(start, elapsed + horizon))
        travel += (high - end + (end - start) * ((start + end) / 2 - elapsed) / horizon) / (high - low)
    if not mass:
        # A longer uninterrupted swim disproves the assumed single leg.
        # Trust the measured velocity again. An overdue pause still needs
        # an observed restart before we can use its direction.
        return 1.0 if ranges == _SWIM_SECONDS else 0.0
    return min(1.0, max(0.0, travel / mass))


@dataclass
class PondMotion:
    """One aiming sequence. Track measured fish positions, never the commanded intercept."""

    last: FlickObservation | None = None
    velocity: XY | None = None
    ahead: XY = (0.0, 0.0)
    swimming_s: float = 0.0
    resting_s: float = 0.0
    device: PondResponse | None = None
    first_at: float | None = None
    first_feedback: float | None = None
    horizon: float = 0.0
    pre_hold_velocity: XY | None = None

    def forecast_time(self, dt: float, speed: float, *, opening: bool) -> float:
        # Reserve at most the measured lock radius for the movement after
        # release. Slow fish also cannot travel beyond the remaining swim.
        base = self.device.delay(dt) if opening and self.device else dt
        margin = self.device.margin() if self.device and speed else 0.0
        span = base + min(base, margin / speed) if speed else base
        self.horizon = span * _remaining_fraction(_SWIM_SECONDS, self.swimming_s, span)
        return self.horizon

    def carry(self, velocity: XY, swimming_s: float, dt: float, max_lead: float) -> None:
        """A single pre-zoom speed is evidence for this push only, never a new measurement."""
        self.swimming_s = swimming_s + dt
        speed = math.hypot(*velocity)
        if not speed:
            self.ahead = (0.0, 0.0)
            return
        self.pre_hold_velocity = velocity
        horizon = min(self.forecast_time(dt, speed, opening=True), max_lead / speed)
        self.ahead = velocity[0] * horizon, velocity[1] * horizon

    def observe(
        self, trial: FlickTrial, obs: FlickObservation | None, shift: XY, *, min_speed: float, max_lead: float,
    ) -> None:
        prev = self.last
        initial_velocity, self.pre_hold_velocity = self.pre_hold_velocity, None
        self.last = None
        self.ahead = (0.0, 0.0)
        if obs is not None and obs.association_valid and obs.reticle_state in ("hit", "miss"):
            self.last = obs
            if prev is not None and prev.track_epoch == obs.track_epoch and prev.frame_id + 1 == obs.frame_id:
                origin = prev.fish_xy[0] + shift[0], prev.fish_xy[1] + shift[1]
                self.advance(trial, origin, obs.fish_xy, obs.captured_at - prev.captured_at,
                             min_speed=min_speed, max_lead=max_lead, patrol_velocity=initial_velocity)
                return
        self.velocity = None
        self.swimming_s = self.resting_s = 0.0

    def advance(
        self, trial: FlickTrial, origin: XY, current: XY, dt: float, *,
        min_speed: float, max_lead: float, patrol_velocity: XY | None = None, opening: bool = False,
    ) -> None:
        """Measure a displacement after projecting the old point into the current camera."""
        old_v, self.velocity = self.velocity, None
        self.ahead = (0.0, 0.0)
        x0, y0 = origin
        x, y = current
        dx, dy = x - x0, y - y0
        limit = POND_MAX_INTERVAL
        if self.device and trial.pending and trial.pending.before.captured_at == self.first_at:
            # A single uninterrupted first push includes command splitting
            # and camera settling. It is not a gap in the patrol track.
            limit = max(limit, 2 * self.device.delay(POND_MAX_INTERVAL))
        if not 0.04 <= dt <= limit or math.hypot(dx, dy) > POND_MAX_SPEED * dt:
            self.swimming_s = self.resting_s = 0.0
            return
        if math.hypot(dx, dy) < min_speed * dt:
            self.resting_s += dt
            self.swimming_s = 0.0
            return

        # Invert the same midpoint response used to plan a flick. Express local
        # displacement in centre-screen pixels, not absolute world coordinates.
        # Device sensitivity cancels in the ratio. Cold axes use identity.
        ax, ay = trial.frozen
        z = plan_z(y0, y, trial.frame_h)
        use_y = not trial.uncertain[1] and ay.confidence(z) > 0
        coupling = ax.coupling if use_y and ax.confidence(0) and not trial.uncertain[0] else 0.0
        shear = coupling * ((x0 + x) / (2 * trial.frame_w) - 0.5)
        center = ay.predict(0)[0] if use_y else 1.0
        vx = (dx - shear * dy) / dt
        vertical = center / ay.predict(z)[0] if use_y else 1.0
        vy = dy / dt * vertical
        if patrol_velocity is not None:
            px, py = patrol_velocity
            old_v = px - shear * py, py * vertical
        self.velocity = (vx, vy)
        # With just one displacement the midpoint minimizes worst-case error
        # between stopping now and swimming for one more observation interval.
        # Then keep only the speed supported by both intervals along the new
        # heading. A reversal cancels lead immediately.
        if old_v is None:
            # Never invent a heading while stopped. Once actual movement is
            # seen, a long preceding pause makes a restart more plausible.
            fraction = 1.0 - 0.5 * _remaining_fraction(_REST_SECONDS, self.resting_s, dt)
        else:
            fraction = min(1.0, max(0.0, (old_v[0] * vx + old_v[1] * vy) / (vx * vx + vy * vy)))
        self.swimming_s = self.swimming_s + dt if fraction else dt
        self.resting_s = 0.0
        horizon = fraction * self.forecast_time(dt, math.hypot(dx, dy) / dt, opening=opening)
        ly = vy * horizon
        if use_y:
            ly *= ay.predict(plan_z(y, y + ly, trial.frame_h))[0] / center
        # Solve lx = vx*t + coupling*((x + lx/2)/width - .5)*ly.
        denom = 1 - coupling * ly / (2 * trial.frame_w)
        if denom <= 0:
            return
        lx = (vx * horizon + coupling * (x / trial.frame_w - 0.5) * ly) / denom
        length = math.hypot(lx, ly)
        if length > 0 and math.isfinite(length):
            scale = min(1.0, max_lead / length)
            self.ahead = lx * scale, ly * scale


@dataclass
class FlickTrial:
    frozen: tuple[Axis, ...]
    uncertain: tuple[bool, ...]
    best: list[Sample | None] = field(default_factory=lambda: [None, None])
    pending: MotionContext | None = None
    current: FlickObservation | None = None
    epoch: int = 0
    frame_id: int = 0
    frame_h: int = 720
    frame_w: int = 1280
    z: float = 0.0
    pond_motion: PondMotion | None = None

    def _samples(self) -> list[_native._WeightedSample | None]:
        return [s._state() if s is not None else None for s in self.best]

    def perspective(self, start_x: float, aim_x: float, dy: int, scale: float) -> float:
        return _native.flick_perspective([a._state() for a in self.frozen], start_x, aim_x,
                                         dy, scale, self.frame_w, self.z)

    def gain(self, axis: int) -> float:
        return _native.flick_gain(self.frozen[axis]._state(), bool(axis), self.z)

    def confidence(self, axis: int) -> int:
        return _native.flick_trial_confidence(self.frozen[axis]._state(), bool(axis), self.z, self.uncertain[axis])

    def settle(self, after: FlickObservation | None, reason: str = "") -> str:
        m, self.pending = self.pending, None
        self.current = after
        if m is None:
            return ""
        a = m.before
        origin = f"r={a.reticle_xy} f={a.fish_xy} sent={m.sent}"
        if reason or after is None:
            return f"{origin} 跳过：{reason or '无同帧鱼影'}"
        skip, measurements = _native.flick_settle([axis._state() for axis in self.frozen], self._samples(), m, after)
        if skip:
            return f"{origin} 跳过：{skip}"
        dt = after.captured_at - a.captured_at
        z = plan_z(a.reticle_xy[1], m.aim_y, m.frame_h)
        details = [f"r={a.reticle_xy}->{after.reticle_xy} f={a.fish_xy}->{after.fish_xy} "
                   f"sent={m.sent} dt={dt:.3f} z={z:.4f}"]
        for i, measurement in enumerate(measurements):
            if measurement is None:
                continue
            fields, pred, valid, selected = measurement
            sample = Sample(*fields)
            d = sample.d
            details.append(f"{'XY'[i]} pred={pred:.2f} D={d:.2f} residual={d-pred:.2f} quality={sample.quality:.4f}")
            if not valid:
                details.append("无有效同向响应")
            if selected:
                self.best[i] = sample
        return " ".join(details)


class _CalibrationFile:
    def __init__(self, key: tuple[Literal["coastal", "pond"], int, int], prefix: str = ""):
        from maapetit.agent.runtime_paths import data_directory

        self.key = key
        mode, width, height = key
        self.path = data_directory(app_root()) / "config" / "flick_calibration" / f"{prefix}{mode}-{width}x{height}.json"

    def _write(self, payload: dict[str, object]) -> bool:
        tmp: Path | None = None
        try:
            self.path.parent.mkdir(parents=True, exist_ok=True)
            with tempfile.NamedTemporaryFile(
                dir=self.path.parent, mode="w", encoding="utf-8", delete=False,
            ) as stream:
                tmp = Path(stream.name)
                json.dump(payload, stream, allow_nan=False)
            os.replace(tmp, self.path)
            tmp = None
            return True
        except (OSError, ValueError):
            return False
        finally:
            if tmp is not None:
                try:
                    tmp.unlink(missing_ok=True)
                except OSError:
                    pass


class FlickCalibration(_CalibrationFile):
    def metadata(self) -> dict[str, object]:
        return dict(version=_CACHE_VERSION, observer="fish_relative_v1", model="response_affine_xy_v1",
                    mode=self.key[0], content_size=list(self.key[1:]))

    def load(self) -> FlickModel | None:
        try:
            data = json.loads(self.path.read_text(encoding="utf-8"))
            if not isinstance(data, dict) or any(data[k] != v for k, v in self.metadata().items()):
                return None
            if type(data["version"]) is not int or any(type(n) is not int for n in data["content_size"]):
                return None
            if data["x"] is None and data["y"] is None:
                return None
            return FlickModel(Axis.decode(data["x"], False), Axis.decode(data["y"], True))
        except (OSError, ValueError, KeyError, TypeError, RecursionError, ArithmeticError):
            return None

    def save(self, model: FlickModel) -> bool:
        x, y = (asdict(axis) if axis.weight else None for axis in model.axes)
        return self._write(dict(self.metadata(), x=x, y=y))


class AdaptiveCalibration(_CalibrationFile):
    """Persist only confirmed per-axis gains, separately from the fish-relative model."""

    def __init__(self, key: tuple[Literal["coastal", "pond"], int, int]):
        super().__init__(key, "adaptive_")
        self._saved: GainPair = (None, None)

    def load(self) -> GainPair | None:
        try:
            data = json.loads(self.path.read_text(encoding="utf-8"))
            if not isinstance(data, dict) or data.get("version") != _ADAPTIVE_VERSION:
                return None
            x, y = data["x"], data["y"]
            for value in (x, y):
                if value is not None and (type(value) not in (float, int) or not 0.5 <= value <= ADAPTIVE_GAIN_MAX):
                    return None
            if x is None and y is None:
                return None
            self._saved = (None if x is None else float(x), None if y is None else float(y))
            return self._saved
        except (OSError, ValueError, KeyError, RecursionError):
            return None

    def save(self, gain: tuple[float, float], observed: tuple[bool, bool]) -> bool:
        # Never promote a default or a previous cancelled cast on an unobserved axis.
        x = gain[0] if observed[0] else self._saved[0]
        y = gain[1] if observed[1] else self._saved[1]
        if any(
            v is not None and not 0.5 <= v <= ADAPTIVE_GAIN_MAX for v in (x, y)
        ):
            return False
        if (x, y) == self._saved:
            return True
        if not self._write(dict(version=_ADAPTIVE_VERSION, x=x, y=y)):
            return False
        self._saved = (x, y)
        return True

"""Coastal fishing target tracking."""

from __future__ import annotations

from dataclasses import dataclass, field, replace
import math

from maapetit._native import AimCamera as _AimCameraMotionTracker, fish_lead, fish_motion
from maapetit.agent.img_types import Frame

from .models import FishShadow, CastReticle
from .cast_settings import _CAST_MOVING_SPEED


def _fish_tracking_radius(dt: float) -> float:
    return max(75.0, min(145.0, 55.0 + 180.0 * max(0.0, dt)))


# Logged pond swims stay below ~100 px/s. Fish in one school sit 100-170 px
# apart, so the generic radius can hand a hidden target to its neighbour.
_POND_IDENTITY_SPEED = 160.0
_POND_IDENTITY_SLACK = 25.0


def _pond_identity_radius(dt: float) -> float:
    """Largest displacement still explained by one pond fish between two frames."""
    return min(_fish_tracking_radius(dt), _POND_IDENTITY_SLACK + _POND_IDENTITY_SPEED * max(0.0, dt))


def _pond_projected_target(target: _TrackedFish, shift: tuple[float, float], now: float) -> tuple[float, float]:
    lead = min(max(0.0, now - target.last_seen_at), 0.6) if target.vel_samples else 0.0
    return (target.x + shift[0] + target.vx * lead, target.y + shift[1] + target.vy * lead)


def capture_view_scale(runtime: object) -> tuple[float, float]:
    """Residual (horizontal, vertical) squeeze of the normalized 1280x720 frame."""
    sx = getattr(runtime, "capture_horizontal_scale", 1.0)
    sy = getattr(runtime, "capture_vertical_scale", 1.0)
    return (float(sx) if isinstance(sx, (int, float)) and sx > 0 else 1.0,
            float(sy) if isinstance(sy, (int, float)) and sy > 0 else 1.0)


def _ref_dist(dx: float, dy: float, scale: tuple[float, float] = (1.0, 1.0)) -> float:
    """World distance in 16:9 reference pixels. 16:10 frames arrive squeezed
    vertically and 21:9 frames horizontally, so undo that before comparing
    against thresholds measured on 16:9. Window size cancels in normalization."""
    return math.hypot(dx / scale[0], dy / scale[1])


def _is_pond_target(
    fish: FishShadow, target: _TrackedFish, shift: tuple[float, float], now: float,
    scale: tuple[float, float] = (1.0, 1.0),
) -> bool:
    px, py = _pond_projected_target(target, shift, now)
    return _ref_dist(fish.cx - px, fish.cy - py, scale) <= _pond_identity_radius(now - target.last_seen_at)


@dataclass
class _ReticleHistory:
    prev_ret: CastReticle | None = None
    prev_move: tuple[int, int] | None = None

    def predict_hint(self, gain_x: float, gain_y: float) -> tuple[int, int] | None:
        ret = self.prev_ret
        if ret is None or ret.state not in ("hit", "miss", "red"):
            return None
        move = self.prev_move
        if move is not None:
            return (
                int(round(ret.cx + move[0] / max(gain_x, 1.0))),
                int(round(ret.cy + move[1] / max(gain_y, 1.0))),
            )
        return (ret.cx, ret.cy)

    def motion_sample(
        self,
        curr_ret: CastReticle,
        *,
        bg_shift: tuple[float, float] = (0.0, 0.0),
    ) -> tuple[int, int, int, int] | None:
        if self.prev_ret is None or self.prev_move is None:
            return None
        return (
            self.prev_move[0],
            self.prev_move[1],
            int(round((curr_ret.cx - self.prev_ret.cx) - bg_shift[0])),
            int(round((curr_ret.cy - self.prev_ret.cy) - bg_shift[1])),
        )

    def record(self, ret: CastReticle, move: tuple[int, int]) -> None:
        self.prev_ret = ret
        self.prev_move = move

    def clear(self) -> None:
        self.prev_ret = None
        self.prev_move = None


def _ai_conf_of(fish: FishShadow) -> float | None:
    if fish.source in ("ai_fish", "ai_gold"):
        return round(float(fish.peak_contrast) / 100.0, 3)
    return None


@dataclass(frozen=True)
class _TrackedFish:
    """Immutable snapshot of the active aiming target, velocity estimate, and sync state."""

    x: float
    y: float
    area: int
    is_gold: bool
    source: str
    box: tuple[int, int, int, int]
    conf: float | None
    last_seen_at: float
    vx: float = 0.0
    vy: float = 0.0
    vel_samples: int = 0
    first_live_snap: bool = True
    first_snap_miss_streak: int = 0
    live_synced: bool = False
    detection: FishShadow | None = field(default=None, compare=False)
    identity: object = field(default_factory=object, compare=False)
    # Recent instantaneous screen velocities.  The public vx/vy are the
    # component-wise median of this short sliding window.
    velocity_history: tuple[tuple[float, float], ...] = field(
        default=(), compare=False, repr=False
    )
    # Matches velocity_history one-for-one; used to bound the window in time
    # instead of in frames, since capture frame rate varies by machine.
    velocity_history_times: tuple[float, ...] = field(
        default=(), compare=False, repr=False
    )
    # Two consecutive displacements against the pre-turn heading mark a real
    # reversal; a single noisy jump does not dirty the cast's learning.
    turn_streak: int = 0
    turn_reference: tuple[float, float] | None = field(
        default=None, compare=False, repr=False
    )
    turn_detected: bool = False

    @classmethod
    def from_initial(cls, fish: FishShadow, now: float) -> _TrackedFish:
        return cls(
            x=fish.cx,
            y=fish.cy,
            area=int(fish.area_px),
            is_gold=bool(fish.is_gold),
            source=fish.source,
            box=fish.box,
            conf=_ai_conf_of(fish),
            last_seen_at=now,
            first_live_snap=True,
            live_synced=False,
        )

    @classmethod
    def from_live(cls, fish: FishShadow, now: float) -> _TrackedFish:
        return cls(
            x=fish.cx,
            y=fish.cy,
            area=int(fish.area_px),
            is_gold=bool(fish.is_gold),
            source=fish.source,
            box=fish.box,
            conf=_ai_conf_of(fish),
            last_seen_at=now,
            first_live_snap=False,
            live_synced=True,
            detection=fish,
        )

    def updated_from_match(
        self,
        fish: FishShadow,
        now: float,
        *,
        preserve_metadata: bool = False,
    ) -> _TrackedFish:
        same = self.live_synced and self.is_gold == fish.is_gold
        (vx, vy), samples, (turn_streak, turn_reference, turn_detected), history, history_times = fish_motion(
            now,
            now - self.last_seen_at,
            (fish.cx - self.x, fish.cy - self.y) if same else None,
            ((self.vx, self.vy), self.vel_samples),
            (self.turn_streak, self.turn_reference, self.turn_detected),
            (self.velocity_history, self.velocity_history_times),
        )
        return _TrackedFish(
            x=fish.cx,
            y=fish.cy,
            area=max(self.area, int(fish.area_px)),
            is_gold=self.is_gold if preserve_metadata else (self.is_gold or fish.is_gold),
            source=self.source if preserve_metadata else fish.source,
            box=self.box if preserve_metadata else fish.box,
            conf=self.conf if preserve_metadata else _ai_conf_of(fish),
            last_seen_at=now,
            vx=vx,
            vy=vy,
            vel_samples=samples,
            first_live_snap=self.first_live_snap if preserve_metadata else False,
            first_snap_miss_streak=self.first_snap_miss_streak if preserve_metadata else 0,
            detection=fish,
            identity=object() if fish.is_gold and not self.is_gold and not preserve_metadata else self.identity,
            live_synced=self.live_synced if preserve_metadata else True,
            velocity_history=history,
            velocity_history_times=history_times,
            turn_streak=turn_streak,
            turn_reference=turn_reference,
            turn_detected=turn_detected,
        )

    def with_cleared_velocity(self) -> _TrackedFish:
        return replace(
            self,
            vx=0.0,
            vy=0.0,
            vel_samples=0,
            velocity_history=(),
            velocity_history_times=(),
            turn_streak=0,
            turn_reference=None,
            turn_detected=False,
        )

    def shifted(self, dx: float, dy: float) -> _TrackedFish:
        """Translate screen coordinates by an observed camera/background shift."""
        bx, by, bw, bh = self.box
        return replace(
            self,
            detection=None,
            x=self.x + dx,
            y=self.y + dy,
            box=(int(round(bx + dx)), int(round(by + dy)), bw, bh),
        )

    def after_scan(self, now: float) -> _TrackedFish:
        if now == self.last_seen_at:
            return self
        stale = replace(self, detection=None)
        return stale.with_cleared_velocity() if now - self.last_seen_at > 0.60 else stale

    @property
    def moving(self) -> bool:
        return self.detection is not None and self.vel_samples >= 2 and self.speed >= _CAST_MOVING_SPEED

    def lead_offset(self, *, enabled: bool) -> tuple[float, float]:
        if not enabled or self.detection is None:
            return (0.0, 0.0)
        return fish_lead((self.vx, self.vy), self.vel_samples)

    @property
    def speed(self) -> float:
        return math.hypot(self.vx, self.vy)


@dataclass(frozen=True)
class _AwaitingTarget:
    """No initial target was provided; waiting for the first aiming-camera fish scan."""


@dataclass(frozen=True)
class _ApproachTarget:
    """Closed-loop coarse-to-fine servoing toward a tracked fish target."""

    target: _TrackedFish
    clamped_streak: int = 0


@dataclass(frozen=True)
class _MicroProbing:
    """6-direction hex micro-probe around a dashed on-target candidate."""

    target: _TrackedFish
    anchor: tuple[float, float]
    scale: float
    step: int = 0
    stuck_steps: int = 0


_AimPhase = _AwaitingTarget | _ApproachTarget | _MicroProbing


def _phase_target(phase: _AimPhase) -> _TrackedFish | None:
    if isinstance(phase, (_ApproachTarget, _MicroProbing)):
        return phase.target
    return None


def _phase_first_live_snap(phase: _AimPhase) -> bool:
    if isinstance(phase, (_ApproachTarget, _MicroProbing)):
        return phase.target.first_live_snap
    return isinstance(phase, _AwaitingTarget)


@dataclass(frozen=True)
class _NudgeHit:
    ret: CastReticle
    frame: Frame
    rolled_back: bool


@dataclass(frozen=True)
class _NudgeSlipped:
    last_frame: Frame


_NudgeOutcome = _NudgeHit | _NudgeSlipped


def _accept_any_reticle(_ret: CastReticle) -> bool:
    return True

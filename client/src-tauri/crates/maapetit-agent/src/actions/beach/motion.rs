use super::Point;

// Independent axes have identical covariance, even during camera resets.
// Keep both off-diagonals so rounding follows F P Fᵀ and (I-KH)P.
pub(super) struct Motion {
    pub pos: Point,
    pub vel: Point,
    acc: Point,
    cov: [f64; 4],
    dt: f64,
    steady: bool,
}
impl Motion {
    pub fn new(pos: Point) -> Self {
        Self {
            pos,
            vel: (0., 0.),
            acc: (0., 0.),
            cov: [25., 0., 0., 25000.],
            dt: 0.06,
            steady: false,
        }
    }
    fn damp(&mut self, v: f64, a: f64) {
        self.vel.0 *= v;
        self.vel.1 *= v;
        self.acc.0 *= a;
        self.acc.1 *= a;
    }
    pub fn predict(&mut self, dt: f64, (x, y): Point) {
        let t = dt.clamp(0.01, 0.25);
        self.dt = t;
        if x.is_finite() && y.is_finite() && (x.abs() > 0.1 || y.abs() > 0.1) {
            self.pos.0 += x.clamp(-460., 460.);
            self.pos.1 += y.clamp(-240., 240.);
            if x.abs() >= 45. || y.abs() >= 20. {
                self.damp(0.8, 0.5)
            }
        }
        self.pos.0 += t * self.vel.0;
        self.pos.1 += t * self.vel.1;
        self.damp(0.97, 1.);
        let [a, b, c, d] = self.cov;
        self.cov = [
            a + t * c + (b + t * d) * t + 24. * t,
            (b + t * d) * 0.97,
            0.97 * c + 0.97 * d * t,
            0.97 * d * 0.97 + 9000. * t,
        ];
    }
    pub fn update(&mut self, p: Point, moved: bool, yaw: f64, pitch: i32) {
        let [a, b, c, d] = self.cov;
        if moved || yaw.abs() >= 8.5 || pitch.abs() >= 50 {
            self.pos = p;
            self.damp(0.88, 0.6);
            self.cov = [25., 0., 0., d];
            return;
        }
        let noise = 20. + (yaw * 18.).powi(2) + (pitch as f64 * 0.6).powi(2);
        let inv = 1. / (a + noise);
        let (kp, kv) = (a * inv, c * inv);
        let (x, y) = (p.0 - self.pos.0, p.1 - self.pos.1);
        let prev = self.vel;
        self.pos.0 += kp * x;
        self.pos.1 += kp * y;
        self.vel = (
            (prev.0 + kv * x).clamp(-520., 520.),
            (prev.1 + kv * y).clamp(-420., 420.),
        );
        self.cov = [(1. - kp) * a, (1. - kp) * b, c - kv * a, d - kv * b];
        if self.steady && yaw.abs() < 6. && pitch.abs() < 20 {
            let smooth =
                |dv: f64, a: f64| 0.30 * (dv / self.dt.max(0.02)).clamp(-900., 900.) + 0.70 * a;
            self.acc = (
                smooth(self.vel.0 - prev.0, self.acc.0),
                smooth(self.vel.1 - prev.1, self.acc.1),
            );
        }
        self.steady = true;
    }
    pub fn lead(&self, t: f64) -> Point {
        let t = t.clamp(0., 0.35);
        let delta = |v: f64, a: f64, limit: f64| (v * t + 0.5 * a * t * t).clamp(-limit, limit);
        (
            (self.pos.0 + delta(self.vel.0, self.acc.0, 95.)).clamp(20., 1260.),
            (self.pos.1 + delta(self.vel.1, self.acc.1, 55.)).clamp(20., 700.),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(super) struct Walk {
    pub side: i8,
    pub forward: i8,
}
impl Walk {
    pub const STOP: Self = Self {
        side: 0,
        forward: 0,
    };
    pub const FORWARD: Self = Self {
        side: 0,
        forward: 1,
    };
    pub fn bearing(deg: f64) -> Self {
        let angle = (deg + 180.).rem_euclid(360.) - 180.;
        let size = angle.abs();
        Self {
            side: if size <= 22.5 || size > 157.5 {
                0
            } else {
                angle.signum() as i8
            },
            forward: if size <= 67.5 {
                1
            } else if size <= 112.5 {
                0
            } else {
                -1
            },
        }
    }
    pub fn relative(self, sweep: i32, scale: f64) -> f64 {
        (self.side as f64).atan2(self.forward as f64).to_degrees() - sweep as f64 / scale
    }
    pub fn realign(self, sweep: i32, scale: f64) -> (i32, Self) {
        let angle = self.relative(sweep, scale);
        let dx = ((angle - 45. * (angle / 45.).round_ties_even()) * scale).round_ties_even() as i32;
        (dx, Self::bearing(angle - dx as f64 / scale))
    }
}

#[derive(Debug)]
pub(super) struct Steering {
    pub angle: f64,
    pub ahead: f64,
    pub radial: f64,
    pub arrival: bool,
    pub strafe: i8,
    pub bearing: f64,
    pub walk: Walk,
}
pub(super) fn steer(
    aim: Point,
    target: Point,
    feet: f64,
    scale: f64,
    top: f64,
    escape: f64,
    last: f64,
) -> Steering {
    let scale = scale.max(0.5);
    let x = target.0 - 640.;
    let ahead = (feet - target.1) / scale;
    let radial = x.hypot(ahead);
    let top = top.clamp(0., 1.);
    let cam = x.atan2(760.).to_degrees();
    let ground = |f: f64| x.atan2((ahead * f).max(95.)).to_degrees();
    let oblique = if ahead < 180. && x.abs() > 85. {
        0.55 * ground(1.45) + 0.45 * cam
    } else {
        cam
    };
    let polar = ground(1.15) * (0.62 * (radial / 155.).clamp(0.35, 1.));
    let angle = if ahead < -18. {
        let side = if x.abs() >= 24. {
            x
        } else if escape != 0. {
            escape
        } else if last != 0. {
            last
        } else {
            1.
        };
        (if top < 0.6 { 38_f64 } else { 28. }).copysign(side)
    } else {
        (1. - top) * oblique + top * polar
    };
    let bearing = (aim.0 - 640.)
        .atan2((feet - aim.1) / scale * (1.45 - 0.45 * top))
        .to_degrees();
    let arrival = radial <= 155. && ahead <= 135.;
    let strafe = if arrival && ahead >= -20. && (38.0..=165.).contains(&x.abs()) {
        x.signum() as i8
    } else {
        0
    };
    Steering {
        angle,
        ahead,
        radial,
        arrival,
        strafe,
        bearing,
        walk: Walk::bearing(bearing),
    }
}

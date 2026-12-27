use super::{lane::part, motion::Walk, Detection};
fn depth(m: &[u8], side: i8) -> f64 {
    let x = if side < 0 { 32 } else { 186 };
    part(m, [x, 81, x + 102, 154], |v| v == 1)
}
pub(super) fn avoid(
    rocks: &[Detection],
    m: &[u8],
    sea: i8,
    forced: Option<i8>,
    offset: f64,
) -> Option<(Walk, f64)> {
    let (mut l, mut r, mut base) = (1280f64, 0f64, 0f64);
    for d in rocks {
        let [x, y, z, b] = d.rect;
        if b >= 355. && y <= 610. && x <= 755. && z >= 525. {
            l = l.min(x);
            r = r.max(z);
            base = base.max(b)
        }
    }
    if base == 0. {
        return None;
    }
    let side = forced.unwrap_or_else(|| {
        let center = (l + r) * 0.5;
        let score = |s: i8, space: f64| {
            space.max(0.) - depth(m, s) * 650. + if sea == -s { 240. } else { 0. }
        };
        let left = score(-1, l) + if center > 685. { 90. } else { 0. };
        let right = score(1, 1280. - r) + if center < 595. { 90. } else { 0. };
        if left >= right {
            -1
        } else {
            1
        }
    });
    let (forward, angle) = if base >= 500. {
        (-1, 18.)
    } else if base >= 435. {
        (0, 15.)
    } else {
        (1, 12.)
    };
    let mut yaw = angle * side as f64;
    if (offset + yaw).abs() > 48. && offset * yaw > 0. {
        yaw = (48. - offset.abs()).max(0.).copysign(yaw)
    }
    Some((Walk { forward, side }, yaw))
}
#[derive(Default)]
pub(super) struct Orbit {
    start: Option<f64>,
    until: f64,
    side: i8,
    angle: f64,
}
fn candidate(rocks: &[Detection]) -> bool {
    rocks.iter().any(|d| {
        d.id == 14
            && d.score >= 0.45
            && (340.0..=480.).contains(&d.rect[3])
            && d.rect[2] - d.rect[0] >= 105.
            && (210.0..=1070.).contains(&d.center().0)
    })
}
impl Orbit {
    pub fn reset(&mut self, now: f64, cooldown: bool) {
        if cooldown {
            self.until = self.until.max(now + 16.)
        } else if self.start.is_some() {
            self.until = self.until.max(now + 10.)
        }
        self.start = None;
        self.angle = 0.;
    }
    pub fn start(&mut self, rocks: &[Detection], m: &[u8], sea: i8, now: f64) -> bool {
        if self.start.is_some() || now < self.until || sea == 0 || !candidate(rocks) {
            return false;
        }
        let (inland, out) = (depth(m, -sea), depth(m, sea));
        if inland.min(out) > 0.30 {
            return false;
        }
        self.side = if inland > 0.25 && out < 0.15 {
            sea
        } else {
            -sea
        };
        self.start = Some(now);
        self.angle = 0.;
        true
    }
    pub fn step(&mut self, rocks: &[Detection], m: &[u8], now: f64) -> Option<(Walk, f64)> {
        let elapsed = now - self.start?;
        let deep = part(m, [122, 67, 198, 125], |v| v == 1) >= 0.28;
        if deep || elapsed >= 2.2 {
            let unwind = if deep {
                0.
            } else {
                (-self.angle * 0.70).clamp(-24., 24.)
            };
            self.reset(now, true);
            return Some((Walk::STOP, unwind));
        }
        let blocked = rocks.iter().any(|d| {
            d.id == 14
                && d.score >= 0.45
                && d.rect[3] >= 355.
                && d.rect[0] <= 750.
                && d.rect[2] >= 530.
        });
        let (keys, step, cap) = if blocked {
            (
                Walk {
                    forward: 0,
                    side: self.side,
                },
                4.5,
                20.,
            )
        } else if elapsed < 2.2 * 0.55 {
            (
                Walk {
                    forward: 1,
                    side: self.side,
                },
                5.,
                24.,
            )
        } else {
            (Walk::FORWARD, if candidate(rocks) { 4. } else { 0. }, 32.)
        };
        let yaw = if self.angle.abs() < cap {
            -step * self.side as f64
        } else {
            0.
        };
        self.angle += yaw;
        Some((keys, yaw))
    }
}
#[test]
fn interrupted_orbit_keeps_cooldown_and_never_walks_into_center() {
    let mut orbit = Orbit::default();
    let m = vec![3; 320 * 192];
    let rocks = [Detection {
        id: 14,
        score: 0.8,
        rect: [520., 300., 760., 408.],
        warning: None,
    }];
    assert!(orbit.start(&rocks, &m, 1, 0.));
    assert_eq!(
        orbit.step(&rocks, &m, 0.1),
        Some((
            Walk {
                forward: 0,
                side: -1
            },
            4.5
        ))
    );
    orbit.reset(0.2, false);
    assert!(!orbit.start(&rocks, &m, 1, 10.1));
    assert!(orbit.start(&rocks, &m, 1, 10.2))
}

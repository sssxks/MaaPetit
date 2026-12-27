use super::road::{Reason, Road};

#[derive(Clone, Copy, Debug)]
pub(super) struct Target {
    pub at: f64,
    pub hits: u32,
    pub first: f64,
    pub done: bool,
    pub inferred: bool,
}
pub(super) struct Junction {
    pub at: f64,
    pub turn: i32,
    pub seen: u32,
    pub looks: u32,
    passes: u32,
    samples: Vec<(f64, f64)>,
}
impl Junction {
    pub fn valid(&self) -> bool {
        self.passes < self.seen.max(2)
    }
}
#[derive(Default)]
pub(super) struct Track {
    pub dir: i32,
    pub pos: f64,
    pub walked: f64,
    pub tiles: Vec<Target>,
    pub ends: Vec<Junction>,
    veto: Vec<f64>,
}
pub(super) fn pitch(y: f64) -> f64 {
    100. + (y - 450.) * (6.5 / 67.)
}
impl Track {
    pub fn new(dir: i32) -> Self {
        Self {
            dir,
            ..Self::default()
        }
    }
    pub fn moved(&mut self, d: f64) {
        self.pos += d;
        self.walked += d.abs();
    }
    pub fn fwd(&self, x: f64) -> f64 {
        (x - self.pos) * self.dir as f64
    }
    fn align(&self, seen: &[f64]) -> f64 {
        let known = || self.tiles.iter().filter(|r| !r.inferred || r.hits > 2);
        let mut best = (0, 0, f64::NEG_INFINITY, f64::NEG_INFINITY);
        let mut correction = 0.;
        for &s in seen {
            for t in known().filter(|t| (t.at - s).abs() <= 95.) {
                let d = ((t.at - s) * 10.).round_ties_even() / 10.;
                let (mut n, mut votes, mut sum) = (0, 0, 0.);
                for &x in seen {
                    let err = |t: &Target| (t.at - (x + d)).abs();
                    if let Some(r) = known()
                        .min_by(|a, b| err(a).total_cmp(&err(b)))
                        .filter(|r| err(r) <= 20.)
                    {
                        n += 1;
                        votes += r.hits;
                        sum += r.at - x;
                    }
                }
                let rank = (n, votes, -d.abs(), -d);
                if n > 0 && rank > best {
                    best = rank;
                    correction = if n >= 2 {
                        sum / n as f64
                    } else if votes >= 2 && sum.abs() <= 40. {
                        sum * 0.5
                    } else {
                        0.
                    };
                }
            }
        }
        correction
    }
    fn record(&mut self, x: f64, turn: i32) {
        if x.abs() < 100. || self.veto.iter().any(|p| (p - x).abs() <= 60.) {
            return;
        }
        let d = (x - self.pos).abs();
        if let Some(r) = self
            .ends
            .iter_mut()
            .find(|r| r.turn == turn && (r.at - x).abs() <= 60. + d * 0.25)
        {
            r.samples.push((x, d));
            r.samples.sort_by(|a, b| a.1.total_cmp(&b.1));
            r.samples.truncate(3);
            let mut p: Vec<_> = r.samples.iter().map(|t| t.0).collect();
            p.sort_by(f64::total_cmp);
            r.at = (p[(p.len() - 1) / 2] + p[p.len() / 2]) * 0.5;
            r.seen += 1;
        } else {
            self.ends.push(Junction {
                at: x,
                turn,
                seen: 1,
                passes: 0,
                samples: vec![(x, d)],
                looks: 0,
            });
        }
    }
    pub fn observe(&mut self, r: &Road, step: u32) {
        let seen: Vec<_> = r
            .tiles
            .iter()
            .filter(|t| t.side == 1)
            .map(|t| self.pos + (t.x - 640.) * 100. / pitch(r.y + r.k * (t.x.trunc() - 640.) - 67.))
            .collect();
        let fix = self.align(&seen);
        self.pos += fix;
        for u in seen {
            let x = u + fix;
            let dist = |t: &Target| (t.at - x).abs();
            match self
                .tiles
                .iter_mut()
                .min_by(|a, b| dist(a).total_cmp(&dist(b)))
            {
                Some(t) if dist(t) <= 60. => {
                    let n = t.hits.min(7) as f64;
                    t.at = (t.at * n + x) / (n + 1.);
                    t.hits += 1;
                    t.inferred = false;
                }
                Some(t) if dist(t) <= 110. => {}
                _ => {
                    let d = self.fwd(x);
                    self.tiles.push(Target {
                        at: x,
                        hits: 1,
                        done: false,
                        inferred: false,
                        first: if step == 0 { d.max(0.) } else { d },
                    });
                }
            }
        }
        self.tiles.sort_by(|a, b| a.at.total_cmp(&b.at));
        let e = r.end(self.dir);
        let sign = self.dir as f64;
        if let Some(x) = e.x {
            let u = self.pos + x - 640.;
            if matches!(e.reason, Reason::Edge | Reason::Hidden) {
                for end in &mut self.ends {
                    if (u - end.at) * sign >= 80. && (end.at - self.pos) * sign > -40. {
                        end.passes += 1;
                    }
                }
            }
            if let Some((d, x)) = e.turn {
                self.record(self.pos + x - 640., d);
            } else if e.reason == Reason::Stop {
                self.record(u, 0);
            }
        }
        if let [(d, x)] = r.feet.as_slice() {
            if e.x
                .is_none_or(|x| e.reason != Reason::Edge && (x - 640.).abs() <= 215.)
            {
                let u = self.pos + x - 640.;
                self.record(u, *d);
                self.ends.retain(|r| {
                    r.turn != *d
                        || !((r.at - u) * sign > 60.
                            && (r.at - u) * sign <= 260.
                            && r.samples[0].1 > 120.)
                });
            }
        }
    }
    pub fn veto(&mut self, i: usize) {
        self.veto.push(self.ends.remove(i).at);
    }
    pub fn stop(&self) -> Option<usize> {
        let near = |r: &Junction| r.valid() && r.seen >= 2 && self.fwd(r.at) > -100.;
        let cmp = |a: &&Junction, b: &&Junction| self.fwd(a.at).total_cmp(&self.fwd(b.at));
        let r = if self.ends.iter().any(near) {
            self.ends
                .iter()
                .filter(|r| {
                    near(r)
                        && (r.turn != 0
                            || !self
                                .ends
                                .iter()
                                .any(|e| e.turn != 0 && e.valid() && (e.at - r.at).abs() <= 120.))
                })
                .min_by(cmp)
        } else {
            self.ends
                .iter()
                .filter(|r| r.valid() && r.seen >= 2 && r.turn != 0 && self.fwd(r.at) > -450.)
                .max_by(cmp)
        }?;
        self.ends.iter().position(|e| std::ptr::eq(e, r))
    }
    pub fn target(&self, limit: Option<usize>) -> Option<usize> {
        self.tiles
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                let f = self.fwd(r.at);
                !r.done
                    && (r.hits >= 2 || (-160.0..=160.).contains(&f))
                    && (f >= -160. || r.first < -90. && f >= -420.)
                    && !self
                        .ends
                        .iter()
                        .any(|e| e.valid() && e.turn != 0 && (e.at - r.at).abs() <= 70.)
                    && limit.is_none_or(|i| {
                        let e = &self.ends[i];
                        f <= self.fwd(e.at) + if e.turn == 0 { 60. } else { -30. }
                    })
            })
            .min_by(|(_, a), (_, b)| self.fwd(a.at).total_cmp(&self.fwd(b.at)))
            .map(|(i, _)| i)
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires local Python TREE_ORACLE replay data"]
fn replay_tracking() {
    type Sample = (f64, f64, Vec<(f64, u32)>, Option<f64>, Option<f64>);
    let path = std::env::var_os("TREE_ORACLE").unwrap();
    let dir = std::path::Path::new(&path).parent().unwrap();
    let cases: Vec<(i32, usize, String, String, Vec<Sample>)> =
        serde_json::from_slice(&std::fs::read(dir.join("track.json")).unwrap()).unwrap();
    let mut boundaries = Vec::new();
    for (dir_sign, i, y, k, samples) in cases {
        let frame = std::fs::read(dir.join(format!("side{i}.bgr"))).unwrap();
        let mut road = super::road::Scene::new(&frame).see().unwrap();
        // The 95 px cutoff is sensitive to the last bit of the LAPACK fit.
        // Feed the exact Python fit into this tracker unit test. The road
        // replay independently validates both fits on these same frames.
        assert!((road.y - y.parse::<f64>().unwrap()).abs() < 1e-6);
        assert!((road.k - k.parse::<f64>().unwrap()).abs() < 1e-6);
        let raw = road.clone();
        let mut native = Track::new(dir_sign);
        road.y = y.parse().unwrap();
        road.k = k.parse().unwrap();
        let mut track = Track::new(dir_sign);
        for (j, (m, pos, tiles, end, tgt)) in samples.into_iter().enumerate() {
            native.moved(m);
            native.observe(&raw, j as u32);
            let halt = native.stop();
            let aim = native.target(halt);
            if (native.pos - pos).abs() > 1e-6 {
                assert_eq!(m.abs(), 95., "unexpected drift on {dir_sign}/{i}/{j}");
                boundaries.push((dir_sign, i, native.pos, pos));
            } else {
                assert_eq!(
                    aim,
                    tgt.and_then(|x| tiles.iter().position(|p| (p.0 - x).abs() < 1e-6))
                );
                assert_eq!(halt.is_some(), end.is_some());
            }
            if let Some(index) = aim.filter(|_| j == 2) {
                native.tiles[index].done = true;
            }
            if let Some(index) = halt.filter(|_| j == 4) {
                native.veto(index);
            }
            track.moved(m);
            track.observe(&road, j as u32);
            let stop = track.stop();
            let target = track.target(stop);
            let near =
                |x: f64, y: f64| assert!((x - y).abs() < 1e-6, "{dir_sign}/{i}/{j}: {x} != {y}");
            near(track.pos, pos);
            assert_eq!(track.tiles.len(), tiles.len(), "{dir_sign}/{i}/{j}");
            for (r, (x, n)) in track.tiles.iter().zip(tiles) {
                near(r.at, x);
                assert_eq!(r.hits, n);
            }
            near(stop.map_or(-1e9, |k| track.ends[k].at), end.unwrap_or(-1e9));
            near(
                target.map_or(-1e9, |k| track.tiles[k].at),
                tgt.unwrap_or(-1e9),
            );
            if let Some(k) = target.filter(|_| j == 2) {
                track.tiles[k].done = true;
            }
            if let Some(k) = stop.filter(|_| j == 4) {
                track.veto(k);
            }
        }
    }
    eprintln!("Native road fit differing at the exact 95 px cutoff: {boundaries:?}");
}

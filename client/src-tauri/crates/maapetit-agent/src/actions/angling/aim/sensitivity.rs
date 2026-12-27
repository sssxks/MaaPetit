//! Keep the cross-cast fit frozen for the duration of a single cast.
//! Within a cast, independent corrections can still calibrate each axis.
use super::{calibration::Calibration, feedback::Input};
use petit_game::{
    Correction,
    FlickDirection::{X, Y},
    FlickModel, FlickMotion, FlickObservation, FlickTrial, GainObservation, ReticleCalibration,
    ReticleControl, Swim,
};

#[derive(Default)]
pub(super) struct Adaptation {
    model: FlickModel,
    cache: Option<Calibration>,
    overruns: u8,
}

impl Adaptation {
    pub fn load(cache: Calibration) -> Self {
        Self {
            model: cache.load().unwrap_or_default(),
            cache: Some(cache),
            ..Default::default()
        }
    }

    pub fn start(&mut self, flick: bool) -> Option<FlickTrial> {
        flick.then(|| self.model.snapshot())
    }

    pub fn finish(&mut self, trial: &FlickTrial, success: bool) {
        let reports = self.model.commit(trial, success);
        if success && reports.iter().flatten().any(|r| r.updated) {
            if let Some(cache) = &self.cache {
                if let Err(error) = cache.save(&self.model) {
                    eprintln!("甩狙倍率缓存写入失败，本次任务继续使用内存校准。{error}");
                }
            }
        }
    }

    pub fn allow_direct(&mut self) -> bool {
        if self.overruns < 2 {
            true
        } else {
            self.overruns = 0;
            false
        }
    }

    pub fn record(&mut self, crossed: bool) {
        self.overruns = if crossed {
            self.overruns.saturating_add(1)
        } else {
            0
        };
    }

    pub fn direct(&self) -> Correction {
        Correction::Direct {
            overran: self.overruns > 0,
        }
    }
}

pub(super) struct Sensitivity {
    pub control: ReticleControl,
    samples: ReticleCalibration,
    trial: Option<FlickTrial>,
    vertical: f64,
    z: f64,
}

impl Default for Sensitivity {
    fn default() -> Self {
        Self {
            control: ReticleControl {
                gains: [3.2; 2],
                confidence: [0; 2],
                calibrated: false,
                flick: false,
                chunks: ReticleControl::MAX_CHUNKS,
            },
            samples: ReticleCalibration::default(),
            trial: None,
            vertical: 1.,
            z: 0.,
        }
    }
}

impl Sensitivity {
    pub fn for_scale(vertical: f64) -> Self {
        let mut gains = Self {
            vertical,
            ..Default::default()
        };
        gains.control.gains[1] /= vertical;
        gains
    }

    pub fn start(&mut self, trial: Option<FlickTrial>) {
        self.samples = ReticleCalibration::default();
        self.z = 0.;
        self.trial = trial;
        let control = &mut self.control;
        control.chunks = ReticleControl::MAX_CHUNKS;
        if let Some(trial) = &self.trial {
            control.flick = true;
            control.calibrated = trial.frozen.iter().any(|axis| axis.weight > 0.);
            control.gains = [trial.gain(X, self.z), trial.gain(Y, self.z) / self.vertical];
            control.confidence = [X, Y].map(|axis| trial.confidence(axis, self.z));
        } else {
            for (gain, scale) in control.gains.iter_mut().zip([1., self.vertical]) {
                *gain = (*gain * scale * 10000.)
                    .round_ties_even()
                    .clamp(5000., 100000.)
                    / 10000.
                    / scale;
            }
        }
    }

    pub fn finish(&mut self, session: &mut Adaptation, success: bool) {
        if let Some(trial) = self.trial.take() {
            session.finish(&trial, success);
        }
    }

    pub fn observe(&mut self, sample: GainObservation) {
        let control = &mut self.control;
        let learned = self.samples.learn(control.gains, sample);
        for (axis, proposal) in learned.into_iter().enumerate() {
            if let Some(gain) = proposal {
                control.gains[axis] = gain;
                if !control.flick {
                    control.confidence[axis] = (control.confidence[axis] + 1).min(2);
                }
                control.calibrated = true;
            }
        }
    }

    pub fn settle(&mut self, input: &Input, after: &FlickObservation, shift: [f64; 2]) {
        if let Some(trial) = &mut self.trial {
            // Discontinuous observations and probes are not evidence for
            // the next cast. Local control still sees the measured ring.
            let _ = trial.settle(&input.motion, after);
        }
        self.observe(GainObservation {
            sent: input.sent(),
            travel: input.travel(after.reticle_xy, shift),
            flick: self.control.flick,
            direct: input.motion.direct,
            red: after.red,
        });
    }

    fn perspective(&self, from: f64, to: f64, dy: i32) -> f64 {
        self.trial.as_ref().map_or(0., |trial| {
            trial.perspective(from, to, i64::from(dy), self.vertical, 1280., self.z)
        })
    }

    pub fn approach(
        &mut self,
        before: &FlickObservation,
        aim: [f64; 2],
        distance: f64,
        correction: Correction,
    ) -> [i32; 2] {
        let [u, v] = before.reticle_xy;
        if let Some(trial) = &self.trial {
            let old = trial.gain(Y, self.z);
            self.z = FlickTrial::plan_z(v, aim[1], 720.);
            self.control.gains[1] *= trial.gain(Y, self.z) / old;
            self.control.confidence = [X, Y].map(|axis| trial.confidence(axis, self.z));
        }
        let coupling = self.trial.as_ref().map_or(0., |t| t.frozen[0].coupling());
        self.control.approach(
            [aim[0] - u, aim[1] - v],
            distance,
            before.red,
            correction,
            |dy| coupling * self.perspective(u, aim[0], dy),
        )
    }

    pub fn record(&self, before: FlickObservation, move_by: Move, swim: Swim) -> Input {
        let Move {
            sent,
            aim,
            direct,
            probing,
        } = move_by;
        let base = self.trial.as_ref().map_or(
            [self.control.gains[0], self.control.gains[1] * self.vertical],
            |t| [X, Y].map(|a| t.gain(a, self.z)),
        );
        let speed = if swim.samples >= 2 {
            swim.velocity.into()
        } else {
            [0.; 2]
        };
        let [x, y] = before.reticle_xy;
        Input {
            near: !direct && (aim[0] - x).hypot(aim[1] - y) <= 50.,
            motion: FlickMotion {
                before,
                sent: sent.map(i64::from),
                aim_y: aim[1],
                frame_h: 720.,
                vertical_scale: self.vertical,
                expected: [
                    f64::from(sent[0]) / base[0],
                    f64::from(sent[1]) * self.vertical / base[1],
                ],
                direct,
                probing,
                retry: false,
                speed,
                perspective: self.perspective(x, aim[0], sent[1]),
            },
        }
    }
}

pub(super) struct Move {
    pub sent: [i32; 2],
    pub aim: [f64; 2],
    pub direct: bool,
    pub probing: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn skip_one_direct_move_after_two_overruns() {
        let mut session = Adaptation::default();
        session.record(true);
        assert!(session.allow_direct());
        session.record(true);
        assert!(!session.allow_direct());
        assert!(session.allow_direct());
    }
}

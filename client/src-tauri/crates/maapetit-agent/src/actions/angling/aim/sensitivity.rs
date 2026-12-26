//! Keep the cross-cast fit frozen for the duration of a single cast.
//! Within a cast, independent corrections can still calibrate each axis.
use super::feedback::Input;
use petit_game::{
    Correction,
    FlickDirection::{X, Y},
    FlickModel, FlickMotion, FlickObservation, FlickTrial, GainObservation, ReticleCalibration,
    ReticleControl, Swim,
};

#[derive(Default)]
pub(super) struct Adaptation {
    model: FlickModel,
    overruns: u8,
}

impl Adaptation {
    pub fn start(&mut self, flick: bool) -> Option<FlickTrial> {
        flick.then(|| self.model.snapshot())
    }

    pub fn finish(&mut self, trial: &FlickTrial, success: bool) {
        self.model.commit(trial, success);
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
            z: 0.,
        }
    }
}

impl Sensitivity {
    pub fn start(&mut self, trial: Option<FlickTrial>) {
        self.samples = ReticleCalibration::default();
        self.z = 0.;
        self.trial = trial;
        let control = &mut self.control;
        control.chunks = ReticleControl::MAX_CHUNKS;
        if let Some(trial) = &self.trial {
            control.flick = true;
            control.calibrated = trial.frozen.iter().any(|axis| axis.weight > 0.);
            control.gains = [X, Y].map(|axis| trial.gain(axis, self.z));
            control.confidence = [X, Y].map(|axis| trial.confidence(axis, self.z));
        } else {
            for gain in &mut control.gains {
                *gain = (*gain * 10000.).round_ties_even().clamp(5000., 100000.) / 10000.;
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
            trial.perspective(from, to, i64::from(dy), 1., 1280., self.z)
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
        let base = self
            .trial
            .as_ref()
            .map_or(self.control.gains, |t| [X, Y].map(|a| t.gain(a, self.z)));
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
                vertical_scale: 1.,
                expected: std::array::from_fn(|i| f64::from(sent[i]) / base[i]),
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

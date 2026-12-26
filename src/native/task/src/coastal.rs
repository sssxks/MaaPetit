//! One cast, using observations from a game adapter. The host owns input and time.
use crate::fishing::{BiteAction, BiteWait, Reel, ReelAction};
use std::time::Duration;

#[derive(Clone, Copy)]
pub struct CastTiming {
    pub bite: Duration,
    pub reel: Duration,
}

impl Default for CastTiming {
    fn default() -> Self {
        Self {
            bite: Duration::from_secs(24),
            // Strong fish can still be pulling after half a minute.
            reel: Duration::from_secs(45),
        }
    }
}

#[derive(Default)]
pub struct Observation {
    pub ready: bool,
    pub line_out: bool,
    pub fish: bool,
    pub hit: bool,
    pub bite: bool,
    pub reel: bool,
    pub red: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Aim,
    Adjust,
    Release,
    Wait,
    Hold,
    Rest,
    NotReady,
    NoFish,
    NoBite,
    Cancelled,
    NoReel,
    Finished,
    Timeout,
}

#[derive(Default)]
pub enum Cast {
    #[default]
    Idle,
    Aiming {
        start: u64,
        attempts: u8,
    },
    Waiting {
        start: u64,
        wait: BiteWait,
    },
    Reeling {
        start: u64,
        reel: Reel,
    },
    Stopped(Action),
}

impl Cast {
    pub(crate) fn aim_expired(&self, now: u64) -> bool {
        matches!(self,Self::Aiming{start,attempts} if *attempts>=9 || now.saturating_sub(*start)>=7000)
    }

    fn stop(&mut self, result: Action) -> Action {
        *self = Self::Stopped(result);
        result
    }

    /// Use a monotonic clock. The host timestamps completed input events so
    /// slow transports don't shorten the rest interval under tension.
    pub fn step(&mut self, now: u64, obs: Observation, held: bool, since_input: u64) -> Action {
        self.step_with(now, obs, held, since_input, CastTiming::default())
    }

    pub(crate) fn step_with(
        &mut self,
        now: u64,
        obs: Observation,
        held: bool,
        since_input: u64,
        timing: CastTiming,
    ) -> Action {
        let expired = self.aim_expired(now);
        match self {
            Self::Idle => {
                if !obs.ready {
                    return self.stop(Action::NotReady);
                }
                if !obs.fish {
                    return self.stop(Action::NoFish);
                }
                *self = Self::Aiming {
                    start: now,
                    attempts: 0,
                };
                Action::Aim
            }
            Self::Aiming { attempts, .. } => {
                if obs.hit || expired {
                    *self = Self::Waiting {
                        start: now,
                        wait: BiteWait::new(timing.bite.as_secs_f64()),
                    };
                    Action::Release
                } else {
                    *attempts += 1;
                    Action::Adjust
                }
            }
            Self::Waiting { start, wait } => {
                let elapsed_s = now.saturating_sub(*start) as f64 / 1000.;
                match wait.step(elapsed_s, obs.bite, obs.ready) {
                    BiteAction::Timeout => return self.stop(Action::NoBite),
                    BiteAction::Cancelled => return self.stop(Action::Cancelled),
                    BiteAction::Wait => return Action::Wait,
                    BiteAction::Hook => {}
                }
                *self = Self::Reeling {
                    start: now,
                    reel: Reel::default(),
                };
                Action::Hold
            }
            Self::Reeling { start, reel } => {
                match reel.update_with_limit(
                    now.saturating_sub(*start),
                    obs.reel,
                    obs.red,
                    held,
                    since_input,
                    timing.reel,
                ) {
                    ReelAction::Hold => Action::Hold,
                    ReelAction::Rest => Action::Rest,
                    ReelAction::Finished => self.stop(Action::Finished),
                    ReelAction::Timeout => self.stop(Action::Timeout),
                    ReelAction::NoReel => self.stop(Action::NoReel),
                }
            }
            Self::Stopped(result) => *result,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Action::*, Cast, Observation};

    #[test]
    fn one_cast_with_tension_and_no_recast() {
        let mut cast = Cast::default();
        let idle = || Observation {
            ready: true,
            fish: true,
            ..Default::default()
        };
        assert_eq!(cast.step(0, idle(), false, 0), Aim);
        assert_eq!(cast.step(1200, idle(), true, 1200), Adjust);
        assert_eq!(
            cast.step(
                1800,
                Observation {
                    hit: true,
                    ..idle()
                },
                true,
                600
            ),
            Release
        );
        assert_eq!(cast.step(2500, idle(), false, 700), Wait);
        assert_eq!(
            cast.step(
                4000,
                Observation {
                    bite: true,
                    ..idle()
                },
                false,
                2200
            ),
            Hold
        );
        assert_eq!(
            cast.step(
                4900,
                Observation {
                    reel: true,
                    red: true,
                    ..idle()
                },
                true,
                900
            ),
            Rest
        );
        assert_eq!(
            cast.step(
                5100,
                Observation {
                    reel: true,
                    ..idle()
                },
                false,
                200
            ),
            Hold
        );
        assert_eq!(cast.step(5600, idle(), true, 500), Rest);
        assert_eq!(cast.step(5800, idle(), false, 200), Finished);
        assert_eq!(cast.step(6000, idle(), false, 400), Finished);
    }

    #[test]
    fn missed_target_still_watches_for_bite_but_expires() {
        let mut cast = Cast::default();
        let obs = || Observation {
            ready: true,
            fish: true,
            ..Default::default()
        };
        assert_eq!(cast.step(1, obs(), false, 0), Aim);
        assert_eq!(cast.step(7100, obs(), true, 7099), Release);
        assert_eq!(cast.step(31099, obs(), false, 23999), Wait);
        assert_eq!(
            cast.step(
                31100,
                Observation {
                    bite: true,
                    ..obs()
                },
                false,
                24000
            ),
            NoBite
        );
    }
}

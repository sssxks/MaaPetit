//! The rod and patrol own the foreground. Only check for gifts on a
//! confirmed, idle HUD, never during a cast, a pier detour or a visit.
use super::{message, Area, Journal, Session};
use crate::actions::{
    claim::{check_footprints, FootprintVisit},
    vision::Frame,
};
use chrono::{NaiveTime, Utc};
use maapetit_account::{FootprintResult, FootprintSchedule, FootprintTiming};
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
pub(super) enum Plan {
    Realtime,
    Periodic { half: bool },
    Scheduled(Option<NaiveTime>),
}

fn daily(raw: &str) -> Option<NaiveTime> {
    let (hour, minute) = raw.split_once([':', '：'])?;
    if !(1..=2).contains(&hour.len())
        || minute.len() != 2
        || !hour
            .bytes()
            .chain(minute.bytes())
            .all(|c| c.is_ascii_digit())
    {
        return None;
    }
    NaiveTime::from_hms_opt(hour.parse().ok()?, minute.parse().ok()?, 0)
}

impl Plan {
    pub(super) fn new(mode: Option<&str>, time: Option<&str>, half: bool) -> Self {
        match mode
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "scheduled" => Self::Scheduled(daily(
                time.map(str::trim)
                    .filter(|v| !v.is_empty())
                    .unwrap_or("05:50"),
            )),
            "periodic" => Self::Periodic { half },
            _ => Self::Realtime,
        }
    }

    pub(super) fn start(self, node: &str) -> Result<Breaks, String> {
        let timing = match self {
            Self::Realtime => {
                return Ok(Breaks::Realtime {
                    checked: None,
                    next: Instant::now(),
                })
            }
            Self::Scheduled(time) => {
                let at = time.unwrap_or_else(|| {
                    message::write(node, "足迹领取时间无效，已改用 05:50。");
                    NaiveTime::from_hms_opt(5, 50, 0).unwrap()
                });
                FootprintTiming::Daily(at)
            }
            Self::Periodic { half: true } => FootprintTiming::HalfHourly,
            Self::Periodic { half: false } => FootprintTiming::Hourly,
        };
        Ok(Breaks::Timed {
            schedule: FootprintSchedule::new(&crate::data_dir(), timing)?,
            daily: matches!(timing, FootprintTiming::Daily(_)),
        })
    }
}

pub(super) enum Breaks {
    Disabled,
    Realtime {
        checked: Option<u32>,
        next: Instant,
    },
    Timed {
        schedule: FootprintSchedule,
        daily: bool,
    },
}

impl Breaks {
    fn visit(
        &mut self,
        now: Instant,
        journal: &Journal,
        read: impl FnOnce(bool) -> super::Result<FootprintVisit>,
    ) -> Result<FootprintVisit, String> {
        Ok(match self {
            Self::Disabled => FootprintVisit::NoBadge,
            Self::Realtime { checked, next } => {
                if checked.replace(journal.fish) == Some(journal.fish) || now < *next {
                    return Ok(FootprintVisit::NoBadge);
                }
                let visit = read(false)?;
                let seconds = match &visit {
                    FootprintVisit::NoBadge => return Ok(FootprintVisit::NoBadge),
                    FootprintVisit::OpenFailed => 180,
                    FootprintVisit::Returned(n) if n.daily + n.permanent == 0 => 300,
                    FootprintVisit::Returned(_) => 25,
                };
                *next = Instant::now() + Duration::from_secs(seconds);
                visit
            }
            Self::Timed { schedule, daily } => {
                let Some(slot) = schedule.pending(Utc::now(), now, journal.account_key())? else {
                    return Ok(FootprintVisit::NoBadge);
                };
                let visit = read(*daily)?;
                match &visit {
                    FootprintVisit::NoBadge => {
                        schedule.record(slot, FootprintResult::NoBadge, Utc::now())?;
                        return Ok(FootprintVisit::NoBadge);
                    }
                    FootprintVisit::OpenFailed => schedule.retry(Instant::now()),
                    FootprintVisit::Returned(n) => {
                        schedule.record(
                            slot,
                            FootprintResult::Collected {
                                permanent: n.permanent,
                                daily: n.daily,
                            },
                            Utc::now(),
                        )?;
                    }
                }
                visit
            }
        })
    }

    /// True if the screen may have changed. Discard the old scan in that case.
    pub(super) fn check(
        &mut self,
        session: &Session<'_>,
        node: &str,
        frame: &Frame<'_>,
        journal: &Journal,
    ) -> Result<bool, String> {
        let visit = self.visit(Instant::now(), journal, |daily| {
            check_footprints(session, frame, daily)
        })?;
        match visit {
            FootprintVisit::Returned(n) => message::write(
                node,
                &format!(
                    "足迹已检查，领取常驻 {} 项、每日 {} 项。",
                    n.permanent, n.daily
                ),
            ),
            FootprintVisit::OpenFailed => {
                message::write(node, "未能打开足迹手册，已返回游戏，稍后再检查。")
            }
            FootprintVisit::NoBadge => return Ok(false),
        }
        Ok(true)
    }
}

pub(super) fn restore_pitch(session: &Session<'_>, area: Area) -> super::Result {
    match area {
        Area::Lake => super::tilt(session, None, 2, 270, 15, 25),
        Area::Coast => super::tilt(session, None, 3, 160, 30, 120),
        Area::Bridge => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_realtime_once_at_start_and_per_catch_obeying_open_failure_cooldown() {
        let mut checks = Plan::Realtime.start("test").unwrap();
        let mut journal = Journal::new("coastal", 1, false).unwrap();
        let start = Instant::now();
        let mut reads = Vec::new();
        for (fish, seconds) in [(0, 0), (0, 1), (1, 30), (1, 190), (2, 200), (3, 210)] {
            journal.fish = fish;
            checks
                .visit(start + Duration::from_secs(seconds), &journal, |daily| {
                    assert!(!daily);
                    reads.push(fish);
                    Ok(if fish == 0 {
                        FootprintVisit::OpenFailed
                    } else {
                        FootprintVisit::NoBadge
                    })
                })
                .unwrap();
        }
        assert_eq!(reads, [0, 2, 3]);
    }
    #[test]
    fn daily_accepts_the_legacy_full_width_separator_and_validates_minutes() {
        assert_eq!(daily("5：50"), NaiveTime::from_hms_opt(5, 50, 0));
        for raw in ["4:7", "24:00", "13:60", "005:30", "+1:15"] {
            assert_eq!(daily(raw), None);
        }
    }
}

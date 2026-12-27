//! The host answers one request at a time. This module owns the lifetime of
//! each cast, including the evidence needed before recording a catch.
use crate::coastal::{Action, Cast, CastTiming, Observation};
use crate::patrol::{Intent, Patrol, PierEdge, Shore, TargetLock};
use crate::target::{Action as Next, Outcome, Reporting, Target};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Single,
    Patrol,
    /// Exercise the same navigation decisions without casting or using food.
    Survey,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Scan,
    Aim,
    Bite,
    Reel,
    Evidence,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    Settle,
    Walk([f32; 2], bool),
    Turn(f32),
    Face([f32; 2]),
    Aim,
    Adjust,
    Wait,
    Hold,
    Rest,
    Release,
    Retract,
    Eat,
    Stop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Complete,
    Deadline,
    LostCoast,
    Blocked,
    Exhausted,
    Interrupted,
    Rod(Action),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gear {
    /// A transient overlay may hide the selector even before the first step.
    /// Drop the target and wait in place for a clear observation.
    Obscured,
    Unavailable,
    Ready,
    Exhausted,
}

pub struct Scan {
    pub gear: Gear,
    pub shore: Option<Shore>,
    /// Reachable open-water target in normalized viewport coordinates.
    pub target: Option<[f32; 2]>,
    pub stalled: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CatchPage {
    Name,
    Description,
}

struct Dialogue {
    next: CatchPage,
    seen: Option<u64>,
}

enum Phase {
    Searching,
    AfterLanding {
        until: u64,
        dialogue: Option<Dialogue>,
    },
    Reacquire {
        lock: TargetLock,
        remaining: u8,
    },
    Fishing(Cast),
    Landing,
    CheckLine {
        start: u64,
        seen: bool,
    },
    Retracting {
        start: u64,
    },
    Stopped(End),
}

#[derive(Clone, Copy, Debug)]
pub struct PatrolLimits {
    casts: u8,
    seconds: u16,
    meals: u8,
}

impl Default for PatrolLimits {
    fn default() -> Self {
        Self {
            casts: 3,
            seconds: 180,
            meals: 0,
        }
    }
}

impl PatrolLimits {
    pub const MAX: Self = Self {
        casts: 12,
        seconds: 720,
        meals: 8,
    };

    pub fn values(self) -> [u32; 3] {
        [self.casts.into(), self.seconds.into(), self.meals.into()]
    }

    pub fn with_meals(mut self, meals: u32) -> Option<Self> {
        if meals > u32::from(Self::MAX.meals) {
            return None;
        }
        self.meals = meals as u8;
        Some(self)
    }

    pub fn new(casts: Option<u32>, seconds: Option<u32>) -> Option<Self> {
        let defaults = Self::default();
        let casts = casts.unwrap_or(u32::from(defaults.casts));
        let seconds = seconds.unwrap_or(u32::from(defaults.seconds));
        if !(1..=u32::from(Self::MAX.casts)).contains(&casts)
            || !(1..=u32::from(Self::MAX.seconds)).contains(&seconds)
        {
            return None;
        }
        Some(Self {
            casts: casts as u8,
            seconds: seconds as u16,
            meals: 0,
        })
    }
}

#[derive(Default)]
enum Energy {
    #[default]
    Normal,
    CheckEmpty,
    Recovering(u64),
    AwaitBite,
}

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Report {
    pub attempts: u32,
    pub bites: u32,
    pub catches: Vec<String>,
    pub meal_requests: u32,
}

pub struct Run {
    timing: CastTiming,
    heartbeat: Option<std::time::Duration>,
    report: Report,
    energy: Energy,
    meals_left: Option<u8>,
    max_casts: Option<u32>,
    mode: Mode,
    deadline: Option<u64>,
    patrol: Patrol,
    stationary: Option<TargetLock>,
    target: Target,
    phase: Phase,
}

impl Run {
    pub fn new(mode: Mode, now: u64) -> Self {
        Self::start(mode, now, PatrolLimits::default())
    }

    pub fn patrol(now: u64, limits: PatrolLimits) -> Self {
        Self::start(Mode::Patrol, now, limits)
    }

    pub fn island() -> Self {
        Self {
            deadline: None,
            max_casts: None,
            meals_left: None,
            patrol: Patrol::island(),
            ..Self::new(Mode::Patrol, 0)
        }
    }

    /// The host enforces catch and session limits at safe points between casts.
    /// An exhausted rod still needs a fresh bite before another food request.
    pub fn continuous(timing: CastTiming, allow_food: bool) -> Self {
        Self {
            timing,
            meals_left: if allow_food { None } else { Some(0) },
            ..Self::island()
        }
    }

    pub fn report(&self) -> &Report {
        &self.report
    }

    /// A successful trip home invalidates every local observation. Keep
    /// the catch ledger, meal guard, configured route and original deadline.
    /// Only a failed search or a safe boundary between casts can resume.
    pub fn relocated(&mut self) -> bool {
        if self.mode != Mode::Patrol
            || self.stationary.is_some()
            || !(self.request() == Request::Scan
                || matches!(self.phase, Phase::Stopped(End::LostCoast)))
        {
            return false;
        }
        self.patrol.relocated();
        self.target = Target::new(false, Reporting::Summary);
        self.phase = Phase::Searching;
        true
    }

    /// A bad landing or a later loss of the shadow can both leave an
    /// empty line. Match the original release time so a late observation
    /// cannot retract the next cast. Single casts always wait for a bite.
    pub fn missed_release(&mut self, released_at: u64) {
        if self.mode == Mode::Patrol
            && let Phase::Fishing(Cast::Waiting { start, wait }) = &mut self.phase
            && released_at == *start
        {
            wait.missed_release();
        }
    }

    /// A mouse cast can be withdrawn onto dry land. Hosts with this control
    /// call this before submitting an unconfirmed aim frame, then verify
    /// cancellation and wait for the rod selector to reappear.
    pub fn aim_expired(&self, now: u64) -> bool {
        self.mode == Mode::Patrol
            && matches!(&self.phase, Phase::Fishing(cast) if cast.aim_expired(now))
    }

    /// A completed sweep or an unreachable target can rule out the cast
    /// before its deadline. The host must still verify a safe withdrawal.
    pub fn cancel_aim(&mut self, now: u64) -> bool {
        if self.mode != Mode::Patrol || !matches!(&self.phase, Phase::Fishing(Cast::Aiming { .. }))
        {
            return false;
        }
        self.phase = Phase::AfterLanding {
            dialogue: None,
            until: now.saturating_add(3000),
        };
        true
    }

    /// A fallback for red-blind adapters. After repeated warnings in a long
    /// fight we can rely on the line. Never release before the wheel appears.
    pub fn with_reel_heartbeat(mut self, interval: std::time::Duration) -> Self {
        self.heartbeat = Some(interval);
        self
    }

    pub fn with_moving_camera(mut self) -> Self {
        self.patrol.moving_camera = true;
        self
    }

    pub fn red_pauses(&self) -> Option<u32> {
        if let Phase::Fishing(Cast::Reeling { reel, .. }) = &self.phase {
            Some(reel.tension().events())
        } else {
            None
        }
    }

    /// At a fixed fishing spot (e.g. a bridge), the water mask can establish
    /// reachability without establishing a safe direction to walk.
    pub fn stationary(timing: CastTiming, allow_food: bool) -> Self {
        Self {
            stationary: Some(TargetLock::default()),
            ..Self::continuous(timing, allow_food)
        }
    }

    /// Run the full-island route for a measurement window. Keep the same
    /// direction, replenishment and in-flight cast policy as an open-ended run.
    pub fn timed_island(now: u64, seconds: u32) -> Option<Self> {
        (seconds > 0).then(|| Self {
            deadline: Some(now.saturating_add(u64::from(seconds) * 1000)),
            ..Self::island()
        })
    }

    pub fn survey(now: u64, seconds: u32) -> Option<Self> {
        let limits = PatrolLimits::new(None, Some(seconds))?;
        // Walk the same route as autonomous fishing, including ramps.
        Some(Self {
            patrol: Patrol::island(),
            ..Self::start(Mode::Survey, now, limits)
        })
    }

    fn start(mode: Mode, now: u64, limits: PatrolLimits) -> Self {
        Self {
            mode,
            timing: CastTiming::default(),
            heartbeat: None,
            max_casts: Some(limits.casts.into()),
            energy: Energy::Normal,
            meals_left: Some(limits.meals),
            report: Report::default(),
            deadline: Some(now.saturating_add(u64::from(limits.seconds) * 1000)),
            patrol: Patrol::default(),
            stationary: None,
            target: Target::new(false, Reporting::Summary),
            phase: match mode {
                Mode::Single => Phase::Fishing(Cast::Idle),
                Mode::Patrol | Mode::Survey => Phase::Searching,
            },
        }
    }

    pub fn request(&self) -> Request {
        match &self.phase {
            Phase::Searching | Phase::AfterLanding { .. } | Phase::Reacquire { .. } => {
                Request::Scan
            }
            Phase::Fishing(Cast::Idle | Cast::Aiming { .. }) => Request::Aim,
            Phase::CheckLine { .. }
            | Phase::Retracting { .. }
            | Phase::Fishing(Cast::Waiting { .. }) => Request::Bite,
            Phase::Fishing(Cast::Reeling { .. }) => Request::Reel,
            Phase::Landing => Request::Evidence,
            Phase::Stopped(_) | Phase::Fishing(Cast::Stopped(_)) => Request::Done,
        }
    }

    pub fn summary(&self) -> Option<(End, &Report)> {
        if let Phase::Stopped(reason) = self.phase {
            Some((reason, &self.report))
        } else {
            None
        }
    }

    fn stop(&mut self, reason: End) -> Command {
        self.phase = Phase::Stopped(reason);
        Command::Stop
    }

    /// The host lost the game or received cancellation. Preserve evidence
    /// already recorded and make every subsequent observation inert.
    pub fn interrupt(&mut self) {
        if self.request() != Request::Done {
            self.stop(End::Interrupted);
        }
    }

    /// Select with adapter metadata (for example, a gold border) intact.
    pub fn sightings(&self) -> Option<&TargetLock> {
        match &self.phase {
            Phase::Reacquire { lock, .. } => Some(lock),
            Phase::Searching | Phase::AfterLanding { .. } => {
                Some(self.stationary.as_ref().unwrap_or(self.patrol.sightings()))
            }
            _ => None,
        }
    }

    /// The capture host can poll for readiness after the landing animation.
    pub fn after_landing(&self) -> bool {
        matches!(self.phase, Phase::AfterLanding { .. })
    }

    /// Only after positive catch evidence. Require two fresh, consecutive
    /// observations of the expected page. Never tap the same page again
    /// or extend the return deadline when a tap fails.
    pub fn confirm_catch_dialogue(&mut self, now: u64, page: Option<CatchPage>) -> bool {
        let Phase::AfterLanding { until, dialogue } = &mut self.phase else {
            return false;
        };
        let Some(pending) = dialogue else {
            return false;
        };
        if now >= *until || page != Some(pending.next) {
            pending.seen = None;
            return false;
        }
        let elapsed = now.saturating_sub(*pending.seen.get_or_insert(now));
        if elapsed > 700 {
            pending.seen = Some(now);
            return false;
        }
        if elapsed < 60 {
            return false;
        }
        match pending.next {
            CatchPage::Name => {
                pending.next = CatchPage::Description;
                pending.seen = None;
            }
            CatchPage::Description => *dialogue = None,
        }
        true
    }

    /// Optional menu visits must also see a ready rod on the current frame.
    /// A request to scan can still be a pending verification or a short
    /// attempt to find the same school after retraction.
    pub fn can_open_menu(&self) -> bool {
        matches!(self.phase, Phase::Searching | Phase::AfterLanding { .. })
            && matches!(self.energy, Energy::Normal | Energy::AwaitBite)
            && !self.confirming_target()
            && !self.patrol.detouring()
    }

    /// Equipment may be checked before a cast, never after pressing the rod.
    pub fn preparing_cast(&self, now: u64) -> bool {
        matches!(self.phase, Phase::Fishing(Cast::Idle))
            && self.deadline.is_none_or(|end| now < end)
    }

    pub fn confirming_target(&self) -> bool {
        self.sightings().is_some_and(TargetLock::pending)
    }

    pub fn select_target(&self, candidates: impl Iterator<Item = [f32; 2]>) -> Option<[f32; 2]> {
        self.sightings()?.select(candidates.map(|p| (p, p)))
    }

    pub fn scan(&mut self, now: u64, scan: Scan) -> Option<Command> {
        self.scan_with_pier(now, scan, None)
    }

    pub fn scan_with_pier(
        &mut self,
        now: u64,
        scan: Scan,
        pier: Option<PierEdge>,
    ) -> Option<Command> {
        let Scan {
            gear,
            shore,
            target,
            stalled,
        } = scan;
        // The rod selector must be visible even for a walk without casting.
        let (gear, target) = match (self.mode, gear) {
            (Mode::Survey, Gear::Exhausted) => (Gear::Ready, None),
            (Mode::Survey, gear) => (gear, None),
            _ => (gear, target),
        };
        let ready = gear == Gear::Ready;
        match self.phase {
            Phase::Searching | Phase::AfterLanding { .. } | Phase::Reacquire { .. } => {}
            _ => return None,
        }
        if self.deadline.is_some_and(|end| now >= end) {
            return Some(self.stop(End::Deadline));
        }
        // The toast can be readable while the landing animation still hides
        // the rod. Wait in place and ignore sightings until the selector returns.
        if let Phase::AfterLanding { until, .. } = self.phase {
            if gear == Gear::Unavailable && now < until {
                return Some(Command::Settle);
            }
            self.phase = Phase::Searching;
        }
        // The shortcut may be hidden during the eating animation. Never
        // spend again if the first tap left an empty meter on screen.
        match self.energy {
            Energy::Recovering(start) if !ready => {
                return Some(if now.saturating_sub(start) < 5500 {
                    Command::Settle
                } else {
                    self.stop(End::Exhausted)
                });
            }
            // A missing zero can just be a missed detection. Do not arm a
            // second meal until a bite proves the rod worked after eating.
            Energy::AwaitBite if gear == Gear::Exhausted => {
                return Some(self.stop(End::Exhausted));
            }
            Energy::Recovering(_) | Energy::AwaitBite => self.energy = Energy::AwaitBite,
            Energy::Normal if gear == Gear::Exhausted => {
                self.energy = Energy::CheckEmpty;
                return Some(Command::Settle);
            }
            Energy::CheckEmpty if gear == Gear::Exhausted => {
                if let Some(left) = &mut self.meals_left {
                    if *left == 0 {
                        return Some(self.stop(End::Exhausted));
                    }
                    *left -= 1;
                }
                self.report.meal_requests += 1;
                self.energy = Energy::Recovering(now);
                return Some(Command::Eat);
            }
            _ => self.energy = Energy::Normal,
        }
        if let Some(lock) = &mut self.stationary {
            if gear == Gear::Obscured {
                lock.miss();
                return Some(Command::Settle);
            }
            if !ready {
                return Some(self.stop(End::Rod(Action::NotReady)));
            }
            if let Some(point) = target {
                if lock.observe(point) {
                    self.target = Target::new(false, Reporting::Summary);
                    self.phase = Phase::Fishing(Cast::Idle);
                    return Some(Command::Face(point));
                }
            } else {
                lock.miss();
            }
            return Some(Command::Settle);
        }
        // After retraction the camera can have rotated. Require two fresh
        // sightings at this spot, never compare with pre-cast coordinates.
        if let Phase::Reacquire { lock, remaining } = &mut self.phase {
            if ready
                && pier.is_none()
                && shore.is_some_and(|s| s.pier_offset.is_none() && s.normal[1] < -0.74)
            {
                if let Some(point) = target {
                    if lock.observe(point) {
                        self.target.found(true).ok()?;
                        self.phase = Phase::Fishing(Cast::Idle);
                        return Some(Command::Face(point));
                    }
                } else {
                    lock.miss();
                }
                *remaining -= 1;
                if *remaining > 0 {
                    return Some(Command::Settle);
                }
            }
            self.target.found(false).ok()?;
            self.phase = Phase::Searching;
        }
        let intent = self
            .patrol
            .skirt_pier(now, pier.filter(|_| ready), stalled)
            .unwrap_or_else(|| self.patrol.next(ready, shore, target, stalled));
        Some(match intent {
            Intent::Observe => Command::Settle,
            Intent::Walk { direction, short } => Command::Walk(direction, short),
            Intent::FaceSea(angle) => Command::Turn(angle),
            Intent::Cast(point) => {
                self.target = Target::new(false, Reporting::Summary);
                self.phase = Phase::Fishing(Cast::Idle);
                Command::Face(point)
            }
            Intent::LostCoast => self.stop(End::LostCoast),
            Intent::Blocked => self.stop(End::Blocked),
            Intent::NotReady if gear == Gear::Obscured => Command::Settle,
            Intent::NotReady => self.stop(End::Rod(Action::NotReady)),
        })
    }

    pub fn frame(
        &mut self,
        now: u64,
        obs: Observation,
        held: bool,
        since_input: u64,
    ) -> Option<Command> {
        // A missed bite can leave the bobber in the water. Never walk until
        // the selector returns. Confirm the rod twice before tapping it once.
        let can_retract = obs.line_out && !obs.bite && !obs.reel && !obs.ready && !held;
        match self.phase {
            Phase::CheckLine { .. } | Phase::Retracting { .. }
                if obs.ready && !held && !obs.reel && !obs.bite =>
            {
                return self.finish_target(now, Outcome::Loss { has_frame: true });
            }
            Phase::CheckLine { start, seen } if now.saturating_sub(start) < 1800 => {
                if seen && can_retract {
                    self.phase = Phase::Retracting { start: now };
                    return Some(Command::Retract);
                }
                self.phase = Phase::CheckLine {
                    start,
                    seen: can_retract,
                };
                return Some(Command::Settle);
            }
            Phase::Retracting { start } if now.saturating_sub(start) < 3000 => {
                return Some(Command::Wait);
            }
            Phase::Retracting { .. } | Phase::CheckLine { .. } => {
                return Some(self.stop(End::Rod(Action::NoBite)));
            }
            _ => {}
        }
        let Phase::Fishing(cast) = &mut self.phase else {
            return None;
        };
        // Finish a cast already in flight, but never start one past the deadline.
        if matches!(cast, Cast::Idle) && self.deadline.is_some_and(|end| now >= end) {
            return Some(self.stop(End::Deadline));
        }
        let waiting = matches!(cast, Cast::Waiting { .. });
        let action = cast.step_with(now, obs, held, since_input, self.timing);
        if let Cast::Waiting { start, wait } = cast
            && wait.retract_stray(now.saturating_sub(*start), can_retract)
        {
            self.phase = Phase::Retracting { start: now };
            return Some(Command::Retract);
        }
        if waiting && action == Action::Hold {
            if let Cast::Reeling { reel, .. } = cast {
                reel.heartbeat = self.heartbeat;
            }
            self.report.bites += 1;
            self.energy = Energy::Normal;
        }
        Some(match action {
            Action::Aim => {
                self.report.attempts += 1;
                Command::Aim
            }
            Action::Adjust => Command::Adjust,
            Action::Release => {
                self.target.observe(Outcome::Released, false).ok()?;
                Command::Release
            }
            Action::Wait => Command::Wait,
            Action::Rest => Command::Rest,
            Action::Hold => Command::Hold,
            Action::Finished | Action::NoReel => {
                self.phase = Phase::Landing;
                Command::Release
            }
            Action::NoFish if self.mode == Mode::Patrol => self.resume(now),
            Action::Cancelled if self.mode == Mode::Patrol && !held => {
                return self.finish_target(now, Outcome::Loss { has_frame: false });
            }
            Action::NoBite if self.mode == Mode::Patrol && !held => {
                self.phase = Phase::CheckLine {
                    start: now,
                    seen: can_retract,
                };
                Command::Settle
            }
            Action::NoFish
            | Action::Cancelled
            | Action::NoBite
            | Action::NotReady
            | Action::Timeout => self.stop(End::Rod(action)),
        })
    }

    pub fn landed(&mut self, now: u64, name: Option<String>) -> Option<Command> {
        if !matches!(self.phase, Phase::Landing) {
            return None;
        }
        let name = name.filter(|s| !s.trim().is_empty());
        let outcome = if name.is_some() {
            Outcome::Caught { stopped: false }
        } else {
            Outcome::Unconfirmed
        };
        let command = self.finish_target(now, outcome)?;
        if matches!(self.phase, Phase::Searching) {
            // A radiant fish can still be in flight 3 s after the toast.
            // Resume immediately on a visible rod, even for normal catches.
            let (grace, dialogue) = if name.is_some() {
                (
                    10000,
                    Some(Dialogue {
                        next: CatchPage::Name,
                        seen: None,
                    }),
                )
            } else {
                (6000, None)
            };
            self.phase = Phase::AfterLanding {
                dialogue,
                until: now.saturating_add(grace),
            };
        }
        if let Some(name) = name {
            self.report.catches.push(name);
        }
        Some(command)
    }

    fn finish_target(&mut self, now: u64, outcome: Outcome) -> Option<Command> {
        let next = self.target.observe(outcome, false).ok()?;
        let command = self.resume(now);
        if next == Next::Search && command != Command::Stop && self.stationary.is_none() {
            self.phase = Phase::Reacquire {
                lock: TargetLock::default(),
                remaining: 3,
            };
        }
        Some(command)
    }

    fn resume(&mut self, now: u64) -> Command {
        if self.mode == Mode::Single
            || self
                .max_casts
                .is_some_and(|max| self.report.attempts >= max)
        {
            return self.stop(End::Complete);
        }
        if self.deadline.is_some_and(|end| now >= end) {
            return self.stop(End::Deadline);
        }
        self.phase = Phase::Searching;
        Command::Settle
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const POINT: [f32; 2] = [0.5, 0.3];
    fn scan(run: &mut Run, t: u64) -> Command {
        run.scan(
            t,
            Scan {
                gear: Gear::Ready,
                shore: Some(Shore {
                    normal: [0., -1.],
                    distance: 0.15,
                    pier_offset: None,
                }),
                target: Some(POINT),
                stalled: false,
            },
        )
        .unwrap()
    }
    #[test]
    fn stationary_requires_two_sightings_and_never_walks_on_a_bridge() {
        let mut run = Run::stationary(CastTiming::default(), false);
        let mut see = |target| {
            run.scan(
                0,
                Scan {
                    gear: Gear::Ready,
                    shore: None,
                    target,
                    stalled: true,
                },
            )
        };
        for _ in 0..20 {
            assert_eq!(see(None), Some(Command::Settle));
        }
        let point = [0.6, 0.45];
        assert_eq!(see(Some(point)), Some(Command::Settle));
        assert_eq!(see(Some(point)), Some(Command::Face(point)));
    }

    #[test]
    fn menus_do_not_interrupt_a_pending_target_or_reel() {
        let mut run = Run::island();
        assert!(run.can_open_menu());
        assert_eq!(scan(&mut run, 0), Command::Settle);
        assert!(!run.can_open_menu());
        assert_eq!(scan(&mut run, 75), Command::Face(POINT));
        assert!(!run.can_open_menu());
        hook(&mut run, 200);
        assert!(!run.can_open_menu());
        run.landed(5100, Some("黄脚立".into())).unwrap();
        assert!(run.can_open_menu());
    }

    #[test]
    fn a_visit_starts_a_fresh_search_without_losing_catches_or_resetting_the_deadline() {
        let mut run = Run::timed_island(0, 60).unwrap();
        assert_eq!(scan(&mut run, 0), Command::Settle);
        assert!(run.relocated());
        face(&mut run, 100);
        assert!(!run.relocated());
        hook(&mut run, 200);
        assert!(!run.relocated());
        assert_eq!(
            run.landed(5100, Some("黄脚立".into())),
            Some(Command::Settle)
        );
        for time in (6000..12000).step_by(200) {
            if run.scan(
                time,
                Scan {
                    gear: Gear::Ready,
                    shore: None,
                    target: None,
                    stalled: false,
                },
            ) == Some(Command::Stop)
            {
                break;
            }
        }
        assert_eq!(run.summary().unwrap().0, End::LostCoast);
        assert!(run.relocated());
        assert_eq!(scan(&mut run, 59900), Command::Settle);
        assert_eq!(scan(&mut run, 60000), Command::Stop);
        assert_eq!(run.summary().unwrap().0, End::Deadline);
        assert_eq!(run.report().catches, ["黄脚立"]);
        assert!(!run.relocated());
    }

    #[test]
    fn island_measurement_keeps_its_heading_and_respects_the_window() {
        assert!(Run::timed_island(500, 0).is_none());
        let mut run = Run::timed_island(500, 3600).unwrap();
        let pier = |run: &mut Run, now| {
            run.scan(
                now,
                Scan {
                    gear: Gear::Ready,
                    shore: Some(Shore {
                        normal: [0., -1.],
                        distance: 0.15,
                        pier_offset: Some(0.2),
                    }),
                    target: None,
                    stalled: false,
                },
            )
            .unwrap()
        };
        for now in [500, 3599500, 3600499] {
            assert!(matches!(pier(&mut run, now), Command::Walk([x,y], _) if x<0. && y>0.));
        }
        assert_eq!(pier(&mut run, 3600500), Command::Stop);
        assert_eq!(run.summary().unwrap().0, End::Deadline);
    }

    #[test]
    fn a_no_cast_survey_takes_the_same_pier_exit_as_island_fishing() {
        let mut survey = Run::survey(0, 30).unwrap();
        let mut island = Run::island();
        for (now, edge) in [
            (0, None),
            (
                300,
                Some(PierEdge {
                    normal: [0., -1.],
                    distance: 0.14,
                }),
            ),
            (2000, None),
        ] {
            let step = |run: &mut Run| {
                run.scan_with_pier(
                    now,
                    Scan {
                        gear: Gear::Ready,
                        target: None,
                        shore: Some(Shore {
                            normal: [0., -1.],
                            distance: 0.15,
                            pier_offset: Some(-0.02),
                        }),
                        stalled: false,
                    },
                    edge,
                )
            };
            assert_eq!(step(&mut survey), step(&mut island));
            assert_eq!(island.can_open_menu(), edge.is_none());
        }
    }

    #[test]
    fn survey_ignores_targets_and_empty_stamina_but_requires_the_rod_and_deadline() {
        let mut run = Run::survey(100, 2).unwrap();
        for t in [100, 200, 300] {
            assert!(matches!(scan(&mut run, t), Command::Walk(..)));
        }
        let observe = |run: &mut Run, t, gear| {
            run.scan(
                t,
                Scan {
                    gear,
                    target: Some(POINT),
                    shore: Some(Shore {
                        normal: [0., -1.],
                        distance: 0.15,
                        pier_offset: None,
                    }),
                    stalled: false,
                },
            )
            .unwrap()
        };
        for t in [400, 500] {
            assert!(matches!(
                observe(&mut run, t, Gear::Exhausted),
                Command::Walk(..)
            ));
        }
        assert_eq!(observe(&mut run, 2100, Gear::Ready), Command::Stop);
        assert_eq!(run.summary(), Some((End::Deadline, &Report::default())));
        let mut run = Run::survey(0, 10).unwrap();
        assert_eq!(observe(&mut run, 100, Gear::Unavailable), Command::Stop);
        assert_eq!(
            run.summary(),
            Some((End::Rod(Action::NotReady), &Report::default()))
        );
    }

    fn face(run: &mut Run, t: u64) {
        assert_eq!(scan(run, t), Command::Settle);
        assert_eq!(scan(run, t + 1), Command::Face(POINT));
    }
    fn begin_reel(run: &mut Run, t: u64) {
        let obs = Observation {
            ready: true,
            fish: true,
            ..Default::default()
        };
        assert_eq!(run.frame(t, obs, false, 0), Some(Command::Aim));
        assert_eq!(
            run.frame(
                t + 1200,
                Observation {
                    hit: true,
                    ..Default::default()
                },
                true,
                1200
            ),
            Some(Command::Release)
        );
        assert_eq!(
            run.frame(
                t + 2500,
                Observation {
                    bite: true,
                    ..Default::default()
                },
                false,
                1300
            ),
            Some(Command::Hold)
        );
    }

    #[test]
    fn heartbeat_rests_only_after_a_visible_wheel_and_counts_no_red_events() {
        let wheel = || Observation {
            reel: true,
            ..Default::default()
        };
        let mut run = Run::island().with_reel_heartbeat(std::time::Duration::from_millis(480));
        face(&mut run, 0);
        begin_reel(&mut run, 1000);
        assert_eq!(
            run.frame(4010, Observation::default(), true, 510),
            Some(Command::Hold)
        );
        assert_eq!(run.frame(4030, wheel(), true, 530), Some(Command::Rest));
        assert_eq!(run.frame(4060, wheel(), false, 30), Some(Command::Rest));
        assert_eq!(run.frame(4090, wheel(), false, 60), Some(Command::Hold));
        assert_eq!(run.red_pauses(), Some(0));
        assert_eq!(
            run.frame(
                4200,
                Observation {
                    red: true,
                    ..wheel()
                },
                true,
                110
            ),
            Some(Command::Rest)
        );
        assert_eq!(run.red_pauses(), Some(1));
        let mut ordinary = Run::island();
        face(&mut ordinary, 0);
        begin_reel(&mut ordinary, 1000);
        assert_eq!(
            ordinary.frame(4030, wheel(), true, 530),
            Some(Command::Hold)
        );
    }

    fn hook(run: &mut Run, t: u64) {
        begin_reel(run, t);
        assert_eq!(
            run.frame(t + 4600, Observation::default(), true, 2100),
            Some(Command::Release)
        );
        assert_eq!(run.request(), Request::Evidence);
    }

    #[test]
    fn after_an_unconfirmed_catch_the_selector_can_return_late() {
        let mut run = Run::island();
        face(&mut run, 0);
        hook(&mut run, 1000);
        assert_eq!(run.landed(7500, None), Some(Command::Settle));
        let hidden = || Scan {
            gear: Gear::Unavailable,
            target: None,
            shore: None,
            stalled: false,
        };
        assert_eq!(run.scan(10554, hidden()), Some(Command::Settle));
        assert_eq!(run.scan(13500, hidden()), Some(Command::Stop));
        assert!(matches!(
            run.summary(),
            Some((End::Rod(Action::NotReady), _))
        ));
    }

    #[test]
    fn a_failed_sweep_can_end_a_held_patrol_aim_but_not_an_active_line() {
        let mut run = Run::island();
        face(&mut run, 0);
        assert!(!run.cancel_aim(2));
        let ready = || Observation {
            fish: true,
            ready: true,
            ..Default::default()
        };
        assert_eq!(run.frame(20, ready(), false, 0), Some(Command::Aim));
        assert!(!run.aim_expired(100));
        assert!(run.cancel_aim(100));
        assert_eq!(run.request(), Request::Scan);
        assert!(!run.cancel_aim(200));
        let mut active = Run::island();
        face(&mut active, 0);
        assert_eq!(active.frame(20, ready(), false, 0), Some(Command::Aim));
        let hit = Observation {
            hit: true,
            ..Default::default()
        };
        assert_eq!(active.frame(100, hit, true, 80), Some(Command::Release));
        assert!(!active.cancel_aim(110));
        assert_eq!(active.request(), Request::Bite);
    }

    #[test]
    fn missed_aim_can_be_withdrawn_without_recording_a_bite_or_a_landing() {
        let mut run = Run::continuous(CastTiming::default(), false);
        face(&mut run, 0);
        assert_eq!(
            run.frame(
                20,
                Observation {
                    fish: true,
                    ready: true,
                    ..Default::default()
                },
                false,
                0
            ),
            Some(Command::Aim)
        );
        for n in 1..=9 {
            assert!(!run.aim_expired(n * 100));
            assert_eq!(
                run.frame(n * 100, Observation::default(), true, n * 100),
                Some(Command::Adjust)
            );
        }
        assert!(run.aim_expired(1000));
        assert!(run.cancel_aim(1000));
        assert_eq!(run.request(), Request::Scan);
        assert_eq!(
            run.scan(
                1300,
                Scan {
                    gear: Gear::Unavailable,
                    target: None,
                    shore: None,
                    stalled: false
                }
            ),
            Some(Command::Settle)
        );
        assert_eq!(run.report().bites, 0);
        assert!(run.report().catches.is_empty());
        assert!(matches!(scan(&mut run, 1800), Command::Walk(..)));
    }

    #[test]
    fn only_a_confirmed_stray_line_retracts_early_and_bites_win() {
        let lost = |reported_at| {
            let mut run = Run::island();
            face(&mut run, 0);
            let ready = Observation {
                ready: true,
                fish: true,
                ..Default::default()
            };
            assert_eq!(run.frame(50, ready, false, 0), Some(Command::Aim));
            for i in 1..10 {
                assert_eq!(
                    run.frame(100 * i, Observation::default(), true, 50),
                    Some(Command::Adjust)
                );
            }
            assert_eq!(
                run.frame(1000, Observation::default(), true, 50),
                Some(Command::Release)
            );
            run.missed_release(reported_at);
            run
        };
        let line = || Observation {
            line_out: true,
            ..Default::default()
        };
        let mut run = lost(1000);
        for t in [4900, 4999, 5000, 5199] {
            assert_eq!(run.frame(t, line(), false, t - 1000), Some(Command::Wait));
        }
        assert_eq!(
            run.frame(5200, Observation::default(), false, 4200),
            Some(Command::Wait)
        );
        for t in [5310, 6000, 6185] {
            assert_eq!(run.frame(t, line(), false, t - 1000), Some(Command::Wait));
        }
        assert_eq!(run.frame(6200, line(), false, 5200), Some(Command::Retract));
        assert_eq!(run.frame(6980, line(), false, 780), Some(Command::Wait));
        let ready = Observation {
            ready: true,
            ..Default::default()
        };
        assert_eq!(run.frame(7460, ready, false, 1260), Some(Command::Settle));
        assert_eq!(run.request(), Request::Scan);
        assert_eq!(run.report().bites, 0);

        for reported_at in [999, 1000] {
            let mut run = lost(reported_at);
            assert_eq!(run.frame(5100, line(), false, 4100), Some(Command::Wait));
            if reported_at == 999 {
                assert_eq!(run.frame(5350, line(), false, 4350), Some(Command::Wait));
            }
            let bite = Observation {
                bite: true,
                ..line()
            };
            assert_eq!(run.frame(5450, bite, false, 4450), Some(Command::Hold));
            assert_eq!(run.report().bites, 1);
        }
    }

    #[test]
    fn continuous_cast_respects_host_timeouts_and_retracts_once() {
        use std::time::Duration;
        let mut run = Run::continuous(
            CastTiming {
                bite: Duration::from_secs(3),
                reel: Duration::from_secs(2),
            },
            false,
        );
        face(&mut run, 0);
        let ready = Observation {
            ready: true,
            fish: true,
            ..Default::default()
        };
        assert_eq!(run.frame(50, ready, false, 0), Some(Command::Aim));
        assert_eq!(
            run.frame(
                800,
                Observation {
                    hit: true,
                    ..Default::default()
                },
                true,
                750
            ),
            Some(Command::Release)
        );
        let line = || Observation {
            line_out: true,
            ..Default::default()
        };
        assert_eq!(run.frame(3799, line(), false, 2999), Some(Command::Wait));
        assert_eq!(run.frame(3800, line(), false, 3000), Some(Command::Settle));
        assert_eq!(run.frame(4100, line(), false, 3300), Some(Command::Retract));
        assert_eq!(run.frame(4400, line(), false, 300), Some(Command::Wait));
        assert_eq!(run.report().attempts, 1);
        assert!(run.report().catches.is_empty());
    }

    #[test]
    fn landing_toast_can_precede_the_return_of_the_rod() {
        let hidden = |run: &mut Run, t| {
            run.scan(
                t,
                Scan {
                    gear: Gear::Unavailable,
                    shore: None,
                    target: Some(POINT),
                    stalled: false,
                },
            )
        };
        for name in [None, Some("黄脚立".to_owned())] {
            let mut run = Run::island();
            face(&mut run, 0);
            hook(&mut run, 1000);
            let caught = name.is_some();
            assert_eq!(run.landed(8000, name), Some(Command::Settle));
            let story = Some(CatchPage::Description);
            assert!(!run.confirm_catch_dialogue(8010, story));
            assert!(!run.confirm_catch_dialogue(8080, story));
            assert!(!run.confirm_catch_dialogue(8100, Some(CatchPage::Name)));
            assert_eq!(
                run.confirm_catch_dialogue(8400, Some(CatchPage::Name)),
                caught
            );
            assert_eq!(hidden(&mut run, 8412), Some(Command::Settle));
            assert_eq!(hidden(&mut run, 9100), Some(Command::Settle));
            assert!(matches!(scan(&mut run, 9500), Command::Walk(..)));
            face(&mut run, 9501);
        }

        let mut run = Run::island();
        face(&mut run, 0);
        hook(&mut run, 1000);
        assert_eq!(
            run.landed(8000, Some("黄脚立".into())),
            Some(Command::Settle)
        );
        assert_eq!(hidden(&mut run, 11000), Some(Command::Settle));
        assert!(!run.confirm_catch_dialogue(11100, Some(CatchPage::Name)));
        assert!(!run.confirm_catch_dialogue(11120, Some(CatchPage::Name)));
        assert!(!run.confirm_catch_dialogue(11200, None));
        assert!(!run.confirm_catch_dialogue(11300, Some(CatchPage::Name)));
        assert!(!run.confirm_catch_dialogue(12110, Some(CatchPage::Name)));
        assert!(run.confirm_catch_dialogue(12250, Some(CatchPage::Name)));
        assert!(!run.confirm_catch_dialogue(12500, Some(CatchPage::Name)));
        assert!(!run.confirm_catch_dialogue(12800, Some(CatchPage::Name)));
        let story = Some(CatchPage::Description);
        assert!(!run.confirm_catch_dialogue(13400, story));
        assert!(run.confirm_catch_dialogue(13600, story));
        assert!(!run.confirm_catch_dialogue(13800, story));
        assert!(!run.confirm_catch_dialogue(14000, story));
        assert_eq!(hidden(&mut run, 17999), Some(Command::Settle));
        assert_eq!(hidden(&mut run, 18000), Some(Command::Stop));
        let (end, report) = run.summary().unwrap();
        assert_eq!(end, End::Rod(Action::NotReady));
        assert_eq!(report.catches, ["黄脚立"]);
        assert_eq!(report.meal_requests, 0);
    }

    #[test]
    fn missed_bite_requires_two_line_observations_and_idle_confirmation() {
        let line = || Observation {
            line_out: true,
            ..Default::default()
        };
        for recovered in [false, true] {
            let mut run = Run::new(Mode::Patrol, 0);
            face(&mut run, 0);
            let idle = || Observation {
                ready: true,
                fish: true,
                ..Default::default()
            };
            assert_eq!(run.frame(2, idle(), false, 0), Some(Command::Aim));
            assert_eq!(
                run.frame(
                    1200,
                    Observation {
                        hit: true,
                        ..Default::default()
                    },
                    true,
                    1198
                ),
                Some(Command::Release)
            );
            assert_eq!(
                run.frame(25200, line(), false, 24000),
                Some(Command::Settle)
            );
            assert_eq!(
                run.frame(25600, line(), false, 24400),
                Some(Command::Retract)
            );
            assert_eq!(run.frame(26200, line(), false, 25000), Some(Command::Wait));
            if recovered {
                assert_eq!(run.frame(27000, idle(), false, 0), Some(Command::Settle));
                assert_eq!(run.request(), Request::Scan);
                assert_eq!(scan(&mut run, 27500), Command::Settle);
                assert_eq!(scan(&mut run, 27900), Command::Face(POINT));
                hook(&mut run, 28000);
                assert_eq!(run.landed(33000, None), Some(Command::Settle));
                assert!(matches!(scan(&mut run, 33500), Command::Walk(..)));
            } else {
                assert_eq!(run.frame(28600, line(), false, 0), Some(Command::Stop));
                assert_eq!(
                    run.summary(),
                    Some((
                        End::Rod(Action::NoBite),
                        &Report {
                            attempts: 1,
                            ..Report::default()
                        }
                    ))
                );
            }
        }
    }

    #[test]
    fn unknown_hud_breaks_the_pair_and_recovery_has_a_deadline() {
        let mut run = Run::new(Mode::Patrol, 0);
        run.phase = Phase::CheckLine {
            start: 0,
            seen: true,
        };
        let line = || Observation {
            line_out: true,
            ..Default::default()
        };
        assert_eq!(
            run.frame(360, Observation::default(), false, 0),
            Some(Command::Settle)
        );
        assert_eq!(run.frame(720, line(), false, 0), Some(Command::Settle));
        assert_eq!(run.frame(1800, line(), false, 0), Some(Command::Stop));
        assert_eq!(
            run.summary(),
            Some((
                End::Rod(Action::NoBite),
                &Report {
                    attempts: 0,
                    ..Report::default()
                }
            ))
        );
    }

    #[test]
    fn food_is_opt_in_bounded_and_not_repeated_after_a_failed_tap() {
        let empty = |run: &mut Run, now| {
            run.scan(
                now,
                Scan {
                    gear: Gear::Exhausted,
                    shore: None,
                    target: None,
                    stalled: false,
                },
            )
        };
        let mut run = Run::new(Mode::Patrol, 0);
        assert_eq!(empty(&mut run, 0), Some(Command::Settle));
        assert_eq!(empty(&mut run, 400), Some(Command::Stop));
        assert_eq!(run.report.meal_requests, 0);
        assert!(PatrolLimits::default().with_meals(9).is_none());
        let mut run = Run::patrol(0, PatrolLimits::default().with_meals(2).unwrap());
        assert_eq!(empty(&mut run, 0), Some(Command::Settle));
        assert_eq!(empty(&mut run, 400), Some(Command::Eat));
        assert_eq!(empty(&mut run, 3000), Some(Command::Settle));
        assert_eq!(empty(&mut run, 6000), Some(Command::Stop));
        assert_eq!(run.report.meal_requests, 1);
        assert_eq!(run.summary().unwrap().0, End::Exhausted);

        let mut run = Run::island();
        for i in 0..10 {
            let t = i * 20000;
            assert_eq!(empty(&mut run, t), Some(Command::Settle));
            assert_eq!(empty(&mut run, t + 400), Some(Command::Eat));
            if i > 0 {
                assert!(matches!(scan(&mut run, t + 3500), Command::Walk(..)));
            }
            face(&mut run, t + 4000);
            hook(&mut run, t + 4100);
            run.landed(t + 9000, None).unwrap();
        }
        assert_eq!(run.report.meal_requests, 10);
    }

    #[test]
    fn a_missing_zero_cannot_authorize_more_food_without_a_bite() {
        let mut run = Run::patrol(0, PatrolLimits::default().with_meals(2).unwrap());
        let empty = |run: &mut Run, now| {
            run.scan(
                now,
                Scan {
                    gear: Gear::Exhausted,
                    shore: None,
                    target: None,
                    stalled: false,
                },
            )
        };
        assert_eq!(empty(&mut run, 0), Some(Command::Settle));
        assert_eq!(empty(&mut run, 400), Some(Command::Eat));
        assert_eq!(scan(&mut run, 3500), Command::Settle);
        assert_eq!(empty(&mut run, 3900), Some(Command::Stop));
        assert_eq!(run.report.meal_requests, 1);

        let mut run = Run::patrol(0, PatrolLimits::default().with_meals(2).unwrap());
        empty(&mut run, 0);
        empty(&mut run, 400);
        face(&mut run, 3500);
        hook(&mut run, 4000);
        run.landed(9000, None);
        assert_eq!(empty(&mut run, 10000), Some(Command::Settle));
        assert_eq!(empty(&mut run, 10400), Some(Command::Eat));
        assert_eq!(run.report.meal_requests, 2);
    }

    #[test]
    fn interruption_keeps_confirmed_catches_and_rejects_late_frames() {
        let mut run = Run::new(Mode::Patrol, 0);
        face(&mut run, 0);
        hook(&mut run, 3);
        run.landed(5000, Some("红衫鱼".into()));
        run.interrupt();
        run.interrupt();
        assert_eq!(run.request(), Request::Done);
        assert!(run.landed(6000, Some("银鲳".into())).is_none());
        let (reason, report) = run.summary().unwrap();
        assert_eq!(reason, End::Interrupted);
        assert_eq!((report.attempts, report.bites), (1, 1));
        assert_eq!(report.catches, ["红衫鱼"]);
    }

    #[test]
    fn island_keeps_scanning_across_long_sessions() {
        let mut run = Run::island();
        for i in 0..300 {
            let t = i * 60000;
            if i > 0 {
                assert!(matches!(scan(&mut run, t), Command::Walk(..)));
            }
            face(&mut run, t + 1);
            hook(&mut run, t + 3);
            run.landed(t + 5000, Some("银鲳".into())).unwrap();
        }
        assert_eq!(run.request(), Request::Scan);
        run.interrupt();
        let (_, report) = run.summary().unwrap();
        assert_eq!(
            (report.attempts, report.bites, report.catches.len()),
            (300, 300, 300)
        );
    }

    #[test]
    fn patrol_limits() {
        for (casts, seconds) in [(0, 1), (1, 0), (13, 720), (12, 721), (257, 65537)] {
            assert!(PatrolLimits::new(Some(casts), Some(seconds)).is_none());
        }
        let mut run = Run::patrol(100, PatrolLimits::new(None, Some(1)).unwrap());
        assert_eq!(scan(&mut run, 1099), Command::Settle);
        assert_eq!(scan(&mut run, 1100), Command::Stop);
        assert_eq!(run.summary().unwrap().0, End::Deadline);

        let mut run = Run::patrol(0, PatrolLimits::new(Some(12), Some(720)).unwrap());
        for i in 0..12 {
            let t = 60000 * i;
            if i > 0 {
                assert!(matches!(scan(&mut run, t), Command::Walk(..)));
            }
            face(&mut run, t + 1);
            hook(&mut run, t + 3);
            run.landed(t + 5000, None).unwrap();
        }
        assert_eq!(
            run.summary(),
            Some((
                End::Complete,
                &Report {
                    attempts: 12,
                    bites: 12,
                    ..Report::default()
                }
            ))
        );
    }

    #[test]
    fn three_casts_require_fresh_evidence_and_movement() {
        let mut run = Run::new(Mode::Patrol, 0);
        for (i, name) in [Some("鲑鱼"), None, Some("银鲳")].into_iter().enumerate() {
            let t = i as u64 * 10000;
            if i > 0 {
                assert!(matches!(scan(&mut run, t), Command::Walk(..)));
            }
            face(&mut run, t + 1);
            hook(&mut run, t + 3);
            run.landed(t + 5000, name.map(String::from)).unwrap();
            assert_eq!(run.landed(t + 5100, Some("duplicate".into())), None);
        }
        let (end, report) = run.summary().unwrap();
        assert_eq!((end, report.attempts, report.bites), (End::Complete, 3, 3));
        assert_eq!(report.catches, ["鲑鱼", "银鲳"]);
        assert_eq!(run.request(), Request::Done);
    }

    #[test]
    fn deadline_between_verification_and_press_and_during_landing() {
        let mut run = Run::new(Mode::Patrol, 0);
        face(&mut run, 179998);
        assert_eq!(
            run.frame(180000, Observation::default(), false, 0),
            Some(Command::Stop)
        );
        assert_eq!(run.summary().unwrap().1.attempts, 0);
        let mut run = Run::new(Mode::Patrol, 0);
        face(&mut run, 179500);
        hook(&mut run, 179600);
        assert_eq!(run.landed(185000, Some("鲑鱼".into())), Some(Command::Stop));
        assert_eq!(run.summary().unwrap().0, End::Deadline);
    }
}

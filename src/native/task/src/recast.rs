//! Screen-space matching while patrol steering continues after a cancelled cast.
pub struct Nearest<T> {
    origin: (f64, f64),
    gold: Option<bool>,
    radius: f64,
    best: Option<T>,
}

impl<T> Nearest<T> {
    pub fn new(origin: (f64, f64), radius: f64, gold: Option<bool>) -> Self {
        Self {
            origin,
            gold,
            radius,
            best: None,
        }
    }

    pub fn accepts<E>(&self, gold: impl FnOnce() -> Result<bool, E>) -> Result<bool, E> {
        match self.gold {
            Some(required) => Ok(gold()? == required),
            None => Ok(true),
        }
    }

    pub fn consider(&mut self, point: (f64, f64), candidate: T) {
        let distance = (point.0 - self.origin.0).hypot(point.1 - self.origin.1);
        // Include the boundary, but keep the first candidate on ties.
        if distance < self.radius || (self.best.is_none() && distance == self.radius) {
            self.radius = distance;
            self.best = Some(candidate);
        }
    }

    pub fn finish(self) -> Option<T> {
        self.best
    }
}

pub struct RouteRecast<T> {
    pub target: T,
    pub start_walk: f64,
    pub started_at: f64,
    pub start_distance: f64,
    pub ready: bool,
}

impl<T> RouteRecast<T> {
    pub fn expired(&self, walk: f64, now: f64) -> bool {
        // Pivots and blocked patrols may never advance the walk clock.
        walk - self.start_walk >= 1.6 || now - self.started_at >= 4.0
    }

    pub fn search<C>(&self, center: (f64, f64), gold: bool) -> Nearest<C> {
        Nearest::new(center, 145.0, Some(gold))
    }

    pub fn observe(&mut self, target: T, walk: f64, distance: f64) -> bool {
        self.target = target;
        self.ready = walk - self.start_walk >= 0.10 && self.start_distance - distance >= 15.0;
        self.ready
    }
}

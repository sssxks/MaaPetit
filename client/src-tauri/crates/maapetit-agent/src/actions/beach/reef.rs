use super::{
    super::cv::NEAREST,
    desktop::{Host, Result},
    guard::BLOCKED,
    horizon, lane,
    motion::Walk,
    runtime::Run,
    shore::{count, ratio},
    survey::Sighting,
    tracking::dist,
};

pub(super) enum Leg<H: Host> {
    Target(Sighting<H>),
    Clear,
    Blocked,
    Sand,
}
impl<H: Host> Run<H> {
    pub fn guarded(&mut self, keys: Walk, duration: f64, detour: bool) -> Result<bool> {
        let end = self.now() + duration.max(0.05);
        let mut next = 0.;
        let result = (|| {
            while self.now() < end {
                self.io.check()?;
                if detour && self.now() >= next {
                    let f = self.frame(false)?;
                    if self.blocked(&f)? {
                        return Err(BLOCKED.into());
                    }
                    self.segment(&f)?;
                    if !lane::clear(
                        self.terrain.ground.as_deref().unwrap(),
                        &[0; 320 * 192],
                        keys,
                    ) {
                        self.trace("脱困方向已离开沙滩，停止绕行。");
                        return Ok(false);
                    }
                    self.sprint(&f, "detour")?;
                    next = self.now() + 0.12;
                }
                self.walk(keys)?;
                self.io.wait((end - self.now()).clamp(0.01, 0.08))?;
            }
            Ok(true)
        })();
        self.stop()?;
        result
    }
    pub fn flank(&mut self, side: i8) -> Result<Option<Sighting<H>>> {
        let keys = Walk {
            side: -side,
            forward: 0,
        };
        let (a, b) = if side == 1 { (330, 590) } else { (690, 950) };
        for _ in 0..4 {
            let f = self.route_frame()?;
            let pier = self.route_masks(&f)?;
            let watch = self.watch(&f, &pier, false, true)?;
            if watch.sight.is_some() {
                return Ok(watch.sight);
            }
            if !watch.blocked || self.snow(&f, 420.) || count(&pier, [a, 300, b, 540]) > 0 {
                break;
            }
            if watch.boxes.iter().any(|d| {
                let [x, y, r, bottom] = d.rect;
                d.id == 14
                    && d.score >= 0.45
                    && x < b as f64
                    && r > a as f64
                    && y < 515.
                    && (bottom > 475.
                        || ((a as f64..=b as f64).contains(&d.center().0) && bottom > 405.))
            }) {
                break;
            }
            self.segment(&f)?;
            let m = self.terrain.ground.as_deref().unwrap();
            let mut grid = self.cv.resize(&pier, 1280, 1, (320, 192), NEAREST);
            for (v, &label) in grid.iter_mut().zip(m) {
                *v = if *v == 0 { label } else { 0 }
            }
            let strip = [a, 395, b, 515];
            if !lane::clear(&grid, &[], keys) || ratio(self.deep_sea(), strip) > 0.02 {
                break;
            }
            let full = self.cv.resize(m, 320, 1, (1280, 720), NEAREST);
            if super::terrain::coverage(&full, 1280, strip, |v| v == 1) > 0.
                || super::terrain::coverage(&full, 1280, strip, |v| v >= 2) < 0.75
            {
                break;
            }
            self.guarded(keys, 0.32, false)?;
        }
        Ok(None)
    }
    pub fn leave_reef(&mut self) -> Result<Leg<H>> {
        let step = if self.sea() < 0 { -600 } else { 600 };
        'heading: for i in 0..9 {
            if i != 0 {
                self.orient(step)?;
                self.io.wait(0.11)?
            }
            for sample in 0..2 {
                if sample == 1 {
                    self.io.wait(0.06)?
                }
                let f = self.route_frame()?;
                let pier = self.route_masks(&f)?;
                let watch = self.watch(&f, &pier, false, true)?;
                if let Some(t) = watch.sight {
                    return Ok(Leg::Target(t));
                }
                let rocks = watch.boxes.iter().filter(|d| d.id == 14 && d.score >= 0.45);
                let mut near = rocks
                    .clone()
                    .filter(|d| dist(d.center(), (640., 420.)) <= 240.);
                if i == 0 && near.clone().next().is_none() {
                    return Ok(Leg::Blocked);
                }
                if !near.any(|d| d.center().1 >= 470.)
                    || rocks.into_iter().any(|d| {
                        let [l, t, r, b] = d.rect;
                        l < 785. && r > 495. && b > 100. && (t < 330. || d.center().1 < 470.)
                    })
                    || count(&pier, [450, 90, 830, 480]) > 0
                    || self.snow(&f, 420.)
                    || ratio(&self.water(&f, &pier)?, [430, 100, 835, 440]) >= 0.02
                {
                    continue 'heading;
                }
                self.segment(&f)?;
                if !horizon::safe(self.terrain.ground.as_deref().unwrap(), true) {
                    continue 'heading;
                }
            }
            self.trace("贴近礁石，已确认身前通道，短步离开后重新寻岸。");
            return Ok(if self.guarded(Walk::FORWARD, 0.42, false)? {
                Leg::Clear
            } else {
                Leg::Blocked
            });
        }
        Ok(Leg::Blocked)
    }
}

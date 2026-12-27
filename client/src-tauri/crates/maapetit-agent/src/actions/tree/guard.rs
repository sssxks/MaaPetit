//! Only route loops can resume after reconnect. A swing, blind timing
//! sequence or orchard reservation must never be replayed by this guard.
use super::{
    super::{
        key,
        start_game::{classify, Step},
        vision::Frame,
    },
    desktop::Desktop,
    view::View,
    Host, Result, Stop,
};
use serde::Deserialize;
use std::cell::RefCell;

#[derive(Deserialize, Default)]
pub(super) struct Network {
    enabled: Option<bool>,
    max_retries: Option<usize>,
    max_wait_seconds: Option<f64>,
    window_seconds: Option<f64>,
    #[serde(skip)]
    times: RefCell<Vec<f64>>,
}
impl Network {
    pub fn load(session: &super::super::input::Session<'_>) -> Self {
        key::settings(session.context, "MaaPetit_NetworkReconnect").unwrap_or_default()
    }
    fn retry(&self, now: f64) -> bool {
        let mut times = self.times.borrow_mut();
        times.retain(|&t| now - t < self.window_seconds.unwrap_or(600.).clamp(10., 3600.));
        if self.enabled == Some(false) || times.len() >= self.max_retries.unwrap_or(3).clamp(1, 20)
        {
            return false;
        }
        times.push(now);
        true
    }
}

// A blurred tool icon can survive under a disconnect prompt. Sample both
// cream bands, the header flanks and button before accepting a network hit.
pub(in crate::actions) fn network_modal(pixels: &[[u8; 3]]) -> bool {
    modal(pixels, View::STANDARD)
}

fn modal(p: &[[u8; 3]], view: View) -> bool {
    let patch = |x, y, r, b, step| {
        let (x, y) = view.map((x, y));
        let (r, b) = view.map((r, b));
        (y as usize..b as usize).step_by(step).flat_map(move |j| {
            p[j * 1280 + x as usize..j * 1280 + r as usize]
                .iter()
                .step_by(step)
                .map(|pixel| {
                    let [b, g, r] = pixel.map(i32::from);
                    let hi = b.max(g).max(r);
                    let lo = b.min(g).min(r);
                    ((b + 2 * g + r) / 4, hi, 255 * (hi - lo), r - b)
                })
        })
    };
    let band =
        |samples: &mut dyn Iterator<Item = (i32, i32, i32, i32)>, body: bool| -> Option<f64> {
            let mut histogram = [0usize; 256];
            let (mut sum, mut sq, mut n, mut hits) = (0., 0., 0usize, 0usize);
            for (gray, hi, saturation, d) in samples {
                let good = if body {
                    hi >= 145 && saturation <= 60 * hi && (-4..=55).contains(&d)
                } else {
                    (25..=135).contains(&gray) && saturation <= 55 * hi
                };
                hits += usize::from(good);
                histogram[gray as usize] += 1;
                sum += gray as f64;
                sq += (gray * gray) as f64;
                n += 1;
            }
            if n == 0
                || hits * 100 < n * if body { 88 } else { 82 }
                || sq / n as f64 - (sum / n as f64).powi(2) > if body { 196. } else { 400. }
            {
                return None;
            }
            let median = |i| {
                let mut count = 0;
                histogram
                    .iter()
                    .position(|&v| {
                        count += v;
                        count > i
                    })
                    .unwrap()
            };
            Some((median((n - 1) / 2) + median(n / 2)) as f64 / 2.)
        };
    let Some(body) = band(
        &mut patch(415, 232, 865, 292, 3).chain(patch(415, 376, 865, 412, 3)),
        true,
    ) else {
        return false;
    };
    let Some(header) = band(
        &mut patch(420, 178, 565, 208, 2).chain(patch(715, 178, 860, 208, 2)),
        false,
    ) else {
        return false;
    };
    if body - header < 75. {
        return false;
    }
    let (mut dark, mut total) = (0, 0);
    for (v, ..) in patch(435, 434, 845, 474, 2) {
        total += 1;
        dark += i32::from(v as f64 <= (body - 70.).min(125.));
    }
    dark * 10 >= total * 3
}

impl<'s> Desktop<'s> {
    pub(super) fn guarded(&self, low: bool) -> Result<Option<Frame<'s>>> {
        let mut f = self.capture().ok_or(Stop::MissingFrame)?;
        let mut reconnect = false;
        let mut passes = 0;
        let mut dismissals = 0;
        let mut deadline = 0.;
        loop {
            self.check()?;
            let hint = modal(f.bgr().as_chunks::<3>().0, self.view.get());
            if !reconnect && !hint && (self.axe(&f) || self.idle(&f)) {
                return Ok(Some(f));
            }
            if reconnect && self.now() >= deadline {
                self.log("网络重连超时，未回到游戏主界面。");
                return Err(Stop::Blocked);
            }
            let step = classify(&f, true, passes).unwrap_or(Step::Wait);
            self.check()?;
            let (point, delay) = match step {
                Step::Reconnect(at) if hint => {
                    if !self.network.retry(self.now()) {
                        self.log("已禁用自动重连或短时间内重连次数达到上限。");
                        return Err(Stop::Blocked);
                    }
                    if !reconnect {
                        deadline = self.now()
                            + self
                                .network
                                .max_wait_seconds
                                .unwrap_or(90.)
                                .clamp(10., 600.);
                    }
                    reconnect = true;
                    self.log("检测到断线提示，尝试重新连接。");
                    (Some(at), 3.)
                }
                Step::Enter(at) | Step::Start(at) if reconnect => (Some(at), 2.),
                Step::Dismiss(at) | Step::Pass(at) if !hint && dismissals < 6 => {
                    if matches!(step, Step::Pass(_)) {
                        passes += 1;
                    }
                    dismissals += 1;
                    (Some(at), 0.8)
                }
                Step::Ready if reconnect && !hint && self.idle(&f) => {
                    self.log("已回到游戏主界面，重新校准砍树路线。");
                    return Ok(None);
                }
                Step::Wait | Step::Ready if reconnect => (None, 0.75),
                Step::Wait | Step::Ready if !hint => return Ok(Some(f)),
                _ => {
                    self.log("检测到无法安全处理的弹窗，停止砍树。");
                    return Err(Stop::Blocked);
                }
            };
            if let Some(pt) = point {
                let (x, y) = self.view.get().raw(pt);
                if !self.session.click(x, y) {
                    return Err(Stop::Stopped);
                }
            }
            self.wait(delay)?;
            if low && !reconnect {
                self.wait(0.20)?;
            }
            f = self.capture().ok_or(Stop::MissingFrame)?;
        }
    }
}
#[test]
fn modal_requires_header_body_and_pill() {
    let mut p = vec![[48; 3]; 1280 * 720];
    for y in 215..500 {
        p[y * 1280 + 400..y * 1280 + 880].fill([188, 210, 220]);
    }
    assert!(!modal(&p, View::STANDARD));
    for y in 430..476 {
        p[y * 1280 + 610..y * 1280 + 820].fill([60; 3]);
    }
    assert!(modal(&p, View::STANDARD));
    p.fill([208; 3]);
    assert!(!modal(&p, View::STANDARD));
}
#[test]
fn retries_expire_without_resetting_on_success() {
    let n = Network::default();
    assert!(n.retry(1.) && n.retry(2.) && n.retry(3.));
    assert!(!n.retry(600.));
    assert!(n.retry(602.));
    assert!(!Network {
        enabled: Some(false),
        ..Default::default()
    }
    .retry(0.));
}

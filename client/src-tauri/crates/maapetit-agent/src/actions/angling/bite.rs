//! Track one cast only. Always check the hook before testing for an escape.
//! Formatting and logging must not delay the first press after a positive hit.
use super::BiteDetector;
use petit_hud::{BiteProbe, BITE_SEARCH_ROI};
use std::time::Instant;

#[derive(Default)]
pub(super) struct Bite {
    center: Option<[i32; 2]>,
    schedule: BiteProbe,
    timings: Option<Timings>,
}

#[derive(Default)]
struct Timings {
    previous: Option<f64>,
    local: usize,
    full: usize,
    source: Option<&'static str>,
    hit: Option<Instant>,
    hold: Option<Instant>,
    intervals: Vec<f64>,
    costs: Vec<f64>,
}

impl Bite {
    pub(super) fn pond(center: Option<[i32; 2]>) -> Self {
        Self {
            center,
            timings: Some(Timings::default()),
            ..Self::default()
        }
    }

    pub(super) fn observe(&mut self, sampled: f64, pixels: &[u8], detector: &BiteDetector) -> bool {
        self.check(sampled, |region| detector.detect(pixels, region).is_some())
    }

    fn check(&mut self, sampled: f64, mut detect: impl FnMut([usize; 4]) -> bool) -> bool {
        let start = Instant::now();
        let local = self.center.and_then(BiteProbe::local);
        let nearby = local.is_some_and(&mut detect);
        let full = !nearby && self.schedule.check_full(sampled, local.is_some());
        let hit = nearby || (full && detect(BITE_SEARCH_ROI));
        if let Some(t) = &mut self.timings {
            let end = Instant::now();
            if let Some(prev) = t.previous.replace(sampled) {
                t.intervals.push((sampled - prev) * 1000.);
            }
            t.local += usize::from(local.is_some());
            t.full += usize::from(full);
            t.costs
                .push(end.duration_since(start).as_secs_f64() * 1000.);
            if hit {
                t.source = Some(if nearby { "局部" } else { "原范围" });
                t.hit = Some(end);
            }
        }
        hit
    }

    pub(super) fn held(&mut self, now: Instant) {
        if let Some(t) = &mut self.timings {
            t.hold = Some(now);
        }
    }

    pub(super) fn finish(&mut self, index: u32) {
        let Some(mut t) = self.timings.take() else {
            return;
        };
        let hold = t
            .hit
            .zip(t.hold)
            .map(|(hit, hold)| {
                format!(
                    " 命中至首次按下={:.1}ms 按下至收线结束={:.2}s",
                    hold.duration_since(hit).as_secs_f64() * 1000.,
                    hold.elapsed().as_secs_f64()
                )
            })
            .unwrap_or_default();
        eprintln!("[咬钩性能] 第 {index} 竿 帧数={} 局部={} 原范围={} 命中={} 采样间隔P50/P95={} 识别耗时P50/P95={}{}",
            t.costs.len(),t.local,t.full,t.source.unwrap_or("无"), percentiles(&mut t.intervals), percentiles(&mut t.costs),hold);
    }
}

fn percentiles(values: &mut [f64]) -> String {
    if values.is_empty() {
        return "-".to_owned();
    }
    values.sort_unstable_by(f64::total_cmp);
    let n = values.len();
    format!(
        "{:.1}/{:.1}ms",
        values[(n - 1) / 2],
        values[(95 * n - 1) / 100]
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_reticle_does_not_hide_a_hook_elsewhere() {
        let mut watch = Bite::pond(Some([320, 330]));
        let mut calls = Vec::new();
        for (t, visible) in [(1., false), (1.08, true), (1.21, true)] {
            let found = watch.check(t, |region| {
                calls.push(region);
                visible && region == BITE_SEARCH_ROI
            });
            assert_eq!(found, t > 1.2);
        }
        let small = [200, 170, 240, 240];
        assert_eq!(
            calls,
            [small, BITE_SEARCH_ROI, small, small, BITE_SEARCH_ROI]
        );
        let stats = watch.timings.as_ref().unwrap();
        assert_eq!(
            (stats.local, stats.full, stats.source),
            (3, 2, Some("原范围"))
        );
    }

    #[test]
    fn a_local_hit_avoids_the_full_scan_while_invalid_centers_use_only_the_full_scan() {
        let mut watch = Bite::pond(Some([82, 43]));
        assert!(watch.check(0., |region| {
            assert_eq!(region, [80, 40, 122, 83]);
            true
        }));
        for center in [None, Some([-1, 200])] {
            let mut watch = Bite::pond(center);
            assert!(!watch.check(1., |_| false));
            assert!(watch.check(1.01, |region| region == BITE_SEARCH_ROI));
        }
    }
}

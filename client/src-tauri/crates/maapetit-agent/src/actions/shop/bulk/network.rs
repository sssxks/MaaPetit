//! Network checks are gated by the centered prompt on the normal path.
//! During recovery every frame is checked and every reconnect consumes budget.
use super::viewport::Anchor::{Hud, Panel};
use super::{
    pixels::Pixels,
    policy::{contains, Hit},
    runtime::{Host, Result, Screen, Stop},
    Point,
};
use serde_json::Value;
use std::time::Duration;

const BODY: &[&str] = &[
    "网络异常",
    "网络波动",
    "网络连接异常",
    "网络连接失败",
    "网络连接中断",
    "网络连接已断开",
    "网络断开",
    "网络中断",
    "网络错误",
    "连接异常",
    "连接已断开",
    "连接断开",
    "连接中断",
    "连接超时",
    "连接失败",
    "与服务器断开",
    "服务器连接失败",
    "服务器断开",
    "请重新登录",
    "重新登录(",
    "请检查网络",
];
const MANUAL: &[&str] = &["验证码", "密码登录", "扫码登录"];
const POPUP: &[&str] = &[
    "点击任意处领取奖励",
    "点击任意位置领取奖励",
    "点击任意区域领取奖励",
    "点击空白处领取奖励",
    "点击屏幕领取奖励",
    "点击任意处领取",
    "点击空白处领取",
    "点击屏幕领取",
    "点击屏幕继续",
    "点击空白处继续",
    "点击任意位置继续",
    "点击任意处继续",
    "点击继续",
    "跳过",
];
const NETWORK: [i32; 4] = [340, 160, 600, 360];

fn gray([b, g, r]: [i32; 3]) -> i32 {
    (b + 2 * g + r) / 4
}
fn band(data: impl Iterator<Item = [i32; 3]>, body: bool) -> Option<f64> {
    let (mut n, mut accepted, mut sum, mut squares) = (0, 0, 0, 0);
    let mut histogram = [0; 256];
    for p in data {
        let [b, g, r] = p;
        let hi = b.max(g).max(r);
        let lo = b.min(g).min(r);
        // Python computes saturation in signed int16 before division.
        let sat = ((hi - lo) * 255) as i16 as f64 / hi.max(1) as f64;
        let v = gray(p);
        if if body {
            hi >= 145 && sat <= 60. && (-4..=55).contains(&(r - b))
        } else {
            (25..=135).contains(&v) && sat <= 55.
        } {
            accepted += 1
        }
        histogram[v as usize] += 1;
        n += 1;
        sum += v;
        squares += v * v;
    }
    let (ratio, sd) = if body { (0.88, 14.) } else { (0.82, 20.) };
    if (accepted as f64) / (n as f64) < ratio
        || squares as f64 / n as f64 - (sum as f64 / n as f64).powi(2) > sd * sd
    {
        return None;
    }
    let median = |index| {
        let mut count = 0;
        histogram
            .iter()
            .position(|v| {
                count += v;
                count > index
            })
            .unwrap() as f64
    };
    Some((median((n - 1) / 2) + median(n / 2)) / 2.)
}
fn dark(f: &Pixels, roi: [i32; 4], limit: f64) -> f64 {
    let mut n = 0;
    let count = f
        .sample(roi, 2)
        .inspect(|_| n += 1)
        .filter(|&p| gray(p) as f64 <= limit)
        .count();
    count as f64 / n as f64
}
pub(super) fn prompt(f: &Pixels) -> bool {
    let Some(body) = band(
        f.sample(f.view.band([415, 232, 450, 60]), 3)
            .chain(f.sample(f.view.band([415, 376, 450, 36]), 3)),
        true,
    ) else {
        return false;
    };
    let Some(header) = band(
        f.sample(f.view.band([420, 178, 145, 30]), 2)
            .chain(f.sample(f.view.band([715, 178, 145, 30]), 2)),
        false,
    ) else {
        return false;
    };
    body - header >= 75.
        && dark(f, f.view.band([435, 434, 410, 40]), 125f64.min(body - 70.)) >= 0.30
}
fn classify(hits: &[Hit], f: &Pixels) -> Option<Point> {
    let text = hits.iter().map(|h| h.text.as_str()).collect::<String>();
    if contains(&text, MANUAL)
        || contains(
            &text,
            &[
                "购买",
                "充值",
                "支付",
                "续费",
                "付款",
                "确定退出游戏",
                "确认退出游戏",
                "是否退出游戏",
                "是否确认退出",
            ],
        )
    {
        return None;
    }
    let view = f.view;
    let split = view.panel_x(620);
    let separation = super::round(100. * view.horizontal());
    let buttons = hits
        .iter()
        .filter(|h| h.rect[2] > 0 && h.rect[3] > 0 && h.center().1 >= view.panel_y(390));
    let forbidden: Vec<_> = buttons
        .clone()
        .filter(|h| contains(&h.text, &["退出", "离开", "关闭游戏", "取消"]))
        .collect();
    let exit = forbidden
        .iter()
        .any(|h| h.center().0 < split && contains(&h.text, &["退出", "离开"]));
    let mut generic = None;
    let mut confirm = None;
    for hit in buttons {
        let p = hit.center();
        if (exit && p.0 < view.panel_x(635))
            || forbidden
                .iter()
                .any(|h| (h.center().0 - p.0).abs() < separation)
        {
            continue;
        }
        if contains(&hit.text, &["重新连接", "重连"]) {
            return Some(p);
        }
        if contains(&hit.text, &["重新登录", "重试"]) {
            generic.get_or_insert(p);
        }
        let label: String = hit
            .text
            .chars()
            .filter(|c| ('一'..='鿿').contains(c))
            .collect();
        if matches!(label.as_str(), "确定" | "确认") {
            confirm.get_or_insert(p);
        }
    }
    if !contains(&text, BODY) {
        return None;
    }
    generic.or(confirm).or_else(|| {
        (exit
            && forbidden.iter().all(|h| h.center().0 < split)
            && dark(f, f.view.band([655, 434, 195, 40]), 125.) >= 0.40)
            .then_some((view.panel_x(752), view.panel_y(454)))
    })
}

pub(super) struct Guard {
    enabled: bool,
    max: usize,
    wait: Duration,
    window: Duration,
    attempts: Vec<Duration>,
}
impl Guard {
    pub fn new(global: &Value, params: &Value) -> Self {
        let value = |name: &str| {
            params
                .get(format!("network_reconnect_{name}"))
                .unwrap_or(&global[name])
        };
        let enabled = match value("enabled") {
            Value::Bool(b) => *b,
            Value::Number(v) => v.as_f64() != Some(0.),
            Value::String(s) => !matches!(
                s.trim().to_ascii_lowercase().as_str(),
                "0" | "false" | "no" | "n" | "off"
            ),
            _ => true,
        };
        let retries = value("max_retries");
        let max = retries
            .as_f64()
            .map(|n| n as i64)
            .or_else(|| retries.as_str()?.trim().parse().ok())
            .filter(|n| *n > 0)
            .unwrap_or(3)
            .min(20) as usize;
        let duration = |key, default, lo, hi| {
            let v = value(key);
            Duration::from_secs_f64(
                v.as_f64()
                    .or_else(|| v.as_str()?.trim().parse().ok())
                    .filter(|n| n.is_finite() && *n > 0.)
                    .unwrap_or(default)
                    .clamp(lo, hi),
            )
        };
        Self {
            enabled,
            max,
            wait: duration("max_wait_seconds", 90., 10., 600.),
            window: duration("window_seconds", 600., 30., 3600.),
            attempts: Vec::new(),
        }
    }
    fn retry(&mut self, host: &impl Host, p: Point, now: Duration, delay: u64) -> Result {
        self.attempts
            .retain(|t| now.saturating_sub(*t) <= self.window);
        if !self.enabled || self.attempts.len() >= self.max {
            host.log(if self.enabled {
                "短时间内断线次数达到上限，停止重连。"
            } else {
                "检测到网络波动/断线弹窗，但当前已关闭断线自动重连。"
            });
            return Err(Stop::Disconnect);
        }
        self.attempts.push(now);
        host.log(&format!("检测到网络波动/断线弹窗，正在尝试点击「重新连接」返回世界（短时间第 {}/{} 次，最长等待 {} 秒）……",self.attempts.len(),self.max,self.wait.as_secs()));
        host.press(p, delay, true)
    }
    pub fn recover(&mut self, host: &impl Host, frame: &impl Screen) -> Result<bool> {
        let pixels = frame.pixels();
        if !prompt(&pixels) {
            return Ok(false);
        }
        let Some(point) = classify(&frame.read_at(Panel, NETWORK)?, &pixels) else {
            return Ok(false);
        };
        let mut last = host.now();
        let deadline = last + self.wait;
        self.retry(host, point, last, 650)?;
        let remaining = || {
            let now = host.now();
            if now >= deadline {
                host.log("网络断线重连超时，未回到游戏主界面。");
                return Err(Stop::Disconnect);
            }
            Ok((now, (deadline - now).as_millis() as u64))
        };
        let mut ready = None;
        let mut title = None;
        let mut popup = None;
        let mut repeated = false;
        loop {
            host.check()?;
            remaining()?;
            let f = host.capture()?;
            remaining()?;
            let modal = classify(&f.read_at(Panel, NETWORK)?, &f.pixels());
            let (now, left) = remaining()?;
            if let Some(p) = modal {
                ready = None;
                if now - last >= Duration::from_millis(2200) {
                    self.retry(host, p, now, left.min(650))?;
                    last = now;
                } else {
                    host.sleep(left.clamp(50, 400))?
                }
                continue;
            }
            if f.find_at(Panel, [320, 180, 640, 380], MANUAL)?.is_some()
                && f.find_at(Panel, [380, 70, 520, 140], &["欢迎进入游戏"])?
                    .is_none()
            {
                host.log("断线重连时出现账号登录或验证弹窗，无法自动重连。");
                return Err(Stop::Disconnect);
            }
            let roi = [480, 545, 320, 95];
            let enter = match f.find_at(Panel, roi, &["开始游戏"])? {
                Some(h) => Some(h),
                None => f.find_at(Panel, roi, &["进入游戏", "点击进入"])?,
            };
            let (now, left) = remaining()?;
            if let Some(h) = enter {
                ready = None;
                if title.is_none_or(|t| now - t >= Duration::from_secs(2)) {
                    title = Some(now);
                    host.log("断线重连已回到标题界面，正在返回世界……");
                    host.press(h.center(), left.min(1200), repeated)?;
                    repeated = true;
                } else {
                    host.sleep(left.clamp(50, 500))?
                }
                continue;
            }
            repeated = false;
            if now - last >= Duration::from_millis(1200)
                && !prompt(&f.pixels())
                && (f
                    .find_at(
                        Hud,
                        [860, 0, 420, 120],
                        &[
                            "活动中心",
                            "星海唤舟",
                            "星湾",
                            "络米足迹",
                            "背包",
                            "街市导览",
                        ],
                    )?
                    .is_some()
                    || f.find_at(Hud, [0, 610, 220, 110], &["显示鼠标"])?.is_some())
            {
                let (now, left) = remaining()?;
                if ready.is_some_and(|t| now - t >= Duration::from_millis(500)) {
                    host.log("网络重连成功，已回到游戏主界面。");
                    return Ok(true);
                }
                ready.get_or_insert(now);
                host.sleep(left.clamp(50, 450))?;
                continue;
            }
            ready = None;
            let (now, _) = remaining()?;
            if popup.is_none_or(|t| now - t >= Duration::from_secs(1)) {
                let cont = f.find_at(Panel, [300, 520, 680, 200], POPUP)?;
                let (now, left) = remaining()?;
                if let Some(h) = cont {
                    popup = Some(now);
                    host.click(h.center(), left.min(750))?;
                    continue;
                }
            }
            host.sleep(remaining()?.1.clamp(50, 500))?;
        }
    }
}

#[cfg(test)]
#[test]
fn reconnect_never_targets_exit_or_payment() {
    let data = vec![30; 1280 * 720 * 3];
    let f = Pixels::new(&data);
    let make = |s: &str, x| Hit::new(s, [x - 10, 440, 20, 28], 1.);
    let mut hits = vec![make("退出游戏", 520), make("重试", 752)];
    assert_eq!(classify(&hits, &f), None);
    hits.push(Hit::new("網絡異常", [520, 320, 200, 30], 1.));
    assert_eq!(classify(&hits, &f), Some((752, 454)));
    hits.push(make("取消", 830));
    assert_eq!(classify(&hits, &f), None);
    hits.push(make("重新连接", 650));
    hits.push(make("购买", 380));
    assert_eq!(classify(&hits, &f), None);
}

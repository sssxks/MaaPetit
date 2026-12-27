use super::super::{vision::TextHit, zh};

pub(super) type Point = (i32, i32);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::actions) enum Step {
    Wait,
    Login,
    Ready,
    Start(Point),
    Enter(Point),
    Update(Point),
    Restart(Point),
    Reconnect(Point),
    BlockedNetwork,
    Dismiss(Point),
    Pass(Point),
}

pub(super) struct Line {
    text: String,
    at: Point,
}

impl Line {
    pub(super) fn read(hit: TextHit) -> Self {
        let r = hit.rect;
        Self {
            text: zh::normalize(&hit.text)
                .split_whitespace()
                .collect::<String>()
                .to_lowercase(),
            at: (r.x + r.width / 2, r.y + r.height / 2),
        }
    }
}

struct Region<'a> {
    lines: &'a [Line],
    bounds: [i32; 4],
}

impl Region<'_> {
    fn find(&self, accept: impl Fn(&str) -> bool) -> Option<Point> {
        let [x, y, w, h] = self.bounds;
        self.lines
            .iter()
            .find(|line| {
                (x..x + w).contains(&line.at.0)
                    && (y..y + h).contains(&line.at.1)
                    && accept(&line.text)
            })
            .map(|line| line.at)
    }

    fn contains(&self, names: &[&str]) -> bool {
        self.find(|s| names.iter().any(|n| s.contains(n))).is_some()
    }
}

pub(super) fn decide(lines: &[Line], size: Point, entered: bool, pass_clicks: u8) -> Step {
    let (w, h) = size;
    let scale = (w as f64 / 1280.).min(h as f64 / 720.);
    let px = |n: i32| (n as f64 * scale).round() as i32;
    let center_x = (w - px(1280)) / 2;
    let bottom = h - px(720);
    let region = |x, y, width, height| Region {
        lines,
        bounds: [x, y, px(width), px(height)],
    };
    let center = region(center_x + px(320), bottom / 2 + px(180), 640, 380);
    let full = Region {
        lines,
        bounds: [0, 0, w, h],
    };
    let title = region(center_x + px(480), bottom + px(545), 320, 95);
    let prompt = region(center_x + px(300), bottom + px(520), 680, 200);
    let safe_blank = (center_x + px(160), bottom + px(540));

    // Do not acknowledge credentials, policy prompts or paid actions, even when
    // title-screen controls remain readable behind the dialog.
    if center.contains(&[
        "验证码",
        "扫码登录",
        "密码登录",
        "账号登录",
        "手机登录",
        "找回密码",
        "忘记密码",
        "password",
        "verificationcode",
        "qrcodelogin",
    ]) {
        return Step::Login;
    }
    if full.contains(&[
        "用户协议",
        "服务协议",
        "隐私政策",
        "隐私保护",
        "privacypolicy",
        "termsofservice",
        "useragreement",
        "购买",
        "支付",
        "付款",
        "充值",
        "立即续费",
        "确认续费",
        "确定退出",
        "确认退出",
        "是否退出游戏",
        "purchase",
        "payment",
        "renewnow",
    ]) {
        return Step::Wait;
    }
    if center.contains(&[
        "网络异常",
        "网络波动",
        "网络连接异常",
        "网络连接失败",
        "连接中断",
        "网络断开",
        "网络中断",
        "网络错误",
        "连接异常",
        "连接已断开",
        "连接断开",
        "连接超时",
        "连接失败",
        "服务器断开",
        "请检查网络",
        "请重新登录",
        "重新登录(",
    ]) {
        let button = center
            .find(|s| matches!(s, "重新连接" | "重连" | "重新登录" | "重试"))
            .or_else(|| center.find(|s| matches!(s, "确定" | "确认")));
        return button.map_or(Step::BlockedNetwork, Step::Reconnect);
    }
    let confirm =
        || center.find(|s| matches!(s, "确认" | "确定" | "立即更新" | "开始下载" | "重启"));
    if center.contains(&["重新启动", "重启游戏", "需要重启", "请重启"]) {
        return confirm().map_or(Step::Wait, Step::Restart);
    }
    if center.contains(&[
        "发现新版本",
        "资源更新",
        "需要更新",
        "下载更新",
        "更新资源",
        "是否更新资源",
    ]) {
        return confirm().map_or(Step::Wait, Step::Update);
    }
    if let Some(point) = title.find(|s| s.contains("开始游戏")) {
        return Step::Start(point);
    }
    if let Some(point) = title.find(|s| s.contains("进入游戏") || s.contains("点击进入")) {
        return Step::Enter(point);
    }

    let modal = region(center_x + px(120), bottom / 2 + px(90), 1040, 480);
    let named_pass = modal.contains(&[
        "月卡每日福利",
        "每日月卡福利",
        "季卡每日赠礼",
        "季卡每日福利",
        "每日季卡赠礼",
        "每日季卡福利",
        "seasonpassdailygift",
        "seasonpassdailyrewards",
        "planetnurturingpassdailyreward",
        "thánguomsao",
    ]) || (modal.contains(&["月卡", "季卡"])
        && modal.contains(&["每日福利", "每日赠礼"]));
    if entered || named_pass {
        if let Some(at) = region(w - px(280), h - px(160), 270, 140).find(|s| s == "跳过") {
            return Step::Dismiss(at);
        }
    }
    if named_pass {
        let claim = prompt.find(|s| {
            s.starts_with("点击") && s.contains("领取")
                || s.starts_with("tapanywheretocollect")
                || s.starts_with("clickanywheretoclaim")
                || s.starts_with("nh") && s.contains("vào") && s.ends_with("thưng")
        });
        return if claim.is_some() && pass_clicks < 2 {
            Step::Pass(safe_blank)
        } else {
            Step::Wait
        };
    }
    if pass_clicks > 0
        && region(center_x + px(740), bottom / 2 + px(210), 220, 150).contains(&["持有"])
    {
        return Step::Pass(safe_blank);
    }
    if entered || pass_clicks > 0 {
        if prompt.contains(&[
            "点击屏幕继续",
            "点击空白处继续",
            "点击任意位置继续",
            "点击任意处继续",
            "点击任意区域继续",
            "点击继续",
            "点击任意处领取奖励",
            "点击领取奖励",
        ]) {
            return Step::Dismiss(safe_blank);
        }
        if let Some(point) = prompt.find(|s| {
            matches!(
                s,
                "点击空白处关闭" | "点击任意处关闭" | "点击任意位置关闭" | "点击屏幕关闭" | "跳过"
            )
        }) {
            return Step::Dismiss(point);
        }
    }
    if region(w - px(420), 0, 420, 120).contains(&[
        "活动中心",
        "星海唤舟",
        "星湾",
        "络米足迹",
        "背包",
        "街市导览",
    ]) || region(0, h - px(110), 220, 110).contains(&["显示鼠标"])
        || region(px(90), bottom / 2 + px(140), 410, 440).contains(&[
            "奇物商城",
            "星海唤舟",
            "络米足迹",
            "万象收藏",
            "星订单",
            "小栖地",
        ])
    {
        return Step::Ready;
    }
    Step::Wait
}

#[cfg(test)]
mod tests {
    use super::*;
    fn line(text: &str, x: i32, y: i32) -> Line {
        Line {
            text: text.to_owned(),
            at: (x, y),
        }
    }
    #[test]
    fn refuses_sensitive_overlays_even_with_enter_visible() {
        for dialog in [
            "用户协议与隐私政策",
            "立即购买",
            "立即续费",
            "验证码",
            "扫码登录",
        ] {
            let frame = [
                line(dialog, 620, 300),
                line("进入游戏", 640, 590),
                line("点击屏幕继续", 640, 680),
            ];
            assert!(matches!(
                decide(&frame, (1280, 720), true, 0),
                Step::Wait | Step::Login
            ));
        }
        assert_eq!(
            decide(
                &[line("点击任意处领取奖励", 620, 680)],
                (1280, 720),
                false,
                0
            ),
            Step::Wait
        );
    }
    #[test]
    fn title_and_reward_sequence_uses_observed_button_centers() {
        for (text, x, y, expected) in [
            ("开始游戏", 630, 595, Step::Start((630, 595))),
            ("进入游戏", 660, 593, Step::Enter((660, 593))),
            ("点击屏幕继续", 610, 690, Step::Dismiss((160, 540))),
            ("活动中心", 930, 50, Step::Ready),
        ] {
            assert_eq!(decide(&[line(text, x, y)], (1280, 720), true, 0), expected);
        }
        let pass = [
            line("月卡每日福利", 420, 250),
            line("季卡每日赠礼", 910, 268),
            line("点击任意处领取奖励", 632, 690),
        ];
        assert_eq!(decide(&pass, (1280, 720), false, 0), Step::Pass((160, 540)));
        assert_eq!(decide(&pass, (1280, 720), true, 2), Step::Wait);
    }
    #[test]
    fn requires_both_dialog_body_and_safe_button() {
        let confirm = line("确认", 709, 410);
        assert_eq!(
            decide(std::slice::from_ref(&confirm), (1280, 720), false, 0),
            Step::Wait
        );
        assert_eq!(
            decide(
                &[
                    line("网络异常", 610, 290),
                    line("退出游戏", 514, 428),
                    line("重新连接", 743, 428)
                ],
                (1280, 720),
                false,
                0
            ),
            Step::Reconnect((743, 428))
        );
        assert_eq!(
            decide(
                &[line("资源更新完成请重启", 610, 290), confirm],
                (1280, 720),
                false,
                0
            ),
            Step::Restart((709, 410))
        );
    }
}

mod fishing;
mod jump;

use maa_framework::{context::Context, custom::ActionArgs};
use serde::Deserialize;
use std::time::Duration;

use super::{input, message};

#[derive(Deserialize)]
struct Switch {
    value: bool,
}

fn enabled(context: &Context, name: &str) -> bool {
    super::key::settings::<Switch>(context, name).is_some_and(|s| s.value)
}

pub(super) fn run(context: &Context, args: &ActionArgs<'_>) -> bool {
    if !enabled(context, "MaaPetit_Assist_Fishing") {
        message::write(args.node_name, "未开启提竿辅助。");
        return false;
    }
    let Some(rod) = fishing::Rod::load() else {
        message::write(args.node_name, "无法读取鱼竿模板。");
        return false;
    };
    input::run(context, |session| {
        while !session.stopping() {
            let Some((_, window)) = session.foreground() else {
                if !session.wait(Duration::from_millis(300)) {
                    break;
                }
                continue;
            };
            let Some(frame) = session.capture() else {
                return false;
            };
            if (frame.width(), frame.height()) != (1280, 720) {
                message::notify(
                    context,
                    args.node_name,
                    "提竿辅助需要 1280×720 的识别画面。",
                );
                return false;
            }
            if rod.hooked(&frame) {
                if let Err(e) = fishing::reel(session, &window, &rod) {
                    message::notify(context, args.node_name, e);
                    return false;
                }
                if !session.wait(Duration::from_millis(700)) {
                    break;
                }
            }
            if !session.wait(Duration::from_millis(80)) {
                break;
            }
        }
        true
    })
}

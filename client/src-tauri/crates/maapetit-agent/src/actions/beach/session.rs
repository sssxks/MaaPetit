use super::super::{input, key, message};
use super::{
    desktop::{Desktop, Host, Network, Result, Stop},
    options::Options,
    runtime::Run,
};
use maa_framework::{context::Context, custom::ActionArgs};
use maapetit_account::SessionEnd;
use serde_json::Value;
use std::{
    env,
    path::{Path, PathBuf},
};

fn network(context: &Context, params: &Value) -> Network {
    let global = key::settings::<Value>(context, "MaaPetit_NetworkReconnect").unwrap_or_default();
    let get = |k: &str| {
        params
            .get(format!("network_reconnect_{k}"))
            .unwrap_or(&global[k])
    };
    let number = |k: &str| {
        get(k)
            .as_f64()
            .or_else(|| get(k).as_str()?.parse().ok())
            .filter(|v| v.is_finite())
    };
    Network {
        enabled: get("enabled").as_bool().or_else(|| {
            match get("enabled")
                .as_str()?
                .trim()
                .to_ascii_lowercase()
                .as_str()
            {
                "false" | "0" | "no" | "off" => Some(false),
                "true" | "1" | "yes" | "on" => Some(true),
                _ => None,
            }
        }),
        max_retries: number("max_retries").map(|n| n as usize),
        max_wait_seconds: number("max_wait_seconds"),
        window_seconds: number("window_seconds"),
    }
}
impl<H: Host> Run<H> {
    pub fn execute(&mut self) -> Result {
        self.io.log(&format!(
            "赶海开始，新目标 {:.0}%，跟踪 {:.2}%，出钳后复追 {:.0}%，收获上限 {} 只。",
            100. * self.opts.confidence,
            100. * self.opts.tracking(),
            100. * self.opts.rechase,
            self.opts.limit
        ));
        while !self.done() {
            let result = self.equip().and_then(|_| {
                if self.opts.contour {
                    self.contour()
                } else {
                    self.oblique()
                }
            });
            if result == Err(Stop::Rescan) {
                self.release();
                self.detail("赶海重新识别当前场景，保留已记录的出钳和收获。");
                self.cooldown = 0.;
                self.io.resume()?;
            } else {
                result?
            }
        }
        Ok(())
    }
    fn summary(&self, label: &str, reason: &str) -> String {
        let r = &self.results;
        let pending = r.attempts.saturating_sub(r.catches + r.unconfirmed);
        let suffix = if pending > 0 {
            format!("，结果待确认 {pending} 次")
        } else {
            String::new()
        };
        format!("赶海{label}，出钳 {} 次，确认收获 {} 只，未确认收获 {} 次{suffix}。{reason} 用时 {:.1} 秒，追捕 {} 次（含复追 {} 次）。",r.attempts,r.catches,r.unconfirmed,self.now(),self.count.acquired,self.count.rechases)
    }
}
fn execute(session: &input::Session<'_>, params: &Value) -> Result<bool> {
    let opts = Options::parse(params).ok_or("赶海参数无效。")?;
    let sdk = env::var_os("MAAFW_BINARY_PATH")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(env::current_exe().ok()?.with_file_name("maafw")))
        .ok_or("未找到 MaaFramework 目录。")?;
    ort::init_from(sdk.join("onnxruntime_maa.dll"))
        .map_err(|_| "无法加载赶海推理库。")?
        .commit();
    let io = Desktop::new(session, opts.record)?;
    let mut r = Run::load(
        io,
        opts,
        network(session.context, params),
        Path::new("resource"),
    )?;
    r.begin_recording(&crate::data_dir());
    let outcome = r.execute();
    r.release();
    let (status, end, label, reason) = match outcome {
        Ok(()) => (
            "completed",
            SessionEnd::Completed,
            "完成",
            "已达到捕获上限。",
        ),
        Err(Stop::Stopped) => ("stopped", SessionEnd::Stopped, "停止", "手动停止"),
        Err(Stop::RouteLost(reason) | Stop::Abort(reason)) => {
            ("interrupted", SessionEnd::Interrupted, "中断", reason)
        }
        Err(_) => (
            "interrupted",
            SessionEnd::Interrupted,
            "中断",
            "赶海流程意外中断。",
        ),
    };
    let meta = if r.opts.record {
        r.io.journal(None, Some(&r.metadata()), None)
    } else {
        Ok(())
    };
    r.checkpoint(status, reason);
    if r.count.suppressed > 0 {
        r.io.log(&format!(
            "赶海已省略 {} 条重复或高频观察日志。",
            r.count.suppressed
        ))
    }
    let mut summary = r.summary(label, reason);
    if let Some(e) = &r.evidence {
        summary.push_str(&e.note());
    }
    r.io.log(&summary);
    r.io.finish(end, reason)?;
    meta?;
    Ok(outcome.is_ok())
}
pub(in crate::actions) fn run(context: &Context, args: &ActionArgs<'_>) -> bool {
    input::run(context, |session| {
        let params = if args.param.trim().is_empty() {
            Value::Null
        } else if let Ok(p) = serde_json::from_str(args.param) {
            p
        } else {
            message::write(args.node_name, "赶海参数无效。");
            return false;
        };
        match execute(session, &params) {
            Ok(ok) => ok,
            Err(Stop::Abort(reason)) => {
                message::write(args.node_name, reason);
                false
            }
            Err(_) => false,
        }
    })
}

use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    process,
    sync::Mutex,
};

use chrono::{Local, SecondsFormat};
use maa_framework::custom::ActionArgs;
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
struct Params {
    message: Option<String>,
}

pub(super) fn log(args: &ActionArgs<'_>) -> bool {
    let message = serde_json::from_str::<Params>(args.param)
        .ok()
        .and_then(|p| p.message)
        .filter(|msg| !msg.is_empty());
    write(
        args.node_name,
        message.as_deref().unwrap_or("MaaPetit ready"),
    );
    true
}

#[derive(Serialize)]
struct Record<'a> {
    timestamp: String,
    pid: u32,
    action: &'a str,
    message: &'a str,
    display: &'a str,
}

pub(super) fn write(node: &str, text: &str) {
    if let Err(error) = append(node, text) {
        eprintln!("无法记录任务消息 ({error}) {text}");
    }
}

fn append(node: &str, text: &str) -> io::Result<()> {
    static WRITE: Mutex<()> = Mutex::new(());
    let now = Local::now();
    let pid = process::id();
    let mut line = serde_json::to_vec(&Record {
        timestamp: now.to_rfc3339_opts(SecondsFormat::Millis, false),
        pid,
        action: node,
        message: text,
        display: text,
    })?;
    line.push(b'\n');
    let dir = crate::data_dir().join("debug/messages");
    let _guard = WRITE.lock().unwrap_or_else(|e| e.into_inner());
    fs::create_dir_all(&dir)?;
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(format!("{}-{pid}.log", now.format("%Y%m%d"))))?
        .write_all(&line)
}

pub(super) fn notify(context: &maa_framework::context::Context, node: &str, text: &str) {
    write(node, text);
    let focus = serde_json::json!({
        "MaaPetit_Daily_Message": {"focus": {"Node.Action.Starting": text}}
    });
    if context
        .run_task("MaaPetit_Daily_Message", &focus.to_string())
        .is_err()
    {
        eprintln!("{text}");
    }
}

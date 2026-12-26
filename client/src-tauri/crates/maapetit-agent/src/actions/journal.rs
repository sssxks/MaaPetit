//! Turn confirmed observations into durable sessions before notifying the host.
#[cfg(test)]
mod tests;
use super::{
    claim::local_ocr::Reader,
    harvest::{Event, Watcher},
    vision::Frame,
};
use hmac::{Hmac, Mac};
use maapetit_account::{
    read_multi_account_stats, CatchKind, CatchSession, FishingEvent, SessionEnd,
};
use serde::Deserialize;
use sha2::Sha256;
use std::{
    collections::HashMap,
    env,
    io::{self, Write},
    path::PathBuf,
};

type Result<T = ()> = std::result::Result<T, &'static str>;
const WRITE_FAILED: &str = "收获记录写入失败，请检查配置目录。";
const PREFIX: &str = "__MAAPETIT_HARVEST_SESSION_V1__";

#[derive(Deserialize)]
struct Plan {
    schema_version: u32,
    id: String,
}

fn run_id() -> String {
    env::var("PI_MAAPETIT_RUN_PLAN")
        .ok()
        .and_then(|json| serde_json::from_str::<Plan>(&json).ok())
        .filter(|plan| plan.schema_version == 1)
        .map(|plan| plan.id)
        .unwrap_or_default()
}

fn reference(secret: &[u8], account: &str) -> Option<String> {
    if secret.is_empty() {
        return None;
    }
    let mut mac = Hmac::<Sha256>::new_from_slice(secret).ok()?;
    mac.update(account.as_bytes());
    let digest = mac.finalize().into_bytes();
    Some(format!(
        "acct-{:016x}",
        u64::from_be_bytes(digest[..8].try_into().ok()?)
    ))
}

fn publish(session: &mut CatchSession) {
    let commits = session.take_commits();
    if commits.is_empty() {
        return;
    }
    let secret = env::var("PI_MAAPETIT_ACCOUNT_REF_KEY").unwrap_or_default();
    write_commits(
        io::stdout().lock(),
        commits,
        secret.as_bytes(),
        session.account_key(),
    );
}

fn write_commits(mut out: impl Write, commits: Vec<serde_json::Value>, secret: &[u8], key: &str) {
    let Some(account) = reference(secret, key) else {
        return;
    };
    for mut event in commits {
        event["data"]["account_ref"] = serde_json::Value::String(account.clone());
        let line = event.to_string();
        if line.len() <= 2048 {
            let _ = writeln!(out, "{PREFIX}{line}");
        }
    }
    let _ = out.flush();
}

struct Ledger {
    root: PathBuf,
    account: Option<String>,
    mode: &'static str,
    run: String,
    task: i64,
    sessions: HashMap<CatchKind, CatchSession>,
}

impl Ledger {
    fn open(mode: &'static str, task: i64) -> Result<Self> {
        let root = crate::data_dir();
        let multi = read_multi_account_stats(&root).map_err(|_| "无法读取多账号设置。")?;
        Ok(Self {
            root,
            account: (!multi).then(|| "default".into()),
            mode,
            run: run_id(),
            task,
            sessions: HashMap::new(),
        })
    }

    fn session(&mut self, kind: CatchKind, frame: &Frame<'_>) -> Result<&mut CatchSession> {
        use std::collections::hash_map::Entry;
        Ok(match self.sessions.entry(kind) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let account = self.account.get_or_insert_with(|| {
                    Reader::load()
                        .and_then(|mut reader| reader.account(frame.bgr()))
                        .unwrap_or_else(|| "default".into())
                });
                let session =
                    CatchSession::start(&self.root, account, kind, self.mode, &self.run, self.task)
                        .map_err(|_| "无法创建收获记录。")?;
                entry.insert(session)
            }
        })
    }

    fn save(
        session: &mut CatchSession,
        write: impl FnOnce(&mut CatchSession) -> std::result::Result<(), String>,
    ) -> Result {
        write(session).map_err(|_| WRITE_FAILED)?;
        publish(session);
        Ok(())
    }
}

pub(super) struct Journal {
    watcher: Watcher,
    ledger: Option<Ledger>,
    latest: HashMap<CatchKind, String>,
    pub(super) fish: u32,
}

impl Journal {
    pub(super) fn scope<T: AsRef<str>>(
        session: &super::input::Session<'_>,
        mode: &'static str,
        record: bool,
        work: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        let mut journal = Self::new(mode, session.context.task_id(), record)?;
        let result = work(&mut journal);
        let (status, reason) = match &result {
            _ if session.stopping() => (SessionEnd::Stopped, "用户停止"),
            Ok(reason) => (SessionEnd::Completed, reason.as_ref()),
            Err(reason) => (SessionEnd::Failed, *reason),
        };
        journal.finish(status, reason)?;
        result
    }

    pub(super) fn new(mode: &'static str, task: i64, record: bool) -> Result<Self> {
        Ok(Self {
            watcher: Watcher::default(),
            ledger: record.then(|| Ledger::open(mode, task)).transpose()?,
            latest: HashMap::new(),
            fish: 0,
        })
    }

    pub(super) fn fishing(&mut self, frame: &Frame<'_>, event: FishingEvent) -> Result {
        if let Some(ledger) = &mut self.ledger {
            let session = ledger.session(CatchKind::Fishing, frame)?;
            Ledger::save(session, |s| s.fishing_event(event))?;
        }
        Ok(())
    }

    /// Return a fish name only for a new landing. A later radiant dialogue
    /// may upgrade the same fish without advancing the task's catch limit.
    pub(super) fn observe(&mut self, frame: &Frame<'_>) -> Result<Option<String>> {
        let mut landed = None;
        for Event {
            kind,
            catch,
            upgrade,
        } in self.watcher.observe(frame, true)
        {
            let Some(name) = catch.name.as_deref() else {
                continue;
            };
            if upgrade {
                if self.latest.get(&kind).is_some_and(|last| last == name) {
                    if let Some(ledger) = &mut self.ledger {
                        let session = ledger.session(kind, frame)?;
                        Ledger::save(session, |s| s.upgrade(name, catch.radiant, catch.is_new))?;
                    }
                }
                continue;
            }
            if kind == CatchKind::Fishing {
                self.fish += 1;
                landed = Some(name.to_owned());
            }
            self.latest.insert(kind, name.to_owned());
            if let Some(ledger) = &mut self.ledger {
                let session = ledger.session(kind, frame)?;
                Ledger::save(session, |s| s.record(catch))?;
            }
        }
        Ok(landed)
    }

    pub(super) fn finish(self, status: SessionEnd, reason: &str) -> Result {
        let Some(ledger) = self.ledger else {
            return Ok(());
        };
        let mut result = Ok(());
        for mut session in ledger.sessions.into_values() {
            if Ledger::save(&mut session, |s| s.finish(status, reason)).is_err() {
                result = Err(WRITE_FAILED);
            }
        }
        result
    }
}

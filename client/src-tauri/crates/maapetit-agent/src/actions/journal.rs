//! Turn confirmed observations into durable sessions before notifying the host.
mod account;
#[cfg(test)]
mod tests;
use super::{
    claim::local_ocr::Reader,
    harvest::{Event, Watcher},
    vision::Frame,
};
use hmac::{Hmac, Mac};
use maapetit_account::{CatchKind, CatchSession, FishingEvent, SessionEnd};
use serde::Deserialize;
use sha2::Sha256;
use std::{
    collections::HashMap,
    env,
    io::{self, Write},
    path::PathBuf,
    time::{Duration, Instant},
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
    account: account::Account,
    mode: &'static str,
    run: String,
    task: i64,
    sessions: HashMap<CatchKind, CatchSession>,
    latest: HashMap<CatchKind, (String, String, Instant)>,
    previous: HashMap<String, Instant>,
}

impl Ledger {
    fn open(root: PathBuf, mode: &'static str, task: i64) -> Self {
        Self {
            root,
            account: account::Account::default(),
            mode,
            run: run_id(),
            task,
            sessions: HashMap::new(),
            latest: HashMap::new(),
            previous: HashMap::new(),
        }
    }

    fn probe(&mut self, frame: &Frame<'_>, event: bool) -> Result {
        if let Some(reading) = self.account.probe(&self.root, frame.bgr(), event)? {
            self.select(reading)?;
        }
        Ok(())
    }

    fn select(&mut self, reading: account::Reading) -> Result {
        if self.account.update(&self.root, reading.multi, reading.raw) {
            self.previous
                .extend(self.latest.drain().map(|(_, (_, name, at))| (name, at)));
            self.previous
                .retain(|_, at| at.elapsed() <= Duration::from_secs(6));
            self.close(
                SessionEnd::Completed,
                if reading.multi {
                    "切换账号"
                } else {
                    "关闭多账号统计"
                },
            )?;
        }
        Ok(())
    }

    fn close(&mut self, status: SessionEnd, reason: &str) -> Result {
        self.latest.clear();
        let mut result = Ok(());
        for (_, mut session) in self.sessions.drain() {
            if Self::save(&mut session, |s| s.finish(status, reason)).is_err() {
                result = Err(WRITE_FAILED);
            }
        }
        result
    }

    fn session(&mut self, kind: CatchKind) -> Result<&mut CatchSession> {
        use std::collections::hash_map::Entry;
        Ok(match self.sessions.entry(kind) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let account = self.account.key();
                let session =
                    CatchSession::start(&self.root, account, kind, self.mode, &self.run, self.task)
                        .map_err(|_| "无法创建收获记录。")?;
                entry.insert(session)
            }
        })
    }

    fn record(&mut self, event: Event) -> Result {
        let Event {
            kind,
            catch,
            upgrade,
        } = event;
        let Some(name) = catch.name.clone() else {
            return Ok(());
        };
        if upgrade {
            // An upgrade cannot open a session, cross an account/day boundary,
            // or be applied to another creature of the same category.
            // The same species can have two different owners in the six-second
            // dialogue window. No name-only upgrade is safe in that case.
            if self.account.switching()
                || self
                    .previous
                    .get(&name)
                    .is_some_and(|at| at.elapsed() <= Duration::from_secs(6))
            {
                return Ok(());
            }
            if let (Some(session), Some((id, last, _))) =
                (self.sessions.get_mut(&kind), self.latest.get(&kind))
            {
                if id == session.id()
                    && last == &name
                    && session.account_key() == self.account.key()
                {
                    Self::save(session, |s| s.upgrade(&name, catch.radiant, catch.is_new))?;
                }
            }
        } else {
            let session = self.session(kind)?;
            Self::save(session, |s| s.record(catch))?;
            let id = session.id().to_owned();
            self.latest.insert(kind, (id, name, Instant::now()));
        }
        Ok(())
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

/// A dialogue can add a mark after the toast. Keep the species on both
/// observations so a late upgrade cannot light up a different catch.
#[derive(Default)]
pub(super) struct FishingRead {
    pub(super) landed: Option<String>,
    pub(super) radiant: Option<String>,
}

pub(super) struct Journal {
    watcher: Watcher,
    ledger: Option<Ledger>,
    pub(super) fish: u32,
    pub(super) casts: u32,
}

impl Journal {
    pub(super) fn account_key(&self) -> Option<&str> {
        let key = self.ledger.as_ref()?.account.key();
        (key != "default").then_some(key)
    }

    pub(super) fn between_casts(&mut self, frame: &Frame<'_>) {
        self.watcher.between_casts(frame.bgr());
    }

    /// Start the rate clock during the search. Reading the UID here also
    /// avoids loading the account OCR model just as the line hits the water.
    pub(super) fn searching(&mut self, frame: &Frame<'_>) -> Result {
        self.between_casts(frame);
        if let Some(ledger) = &mut self.ledger {
            ledger.probe(frame, false)?;
            ledger.session(CatchKind::Fishing)?;
        }
        Ok(())
    }

    pub(super) fn scope<T: AsRef<str>, E: AsRef<str> + From<&'static str>>(
        session: &super::input::Session<'_>,
        mode: &'static str,
        record: bool,
        work: impl FnOnce(&mut Self) -> std::result::Result<T, E>,
    ) -> std::result::Result<T, E> {
        let mut journal = Self::new(mode, session.context.task_id(), record)?;
        let result = work(&mut journal);
        let (status, reason) = match &result {
            _ if session.stopping() => (SessionEnd::Stopped, "用户停止"),
            Ok(reason) => (SessionEnd::Completed, reason.as_ref()),
            Err(reason) => (SessionEnd::Failed, reason.as_ref()),
        };
        journal.finish(status, reason)?;
        result
    }

    pub(super) fn new(mode: &'static str, task: i64, record: bool) -> Result<Self> {
        Ok(Self {
            watcher: Watcher::default(),
            ledger: record.then(|| Ledger::open(crate::data_dir(), mode, task)),
            fish: 0,
            casts: 0,
        })
    }

    pub(super) fn fishing(&mut self, frame: &Frame<'_>, event: FishingEvent) -> Result {
        self.casts += u32::from(matches!(event, FishingEvent::Cast));
        if let Some(ledger) = &mut self.ledger {
            ledger.probe(frame, true)?;
            let session = ledger.session(CatchKind::Fishing)?;
            Ledger::save(session, |s| s.fishing_event(event))?;
        }
        Ok(())
    }

    /// Return a fish name only for a new landing. A later radiant dialogue
    /// may upgrade the same fish without advancing the task's catch limit.
    pub(super) fn observe(&mut self, frame: &Frame<'_>) -> Result<FishingRead> {
        let mut read = FishingRead::default();
        let events = self.watcher.observe(frame, true);
        if let Some(ledger) = &mut self.ledger {
            ledger.probe(frame, !events.is_empty())?;
        }
        for event in events {
            if event.kind == CatchKind::Fishing && event.catch.name.is_some() {
                if !event.upgrade {
                    self.fish += 1;
                    read.landed.clone_from(&event.catch.name);
                }
                if event.catch.radiant {
                    read.radiant.clone_from(&event.catch.name);
                }
            }
            if let Some(ledger) = &mut self.ledger {
                ledger.record(event)?;
            }
        }
        Ok(read)
    }

    pub(super) fn beach(
        &mut self,
        frame: Option<&Frame<'_>>,
        progress: Option<&serde_json::Value>,
        reward: Option<(maapetit_account::Catch, bool)>,
    ) -> Result {
        let Some(ledger) = &mut self.ledger else {
            return Ok(());
        };
        if let Some(frame) = frame {
            ledger.probe(frame, reward.is_some())?;
            if progress.is_none() {
                return Ok(());
            }
        }
        let session = ledger.session(CatchKind::Shore)?;
        if let Some(progress) = progress {
            session.beach_progress(progress);
        }
        if let Some((catch, upgrade)) = reward {
            ledger.record(Event {
                kind: CatchKind::Shore,
                catch,
                upgrade,
            })
        } else if frame.is_some() {
            Ledger::save(session, CatchSession::flush)
        } else {
            Ok(())
        }
    }

    pub(super) fn finish(self, status: SessionEnd, reason: &str) -> Result {
        let Some(mut ledger) = self.ledger else {
            return Ok(());
        };
        ledger.close(status, reason)
    }
}

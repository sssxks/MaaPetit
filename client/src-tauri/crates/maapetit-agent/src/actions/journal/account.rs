//! Stabilize local HUD reads before changing the owner of an active journal.
use super::{Reader, Result};
use maapetit_account::read_multi_account_stats;
use std::{
    cell::OnceCell,
    fs,
    path::Path,
    time::{Duration, Instant},
};

#[derive(Default)]
pub(super) struct Account {
    confirmed: Option<String>,
    pending: Option<String>,
    last: Option<Instant>,
    reader: OnceCell<Option<Reader>>,
}

pub(super) struct Reading {
    pub(super) multi: bool,
    pub(super) raw: Option<String>,
}

fn digits(key: &str) -> Option<&str> {
    key.strip_prefix("CN:")
        .filter(|s| s.len() == 9 && s.bytes().all(|b| b.is_ascii_digit()))
}

// An unseen initial UID requires a second read when other local accounts
// exist. Never choose the first file as a fallback for missing OCR.
fn familiar(root: &Path, uid: &str) -> bool {
    let mut any = false;
    for scope in ["fishing_stats", "harvest_stats"] {
        let path = root.join("config").join(scope).join("CN");
        let Ok(files) = fs::read_dir(path) else {
            continue;
        };
        for file in files.flatten() {
            let path = file.path();
            if path.extension().is_none_or(|v| v != "json") {
                continue;
            }
            let Some(id) = path.file_stem().and_then(|v| v.to_str()) else {
                continue;
            };
            if id.len() != 9 || !id.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            if id == uid {
                return true;
            }
            any = true;
        }
    }
    !any
}

impl Account {
    pub(super) fn key(&self) -> &str {
        self.confirmed.as_deref().unwrap_or("default")
    }

    pub(super) fn probe(
        &mut self,
        root: &Path,
        bgr: &[u8],
        event: bool,
    ) -> Result<Option<Reading>> {
        let now = Instant::now();
        // Assist frames also give us an opportunity to confirm a switch before
        // the next catch. A reel can call both fishing() and observe() on one frame.
        let interval = if event || self.pending.is_some() {
            Duration::from_millis(250)
        } else {
            Duration::from_secs(3)
        };
        if self
            .last
            .is_some_and(|at| now.duration_since(at) < interval)
        {
            return Ok(None);
        }
        let multi = read_multi_account_stats(root).map_err(|_| "无法读取多账号设置。")?;
        let raw = if multi {
            self.reader.get_or_init(Reader::load);
            self.reader
                .get_mut()
                .and_then(Option::as_mut)
                .and_then(|r| r.account(bgr))
        } else {
            None
        };
        self.last = Some(Instant::now());
        Ok(Some(Reading { multi, raw }))
    }

    pub(super) fn switching(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn update(&mut self, root: &Path, multi: bool, raw: Option<String>) -> bool {
        if !multi {
            self.pending = None;
            return self.confirmed.take().is_some();
        }
        let Some(key) = raw.filter(|key| digits(key).is_some()) else {
            return false;
        };
        if self.confirmed.as_ref() == Some(&key) {
            self.pending = None;
            return false;
        }
        if self.pending.as_ref() != Some(&key)
            && (self.confirmed.is_some() || !familiar(root, &key[3..]))
        {
            self.pending = Some(key);
            return false;
        }
        self.confirmed = Some(key);
        self.pending = None;
        true
    }
}

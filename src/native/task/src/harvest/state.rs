//! Host-independent transitions. The caller owns the clock, ledger handles
//! and OCR calls, including when a failed read should be retried.
use super::{Observation, Rows, Slot};
use crate::creature::Kind;
use std::{collections::HashMap, time::Duration};

pub const RECENT: Duration = Duration::from_secs(6);
pub const RESET: Duration = Duration::from_millis(350);
pub const REEMIT: Duration = Duration::from_millis(450);
pub const SUPPRESS: f64 = 4.5;
pub const DEDUP: f64 = 5.;

#[derive(Default)]
pub struct Signature {
    words: Vec<u64>,
    shape: [usize; 2],
}
impl Signature {
    pub fn pack(shape: [usize; 2], bits: impl Iterator<Item = bool>) -> Self {
        let mut words = Vec::with_capacity(shape[0].saturating_mul(shape[1]).div_ceil(64));
        for (i, b) in bits.enumerate() {
            if i % 64 == 0 {
                words.push(0);
            }
            words[i / 64] |= u64::from(b) << (i % 64);
        }
        Self { words, shape }
    }

    pub fn ink(&self) -> usize {
        self.words.iter().map(|w| w.count_ones() as usize).sum()
    }

    pub fn same(&self, other: &Self) -> bool {
        self.compare(other, false)
    }

    fn compare(&self, other: &Self, resident: bool) -> bool {
        if self.shape != other.shape || self.words.len() != other.words.len() {
            return false;
        }
        let (mut union, mut diff) = (0usize, 0usize);
        for (a, b) in self.words.iter().zip(&other.words) {
            union += (a | b).count_ones() as usize;
            diff += (a ^ b).count_ones() as usize;
        }
        // Resident uses Python round (ties to even), native uses integer division.
        let limit = if resident {
            (union as f64 * 0.1).round_ties_even() as usize
        } else {
            union / 10
        };
        union >= 12 && diff <= 8.max(limit)
    }
}

/// Neutral bright strokes on the translucent toast.
pub fn glyph<T: Copy + PartialOrd + From<u8> + std::ops::Sub<Output = T>>(
    mut channels: impl Iterator<Item = T>,
) -> bool {
    let Some(first) = channels.next() else {
        return false;
    };
    let (mut low, mut high) = (first, first);
    for value in channels {
        if value < low {
            low = value;
        } else if value > high {
            high = value;
        } else if value.partial_cmp(&low).is_none() {
            return false;
        }
    }
    low >= T::from(185) && high - low <= T::from(45)
}

#[derive(Default)]
pub struct Stack {
    counts: Vec<(String, usize)>,
    bottom: String,
}
impl Stack {
    pub fn clear(&mut self) {
        self.counts.clear();
        self.bottom.clear();
    }
    pub fn is_empty(&self) -> bool {
        self.counts.is_empty()
    }

    /// Consume each previously visible copy once. Counts are tiny (two
    /// badges, sometimes multiple OCR baselines per badge).
    pub fn consume(&mut self, key: &str) -> bool {
        if let Some((_, n)) = self
            .counts
            .iter_mut()
            .find(|(name, n)| name == key && *n > 0)
        {
            *n -= 1;
            true
        } else {
            false
        }
    }

    pub fn switched(&self, key: &str) -> bool {
        !key.is_empty() && !self.bottom.is_empty() && key != self.bottom
    }

    pub fn replace<'a>(&mut self, keys: impl Iterator<Item = &'a str>, bottom: String) {
        self.counts.clear();
        for key in keys {
            if let Some((_, n)) = self.counts.iter_mut().find(|(k, _)| k == key) {
                *n += 1;
            } else {
                self.counts.push((key.into(), 1));
            }
        }
        if !bottom.is_empty() {
            self.bottom = bottom;
        }
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Marks {
    pub radiant: bool,
    pub is_new: bool,
}

impl Marks {
    pub fn upgrade(&mut self, seen: Self) -> Option<Self> {
        let extra = Self {
            radiant: seen.radiant && !self.radiant,
            is_new: seen.is_new && !self.is_new,
        };
        self.radiant |= extra.radiant;
        self.is_new |= extra.is_new;
        (extra.radiant || extra.is_new).then_some(extra)
    }
}
impl From<Observation<'_>> for Marks {
    fn from(o: Observation<'_>) -> Self {
        Self {
            radiant: o.radiant,
            is_new: o.is_new,
        }
    }
}

#[derive(PartialEq, Eq)]
struct Content {
    name: String,
    kind: Kind,
    marks: Marks,
}

impl Content {
    fn matches(&self, o: Observation<'_>) -> bool {
        self.name == o.species.name && self.kind == o.species.kind
    }
}

impl From<Observation<'_>> for Content {
    fn from(o: Observation<'_>) -> Self {
        Self {
            name: o.species.name.into(),
            kind: o.species.kind,
            marks: o.into(),
        }
    }
}

/// The ledger may rebind or close sessions while a bubble is visible.
/// Only read current owner information at the point of reconciliation.
pub struct Recent {
    pub name: String,
    pub kind: String,
    pub session: Option<String>,
    pub marks: Marks,
}

pub enum Decision {
    Record,
    Upgrade { index: usize, extra: Marks },
}

#[derive(Default)]
pub struct Watcher {
    absent: Option<f64>,
    signature: Option<([Slot; 2], Signature)>,
    stack: Stack,
    emitted: HashMap<String, f64>,
    suppressed: Vec<(f64, Option<String>)>,
    has_dialogue: bool,
    visible: Option<Content>,
    ambiguous: Option<Content>,
    last: Option<(f64, Content)>,
}

impl Watcher {
    pub fn prune(&mut self, now: f64) {
        self.suppressed.retain(|(t, _)| now - t <= SUPPRESS);
    }

    pub fn suppress(&mut self, name: Option<&str>, now: f64) {
        self.suppressed.push((
            now,
            name.map(super::trim_ocr)
                .filter(|s| !s.is_empty())
                .map(String::from),
        ));
    }

    fn suppressed(&self, o: Observation<'_>, now: f64) -> bool {
        o.species.kind == Kind::Fish
            && self.suppressed.iter().any(|(t, name)| {
                now - t <= SUPPRESS && name.as_deref().is_none_or(|n| n == o.species.name)
            })
    }

    pub fn visible_toast(&mut self, visible: bool, now: f64) {
        if visible {
            self.absent = None;
            return;
        }
        self.signature = None;
        if now - *self.absent.get_or_insert(now) >= RESET.as_secs_f64() {
            self.stack.clear();
        }
    }

    pub fn read_toast(&mut self, slots: [Slot; 2], mask: Option<Signature>) -> bool {
        let Some(mask) = mask else {
            self.signature = None;
            return true;
        };
        if let Some((prev, old)) = &self.signature
            && *prev == slots
            && old.compare(&mask, true)
        {
            return false;
        }
        // As in the resident loop, commit before OCR. A repeated stationary
        // toast (even one the engine could not read) should be cheap.
        self.signature = Some((slots, mask));
        true
    }

    pub fn accept<'a>(&mut self, rows: Rows<'a>, now: f64) -> Vec<Observation<'a>> {
        // Keep first-seen order, preferring a radiant reading for all
        // copies of the same species in this frame.
        let mut groups: Vec<(Observation, usize)> = Vec::new();
        for &o in &rows.observations {
            let delta = usize::from(!self.stack.consume(o.species.name));
            if let Some((best, n)) = groups
                .iter_mut()
                .find(|(b, _)| b.species.name == o.species.name)
            {
                *n += delta;
                if o.radiant && !best.radiant {
                    *best = o;
                }
            } else {
                groups.push((o, delta));
            }
        }
        let mut result: Vec<_> = groups
            .into_iter()
            .flat_map(|(o, n)| std::iter::repeat_n(o, n))
            .collect();
        if let Some(&bottom) = rows.bottom_index.and_then(|i| rows.observations.get(i))
            && self.stack.switched(&rows.bottom_raw)
            && !result.iter().any(|o| o.species.name == bottom.species.name)
            && now
                - self
                    .emitted
                    .get(bottom.species.name)
                    .copied()
                    .unwrap_or(-1e9)
                >= REEMIT.as_secs_f64()
        {
            result.push(bottom);
        }
        self.stack.replace(
            rows.observations.iter().map(|o| o.species.name),
            rows.bottom_raw,
        );
        result.retain(|&o| !self.suppressed(o, now));
        for o in &result {
            self.emitted.insert(o.species.name.into(), now);
        }
        result
    }

    pub fn reset_dialogue(&mut self) {
        self.has_dialogue = false;
        self.visible = None;
        self.ambiguous = None;
    }

    pub fn read_dialogue(&self, signed: bool, changed: bool) -> bool {
        !signed || changed || !self.has_dialogue
    }

    pub fn dialogue(
        &mut self,
        signed: bool,
        obs: Option<Observation<'_>>,
        now: f64,
        recent: &[Recent],
    ) -> Option<Decision> {
        self.has_dialogue |= signed;
        let o = obs?;
        if self.ambiguous.as_ref().is_some_and(|a| a.matches(o)) {
            return None;
        }
        self.ambiguous = None;
        if self
            .visible
            .as_ref()
            .is_some_and(|v| v.matches(o) && v.marks == o.into())
        {
            return None;
        }
        self.visible = Some(o.into());
        if self.suppressed(o, now) {
            return None;
        }
        if let Some((t, last)) = &self.last
            && now - t <= DEDUP
            && last.name == o.species.name
            && last.marks == o.into()
        {
            return None;
        }
        let mut matches = recent
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, r)| r.kind == o.species.kind.label() && r.name == o.species.name);
        if let Some((index, r)) = matches.next() {
            if matches.any(|(_, other)| other.session != r.session) {
                // Expiry of one owner cannot disambiguate a still-visible bubble.
                self.ambiguous = Some(o.into());
                return None;
            }
            self.last = Some((now, o.into()));
            let mut marks = r.marks;
            Some(Decision::Upgrade {
                index,
                extra: marks.upgrade(o.into())?,
            })
        } else {
            self.last = Some((now, o.into()));
            self.emitted.insert(o.species.name.into(), now);
            Some(Decision::Record)
        }
    }
}

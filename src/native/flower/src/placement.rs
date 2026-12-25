//! One tile, including recall and post-release verification. The host owns
//! input, image capture, cancellation and durable pending/confirmed writes.

use std::num::NonZeroU32;

pub const PREVIEW_RETRIES: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drag {
    Unreadable,
    Blocked,
    Cancelled,
    Released,
}

#[derive(Clone, Copy, Debug)]
pub enum Stack {
    Missing,
    Unreadable,
    Count(NonZeroU32),
}

impl Stack {
    /// A visible card with a zero OCR reading is unreadable. Only a missing
    /// card can establish that the last item was consumed.
    pub fn visible(count: u32) -> Self {
        NonZeroU32::new(count).map_or(Self::Unreadable, Self::Count)
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Tile {
    Changed,
    Unchanged,
    /// A green preview was observed but the HUD now covers the tile.
    Covered,
}

#[derive(Clone, Copy, Debug)]
pub struct Observation {
    pub tile: Tile,
    pub stack: Stack,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Placed,
    Skipped,
    Cancelled,
    NoPreview,
    Unconfirmed { remaining: Option<u32> },
}

/// The only operations that can be requested from a game adapter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Drag { retry: u8 },
    CheckRecall,
    Observe { attempt: u8 },
    Done(Outcome),
}

#[derive(Clone, Copy, Debug)]
pub enum Event {
    Dragged(Drag),
    /// Same card, growth stage and count were verified after cancellation.
    Recalled,
    Observed(Observation),
}

enum Stage {
    Drag(u8),
    RecallUnreadable(u8),
    RecallBlocked,
    Observe(u8),
    Done(Outcome),
}

pub struct Placement {
    before: NonZeroU32,
    stage: Stage,
}

impl Placement {
    pub fn new(before: NonZeroU32) -> Self {
        Self {
            before,
            stage: Stage::Drag(0),
        }
    }

    pub fn action(&self) -> Action {
        match self.stage {
            Stage::Drag(retry) => Action::Drag { retry },
            Stage::RecallUnreadable(_) | Stage::RecallBlocked => Action::CheckRecall,
            Stage::Observe(attempt) => Action::Observe { attempt },
            Stage::Done(outcome) => Action::Done(outcome),
        }
    }

    /// A release is irreversible. From that point onward we can only inspect
    /// more evidence or terminate, even if the caller sends a stale event.
    pub fn advance(&mut self, event: Event) -> Result<(), &'static str> {
        use Stage::{Done, Drag as Ready, Observe, RecallBlocked, RecallUnreadable};
        self.stage = match (&self.stage, event) {
            (Ready(_), Event::Dragged(Drag::Cancelled)) => Done(Outcome::Cancelled),
            (Ready(_), Event::Dragged(Drag::Blocked)) => RecallBlocked,
            (Ready(n), Event::Dragged(Drag::Unreadable)) => RecallUnreadable(*n),
            (Ready(_), Event::Dragged(Drag::Released)) => Observe(0),
            (RecallBlocked, Event::Recalled) => Done(Outcome::Skipped),
            (RecallUnreadable(n), Event::Recalled) if *n < PREVIEW_RETRIES => Ready(n + 1),
            (RecallUnreadable(_), Event::Recalled) => Done(Outcome::NoPreview),
            (Observe(attempt), Event::Observed(Observation { tile, stack })) => {
                let remaining = match stack {
                    Stack::Count(n) => Some(n.get()),
                    Stack::Missing if self.before.get() == 1 => Some(0),
                    Stack::Missing | Stack::Unreadable => None,
                };
                if !matches!(tile, Tile::Unchanged) && remaining == Some(self.before.get() - 1) {
                    Done(Outcome::Placed)
                } else if *attempt == 0 {
                    Observe(1)
                } else {
                    Done(Outcome::Unconfirmed { remaining })
                }
            }
            _ => return Err("摆放事件与当前进度不符，请核对该格。"),
        };
        Ok(())
    }
}

/// Synchronous hosts can use callbacks. Event-driven hosts use the same
/// transitions one observation at a time.
pub fn place<E>(
    before: NonZeroU32,
    mut drag: impl FnMut(u8) -> Result<Drag, E>,
    mut recall: impl FnMut() -> Result<(), E>,
    mut observe: impl FnMut(u8) -> Result<Observation, E>,
) -> Result<Outcome, E> {
    let mut placement = Placement::new(before);
    loop {
        let event = match placement.action() {
            Action::Drag { retry } => Event::Dragged(drag(retry)?),
            Action::CheckRecall => {
                recall()?;
                Event::Recalled
            }
            Action::Observe { attempt } => Event::Observed(observe(attempt)?),
            Action::Done(outcome) => return Ok(outcome),
        };
        placement
            .advance(event)
            .expect("callback matches the requested action");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_recall_cannot_turn_a_release_into_a_retry() {
        let mut placement = Placement::new(NonZeroU32::MIN);
        placement.advance(Event::Dragged(Drag::Released)).unwrap();
        assert!(placement.advance(Event::Recalled).is_err());
        assert_eq!(placement.action(), Action::Observe { attempt: 0 });
        placement
            .advance(Event::Observed(Observation {
                stack: Stack::Missing,
                tile: Tile::Changed,
            }))
            .unwrap();
        assert!(placement.advance(Event::Dragged(Drag::Unreadable)).is_err());
        assert_eq!(placement.action(), Action::Done(Outcome::Placed));
    }

    #[test]
    fn recall_failure_aborts_before_new_input() {
        let result = place(
            NonZeroU32::MIN,
            |retry| {
                assert_eq!(retry, 0);
                Ok(Drag::Unreadable)
            },
            || Err("camera moved"),
            |_| unreachable!(),
        );
        assert_eq!(result, Err("camera moved"));
    }

    #[test]
    fn unseen_last_card_is_distinct_from_unreadable_count() {
        for (stack, tile, outcome) in [
            (
                Stack::Unreadable,
                Tile::Covered,
                Outcome::Unconfirmed { remaining: None },
            ),
            (Stack::Missing, Tile::Covered, Outcome::Placed),
            (
                Stack::Missing,
                Tile::Unchanged,
                Outcome::Unconfirmed { remaining: Some(0) },
            ),
        ] {
            let result = place::<()>(
                NonZeroU32::MIN,
                |retry| {
                    assert_eq!(retry, 0);
                    Ok(Drag::Released)
                },
                || unreachable!(),
                |_| Ok(Observation { tile, stack }),
            );
            assert_eq!(result, Ok(outcome));
        }
    }

    #[test]
    fn a_late_confirmation_only_rechecks_the_observation() {
        let mut drags = 0;
        let result = place::<()>(
            NonZeroU32::new(5).unwrap(),
            |_| {
                drags += 1;
                Ok(Drag::Released)
            },
            || unreachable!(),
            |attempt| {
                Ok(Observation {
                    tile: Tile::Changed,
                    stack: Stack::visible(5 - u32::from(attempt)),
                })
            },
        );
        assert_eq!(result, Ok(Outcome::Placed));
        assert_eq!(drags, 1);
    }
}

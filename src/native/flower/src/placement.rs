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
    Count(u32),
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

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Placed,
    Skipped,
    Cancelled,
    NoPreview,
    Unconfirmed { remaining: Option<u32> },
}

/// A successful recall means the *same* stack has been verified and the
/// checkpoint cleared. An error aborts the sequence without another input.
pub fn place<E>(
    before: NonZeroU32,
    mut drag: impl FnMut(u8) -> Result<Drag, E>,
    mut recall: impl FnMut() -> Result<(), E>,
    mut observe: impl FnMut(u8) -> Result<Observation, E>,
) -> Result<Outcome, E> {
    for retry in 0..=PREVIEW_RETRIES {
        match drag(retry)? {
            Drag::Cancelled => return Ok(Outcome::Cancelled),
            Drag::Blocked => {
                recall()?;
                return Ok(Outcome::Skipped);
            }
            Drag::Unreadable => recall()?,
            Drag::Released => {
                // Once released we can re-read the evidence, never repeat the input.
                let mut remaining = None;
                for attempt in 0..2 {
                    let Observation { tile, stack } = observe(attempt)?;
                    remaining = match stack {
                        Stack::Count(count) => Some(count),
                        Stack::Missing if before.get() == 1 => Some(0),
                        Stack::Missing | Stack::Unreadable => None,
                    };
                    if !matches!(tile, Tile::Unchanged) && remaining == Some(before.get() - 1) {
                        return Ok(Outcome::Placed);
                    }
                }
                return Ok(Outcome::Unconfirmed { remaining });
            }
        }
    }
    Ok(Outcome::NoPreview)
}

#[cfg(test)]
mod tests {
    use super::*;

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
                    stack: Stack::Count(5 - u32::from(attempt)),
                })
            },
        );
        assert_eq!(result, Ok(Outcome::Placed));
        assert_eq!(drags, 1);
    }
}

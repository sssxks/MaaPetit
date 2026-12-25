use petit_flower::placement::{Action, Drag, Event, Observation, Outcome, Placement, Stack, Tile};
use serde_json::{Value, json};
use std::num::NonZeroU32;

const INVALID: &str = "单格摆放记录无效，请核对该格。";

fn event(value: &Value) -> Result<Event, &'static str> {
    match value.as_str() {
        Some("blocked") => Ok(Event::Dragged(Drag::Blocked)),
        Some("unreadable") => Ok(Event::Dragged(Drag::Unreadable)),
        Some("cancelled") => Ok(Event::Dragged(Drag::Cancelled)),
        Some("released") => Ok(Event::Dragged(Drag::Released)),
        Some("recalled") => Ok(Event::Recalled),
        None if value.is_object() => {
            let tile = match value["tile"].as_str() {
                Some("covered") => Tile::Covered,
                Some("changed") => Tile::Changed,
                Some("unchanged") => Tile::Unchanged,
                _ => return Err(INVALID),
            };
            let stack = match value.get("stack") {
                Some(Value::Null) => Stack::Unreadable,
                Some(Value::String(s)) if s == "missing" => Stack::Missing,
                Some(n) => {
                    Stack::visible(u32::try_from(n.as_u64().ok_or(INVALID)?).map_err(|_| INVALID)?)
                }
                None => return Err(INVALID),
            };
            Ok(Event::Observed(Observation { tile, stack }))
        }
        _ => Err(INVALID),
    }
}

/// A tile has at most two recalled retries, a release and two observations.
/// Replay only the caller's evidence, never perform or repeat any actual input.
pub fn next(input: &[u8]) -> Result<Value, &'static str> {
    let request: Value = serde_json::from_slice(input).map_err(|_| INVALID)?;
    let before = request["before"]
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .and_then(NonZeroU32::new)
        .ok_or(INVALID)?;
    let mut placement = Placement::new(before);
    for item in request["events"].as_array().ok_or(INVALID)? {
        placement.advance(event(item)?)?;
    }
    Ok(match placement.action() {
        Action::Drag { retry } => json!({"action":"drag","retry":retry}),
        Action::CheckRecall => json!({"action":"check_recall"}),
        Action::Observe { attempt } => json!({"action":"observe","attempt":attempt}),
        Action::Done(outcome) => match outcome {
            Outcome::Placed => json!({"result":"placed"}),
            Outcome::Skipped => json!({"result":"skipped"}),
            Outcome::Cancelled => json!({"result":"cancelled"}),
            Outcome::NoPreview => json!({"result":"no_preview"}),
            Outcome::Unconfirmed { remaining } => {
                json!({"result":"unconfirmed","remaining":remaining})
            }
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(events: Value) -> Result<Value, &'static str> {
        next(json!({"before":1,"events":events}).to_string().as_bytes())
    }

    #[test]
    fn zero_from_the_native_reader_is_not_a_disappeared_last_card() {
        let frame = json!({"tile":"changed","stack":0});
        assert_eq!(
            run(json!(["released", frame])).unwrap()["action"],
            "observe"
        );
        assert_eq!(
            run(json!(["released", frame, frame])).unwrap(),
            json!({"result":"unconfirmed","remaining":null})
        );
    }

    #[test]
    fn never_retry_after_a_release_even_if_a_frame_is_inconclusive() {
        assert_eq!(
            run(json!(["unreadable"])).unwrap()["action"],
            "check_recall"
        );
        assert_eq!(
            run(json!(["unreadable", "recalled"])).unwrap(),
            json!({"action":"drag","retry":1})
        );
        let first = json!({"tile":"changed","stack":null});
        assert_eq!(
            run(json!(["released", first])).unwrap(),
            json!({"action":"observe","attempt":1})
        );
        assert_eq!(
            run(json!(["released", first, first])).unwrap()["result"],
            "unconfirmed"
        );
        assert!(run(json!(["released", "recalled"])).is_err());
        assert!(run(json!(["released",{"tile":"covered"}])).is_err());
        assert_eq!(
            run(json!(["released",{"tile":"covered","stack":"missing"}])).unwrap()["result"],
            "placed"
        );
    }
}

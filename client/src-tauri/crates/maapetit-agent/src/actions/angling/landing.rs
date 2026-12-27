use super::super::journal::FishingRead;
use chrono::{Local, SecondsFormat};
use std::time::{Duration, Instant};
use uuid::Uuid;

pub(super) struct Landing {
    pub(super) start: Instant,
    pub(super) name: Option<String>,
    radiant: bool,
}
impl Default for Landing {
    fn default() -> Self {
        Self {
            start: Instant::now(),
            name: None,
            radiant: false,
        }
    }
}
impl Landing {
    /// True once on the first frame with a matching radiant marker.
    pub(super) fn observe(&mut self, read: FishingRead) -> bool {
        if let Some(name) = read.landed {
            self.name = Some(name);
        }
        if self.radiant || self.name.is_none() || read.radiant != self.name {
            return false;
        }
        self.radiant = true;
        true
    }

    pub(super) fn event(&self, mode: &str, cast: u32) -> Option<String> {
        if !self.radiant || !matches!(mode, "coastal" | "inland_lake") {
            return None;
        }
        let name = self
            .name
            .as_ref()?
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let name: String = name.chars().take(40).collect();
        let packet = serde_json::json!({
            "v": 1,
            "event_id": Uuid::new_v4().simple().to_string(),
            "kind": "fishing.radiant_catch",
            "occurred_at": Local::now().to_rfc3339_opts(SecondsFormat::Millis, false),
            "data": {
                "mode": mode,
                "fish_name": (!name.is_empty()).then_some(name),
                "cast_index": cast,
            }
        });
        Some(format!("__MAAPETIT_EVENT_V1__{packet}"))
    }

    pub(super) fn finished(&self, ready: bool) -> bool {
        let elapsed = self.start.elapsed();
        elapsed >= Duration::from_secs(6)
            || (ready
                && elapsed >= Duration::from_millis(if self.name.is_some() { 900 } else { 3200 }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn radiant_dialogue_after_a_toast_keeps_the_name_and_cast_number() {
        let mut landing = Landing::default();
        let name = Some("  焕彩   海鱼  ".into());
        assert!(!landing.observe(FishingRead {
            landed: name.clone(),
            radiant: None
        }));
        assert!(!landing.observe(FishingRead {
            landed: None,
            radiant: Some("别的鱼".into())
        }));
        assert!(landing.event("coastal", 4).is_none());
        let mark = || FishingRead {
            landed: None,
            radiant: name.clone(),
        };
        assert!(landing.observe(mark()));
        assert!(!landing.observe(mark()));
        assert!(landing.event("bazaar_bridge", 4).is_none());
        let wire = landing.event("coastal", 4).unwrap();
        let packet: serde_json::Value =
            serde_json::from_str(wire.strip_prefix("__MAAPETIT_EVENT_V1__").unwrap()).unwrap();
        assert_eq!(packet["kind"], "fishing.radiant_catch");
        assert_eq!(
            packet["data"],
            serde_json::json!({"mode":"coastal","fish_name":"焕彩 海鱼","cast_index":4})
        );
        assert!(
            chrono::DateTime::parse_from_rfc3339(packet["occurred_at"].as_str().unwrap()).is_ok()
        );
    }
}

//! One host alert per dry spell. Going home can reset the idle-stop
//! timer, but it never ends an alert. Only a real catch does that.
pub struct CatchWatch {
    task: i64,
    since: f64,
    interval: f64,
    cycle: u64,
    alerted: bool,
}

impl CatchWatch {
    /// Times are active seconds. The caller only polls while actually
    /// fishing, after checking whether a stop or recovery has priority.
    pub fn new(task: i64, started: f64, minutes: u32) -> Self {
        Self {
            task,
            since: started,
            interval: f64::from(minutes) * 60.,
            cycle: 1,
            alerted: false,
        }
    }

    pub fn patrol(&mut self, now: f64) -> Option<String> {
        if !self.alerted && now - self.since >= self.interval {
            self.alerted = true;
            self.event()
        } else {
            None
        }
    }

    pub fn caught(&mut self, now: f64) -> Option<String> {
        self.since = now;
        if !self.alerted {
            return None;
        }
        self.alerted = false;
        let event = self.event();
        self.cycle += 1;
        event
    }

    fn event(&self) -> Option<String> {
        let (task, cycle, active) = (self.task, self.cycle, self.alerted);
        (task > 0).then(|| format!(
            r#"__MAAPETIT_FISHING_NO_CATCH_V2__{{"task": {task}, "cycle": {cycle}, "active": {active}}}"#
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn payload(line: Option<String>) -> serde_json::Value {
        let text = line.unwrap();
        let data = text
            .strip_prefix("__MAAPETIT_FISHING_NO_CATCH_V2__")
            .unwrap();
        assert!(data.len() <= 96);
        serde_json::from_str(data).unwrap()
    }

    #[test]
    fn a_catch_retracts_only_an_active_alert_and_rearms_the_full_interval() {
        let mut watch = CatchWatch::new(53, 10., 5);
        assert!(watch.patrol(309.99).is_none());
        assert!(watch.caught(309.99).is_none());
        assert!(watch.patrol(600.).is_none());
        assert_eq!(
            payload(watch.patrol(610.)),
            json!({"task":53,"cycle":1,"active":true})
        );
        assert!(watch.patrol(960.).is_none());
        assert_eq!(
            payload(watch.caught(970.)),
            json!({"task":53,"cycle":1,"active":false})
        );
        assert!(watch.caught(980.).is_none());
        assert_eq!(
            payload(watch.patrol(1280.)),
            json!({"task":53,"cycle":2,"active":true})
        );
        assert!(CatchWatch::new(0, 0., 5).patrol(300.).is_none());
    }
}

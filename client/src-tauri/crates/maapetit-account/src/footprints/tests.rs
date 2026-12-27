use super::*;
use crate::make_temp_root;
use std::fs;

fn time(value: &str) -> Stamp {
    format!("2026-12-{value}+08:00").parse().unwrap()
}

#[test]
fn period_starts_at_the_next_boundary_and_coalesces_missed_checks() {
    use FootprintTiming::*;
    let start = time("26T20:17:00");
    assert_eq!(Hourly.due(start, start), None);
    assert_eq!(
        HalfHourly.due(start, time("26T23:46:02")),
        Some(time("26T23:30:00"))
    );
    let at = time("27T05:50:00");
    assert_eq!(Hourly.due(at, at), Some(at));
    assert_eq!(HalfHourly.due(start, time("27T05:59:59")), Some(at));
    let late = at + TimeDelta::milliseconds(1);
    assert_eq!(Hourly.due(late, time("27T05:59:59")), None);
    let reset = time("27T06:00:00");
    assert_eq!(Hourly.due(late, reset), Some(reset));
    let daily = Daily(at.time());
    assert_eq!(daily.due(start, late), Some(at));
    assert_eq!(daily.due(start, reset), None);
}

#[test]
fn periodic_and_daily_records_share_neither_slots_nor_accounts() {
    let root = make_temp_root("footprints");
    fs::create_dir(root.join("config")).unwrap();
    let path = root.join("config/account_state.json");
    let at = time("27T05:50:00");
    let old = json!({"current_uid":"123456","accounts":{"123456":{(DAILY):{"2026-12-26":true},"other":[42]},"CN:654321":{"notes":"kept"}}});
    fs::write(&path, old.to_string()).unwrap();
    let now = Instant::now();
    let mut daily = FootprintSchedule::new(&root, FootprintTiming::Daily(at.time())).unwrap();
    assert!(daily.pending(at.into(), now, None).unwrap().is_none());
    let second = daily
        .pending(at.into(), now, Some("654321"))
        .unwrap()
        .unwrap();
    let after = time("27T06:00:01");
    daily
        .record(
            second,
            FootprintResult::Collected {
                permanent: 2,
                daily: 4,
            },
            after.into(),
        )
        .unwrap();
    let mut period = FootprintSchedule::new(&root, FootprintTiming::HalfHourly).unwrap();
    let first = period.pending(at.into(), now, None).unwrap().unwrap();
    period
        .record(first, FootprintResult::NoBadge, at.into())
        .unwrap();
    let mut restarted = FootprintSchedule::new(&root, FootprintTiming::Hourly).unwrap();
    assert!(restarted
        .pending(at.into(), now, Some("CN:123456"))
        .unwrap()
        .is_none());
    let saved = maapetit_storage::read_json(&path).unwrap().unwrap();
    assert_eq!(saved["current_uid"], "123456");
    let rows = &saved["accounts"];
    assert_eq!(rows["123456"], old["accounts"]["123456"]);
    assert_eq!(rows["CN:654321"]["notes"], "kept");
    assert_eq!(
        rows["CN:654321"][DAILY]["2026-12-26"],
        json!({"status":"done","scheduled_time":"05:50","claimed_perm":2,"claimed_daily":4,"claimed_at":after.to_rfc3339_opts(SecondsFormat::Secs,false)})
    );
    assert_eq!(
        rows["CN:123456"][PERIODIC]["2026-12-26"]["last_slot_key"],
        "2026-12-27T05:50"
    );
    assert!(restarted
        .pending(at.into(), now, Some("CN:654321"))
        .unwrap()
        .is_some());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn three_failed_trips_defer_only_the_current_slot() {
    let root = make_temp_root("footprints-fail");
    let mut plan = FootprintSchedule::new(&root, FootprintTiming::Hourly).unwrap();
    let start = time("26T23:00:00");
    let tick = Instant::now();
    for second in [0, 60, 120] {
        let retry = tick + Duration::from_secs(second);
        assert!(plan.pending(start.into(), retry, None).unwrap().is_some());
        plan.retry(retry);
        assert!(plan
            .pending(start.into(), retry + Duration::from_secs(59), None)
            .unwrap()
            .is_none());
    }
    assert!(plan
        .pending(start.into(), tick + Duration::from_secs(181), None)
        .unwrap()
        .is_none());
    assert!(plan
        .pending(
            time("27T00:00:00").into(),
            tick + Duration::from_secs(3600),
            None
        )
        .unwrap()
        .is_some());
    assert!(!root.join("config/account_state.json").exists());
    fs::remove_dir_all(root).unwrap();
}

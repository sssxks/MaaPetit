use super::*;
use crate::{
    build_fishing_stats_readonly_in_root, fishing_report_stats,
    harvest_stats::build_harvest_stats_response_in, make_temp_root, track_fishing_run,
    FishingMetric, FishingStop,
};
use std::{fs, time::Duration};

fn caught(name: &str) -> Catch {
    Catch {
        name: Some(name.into()),
        ..Default::default()
    }
}
fn begin(root: &Path, key: &str, kind: CatchKind) -> CatchSession {
    CatchSession::start(root, key, kind, "assist", "fixture", 17).unwrap()
}
fn journal(s: &CatchSession) -> Value {
    let path = s.kind.store().path(&s.root, &s.owner).unwrap();
    maapetit_storage::read_json(&path).unwrap().unwrap()
}
#[test]
fn upgrades_revise_one_entry_and_both_reporting_views() {
    let root = make_temp_root("caught");
    let _run = track_fishing_run("fixture");
    let key = "CN:123456789";
    let mut s = begin(&root, key, CatchKind::Fishing);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let report = |mode| {
        runtime
            .block_on(fishing_report_stats(&root, "fixture", &[17], mode))
            .unwrap()
    };
    s.fishing_event(FishingEvent::Cast).unwrap();
    s.record(Catch {
        rarity: Rarity::Gold,
        ..caught("金鳟")
    })
    .unwrap();
    assert_eq!(report(Some("assist")).counts(), (1, 1));
    assert!(s.upgrade("草鱼", true, true).is_err());
    s.upgrade("金鳟", true, true).unwrap();
    s.upgrade("金鳟", true, true).unwrap();
    let events = s.take_commits();
    assert_eq!(events.len(), 3);
    for (i, event) in events.iter().enumerate() {
        assert_eq!(event["data"]["reason"], ["progress", "catch", "upgrade"][i]);
        assert_eq!(event["data"]["revision"], i + 1);
        for private in ["fixture", "金鳟", key, "123456789", "meta", "account_key"] {
            assert!(!event.to_string().contains(private));
        }
    }
    let activity = s.activity().unwrap();
    assert_eq!(activity["radiant"], 1);
    assert_eq!(activity["top"], json!([["金鳟", 1]]));
    for event in [
        FishingEvent::Eat,
        FishingEvent::Escape,
        FishingEvent::Timeout,
        FishingEvent::RedPause,
        FishingEvent::Cast,
    ] {
        s.fishing_event(event).unwrap();
    }
    s.record(Catch {
        rarity: Rarity::Purple,
        is_gold: true,
        ..caught("黑带软棘鱼")
    })
    .unwrap();
    s.record(Catch::default()).unwrap();
    s.flush().unwrap();
    s.finish(SessionEnd::Completed, "体力耗尽").unwrap();
    s.finish(SessionEnd::Completed, "体力耗尽").unwrap();
    assert!(s.record(caught("金鳟")).is_err());
    let report = report(None);
    assert_eq!(report.counts(), (2, 3));
    assert_eq!(report.rare_names(FishingMetric::Radiant), vec![("金鳟", 1)]);
    assert_eq!(
        report.rare_names(FishingMetric::Purple),
        vec![("黑带软棘鱼", 1)]
    );
    assert!(matches!(report.stop(), Some(FishingStop::Stamina)));
    for metric in [
        FishingMetric::Gold,
        FishingMetric::GoldEdge,
        FishingMetric::New,
        FishingMetric::Timeouts,
        FishingMetric::Eats,
        FishingMetric::Escaped,
        FishingMetric::Unidentified,
    ] {
        assert_eq!(report.metric(metric), Some((1, 1)));
    }
    let result = build_fishing_stats_readonly_in_root(&root, key).unwrap();
    let doc = &result["stats"];
    let day = &doc["days"][&s.current.day];
    assert_eq!(day["sessions"].as_array().unwrap().len(), 1);
    assert_eq!(day["summary"]["by_mode"]["assist"]["completed"], 1);
    assert_eq!(day["fish"]["金鳟"], 1);
    assert_eq!(day["radiant_fish"]["金鳟"], 1);
    assert_eq!(doc["totals"]["fish"]["金鳟"]["radiant_count"], 1);
    assert_eq!(doc["totals"]["total_catches"], 3);
    assert_eq!(doc["totals"]["completed_sessions"], 1);
    assert_eq!(doc["totals"]["active_days"], 1);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn shared_harvest_ledger_preserves_simultaneous_kinds_and_owners() {
    let root = make_temp_root("harvesters");
    std::thread::scope(|scope| {
        for (kind, name) in [
            (CatchKind::Shore, "海星"),
            (CatchKind::Insect, "蝴蝶"),
            (CatchKind::Insect, "蝉"),
        ] {
            let root = &root;
            scope.spawn(move || {
                let mut s = begin(root, "CN:13", kind);
                assert!(s.id().starts_with(kind.scene()));
                s.record(Catch {
                    rarity: Rarity::Purple,
                    ..caught(name)
                })
                .unwrap();
                s.upgrade(name, true, false).unwrap();
                s.finish(SessionEnd::Stopped, "手动停止").unwrap();
            });
        }
    });
    let mut other = begin(&root, "default", CatchKind::Shore);
    other.record(caught("螃蟹")).unwrap();
    assert_eq!(
        journal(&other)["kinds"]["shore"]["totals"]["total_catches"],
        1
    );
    let doc = build_harvest_stats_response_in(&root, Some("CN:13".into())).unwrap();
    for (kind, total) in [("shore", 1), ("insect", 2)] {
        let summary = &doc["stats"]["kinds"][kind]["totals"];
        assert_eq!(summary["total_catches"], total);
        assert_eq!(summary["total_sessions"], total);
        assert_eq!(summary["total_radiant_catches"], total);
        assert_eq!(summary["total_purple_catches"], total);
        assert_eq!(summary["completed_sessions"], 0);
        assert!(summary["species"].get("螃蟹").is_none());
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn incompatible_files_are_never_reassigned_and_failed_writes_do_not_publish() {
    let root = make_temp_root("bad_journal");
    let mut s = begin(&root, "CN:14", CatchKind::Fishing);
    let file = Ledger::Fishing.path(&root, "CN:14").unwrap();
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    for corrupt in [
        json!({"schema_version":1,"account_key":"CN:15","days":{}}),
        json!({"schema_version":2,"days":{}}),
        json!({"schema_version":1,"scope":"harvest_stats","days":{}}),
        json!({"schema_version":1,"days":{},"totals":"unexpected"}),
    ] {
        fs::write(&file, corrupt.to_string()).unwrap();
        assert!(s.record(caught("草鱼")).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), corrupt.to_string());
        assert!(s.take_commits().is_empty());
        assert!(s.activity().is_none());
    }
    fs::write(&file, r#"{"schema_version":1,"days":{},"legacy":true}"#).unwrap();
    s.flush().unwrap();
    assert_eq!(journal(&s)["legacy"], true);
    assert_eq!(s.activity().unwrap()["catches"], 4);
    fs::write(&file, r#"{"schema_version":1,"days":{}}"#).unwrap();
    assert!(s.flush().is_err());
    assert_eq!(journal(&s)["days"], json!({}));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn split_activity_at_hours_and_game_day_reset_without_losing_catches() {
    let root = make_temp_root("game_day");
    let mut s = begin(&root, "default", CatchKind::Fishing);
    let now = "2026-01-09T04:59:30+08:00".parse::<Stamp>().unwrap();
    s.current = Segment::new(
        s.kind,
        "assist",
        json!({"maa_run_id":"day","maa_task_id":1}),
        now,
    );
    let tick = s.tick;
    let id = s.id().to_string();
    s.note(caught("草鱼"));
    s.persist(None, "").unwrap();
    s.advance_to(
        now + TimeDelta::seconds(3660),
        tick + Duration::from_secs(1830),
    )
    .unwrap();
    assert_ne!(s.id(), id);
    s.note(caught("金鳟"));
    s.persist(Some(SessionEnd::Completed), "").unwrap();
    let doc = journal(&s);
    let prev = &doc["days"]["2026-01-08"];
    assert_eq!(prev["sessions"][0]["status"], "completed");
    assert_eq!(prev["hourly"]["04"], json!({"catches":1,"active_secs":15}));
    assert_eq!(
        prev["hourly"]["05"],
        json!({"catches":0,"active_secs":1800})
    );
    assert_eq!(
        doc["days"]["2026-01-09"]["hourly"]["06"],
        json!({"catches":1,"active_secs":15})
    );
    assert_eq!(doc["totals"]["total_duration_secs"], 1830);
    assert_eq!(doc["totals"]["total_catches"], 2);
    assert_eq!(doc["totals"]["active_days"], 2);
    assert_eq!(s.take_commits()[1]["data"]["reason"], "rollover");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn running_rates_and_duration_limits_follow_latest_committed_snapshot() {
    let root = make_temp_root("rate");
    let mut s = begin(&root, "default", CatchKind::Fishing);
    for _ in 0..3 {
        s.note(caught("草鱼"));
    }
    let t = s.current.last;
    let tick = s.tick;
    s.advance_to(t, tick + Duration::from_secs(180)).unwrap();
    s.persist(None, "").unwrap();
    assert_eq!(journal(&s)["totals"]["best_catches_per_hour"], 60.0);
    s.advance_to(t, tick + Duration::from_secs(300)).unwrap();
    s.persist(Some(SessionEnd::Completed), "已达到 5 分钟")
        .unwrap();
    assert_eq!(journal(&s)["totals"]["best_catches_per_hour"], 36.0);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let report = runtime
        .block_on(fishing_report_stats(&root, "fixture", &[17], None))
        .unwrap();
    assert!(matches!(report.stop(),Some(FishingStop::TimeLimit{minutes}) if minutes.get()==5));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn day_selection_uses_six_in_the_configured_server_timezone() {
    let root = make_temp_root("catch_day");
    let now = "2026-12-25T22:00:00Z".parse().unwrap();
    assert_eq!(catch_day(&root, now).unwrap(), "2026-12-26");
    assert_eq!(
        catch_day(&root, now - TimeDelta::seconds(1)).unwrap(),
        "2026-12-25"
    );
    fs::create_dir_all(root.join("config")).unwrap();
    for settings in [
        json!({"gameServer":"eu"}),
        json!({"aggregatorSource":"gameta_us"}),
    ] {
        fs::write(
            root.join("config/mxu-MaaPetit.json"),
            json!({"settings":settings}).to_string(),
        )
        .unwrap();
        assert_eq!(catch_day(&root, now).unwrap(), "2026-12-25");
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn fills_missing_legacy_summaries_without_erasing_archived_counts() {
    let root = make_temp_root("legacy_stats");
    let mut s = begin(&root, "default", CatchKind::Fishing);
    let path = s.kind.store().path(&root, &s.owner).unwrap();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let day = s.current.day.clone();
    let old = json!({"session_id":"legacy","catches":2,"fish":{"草鱼":2},
        "hourly":{"08":{"active_secs":18,"catches":2}},"unknown":"preserved"});
    let partial = json!({
        "schema_version":1,"scope":"fishing_stats","account_key":"default",
        "totals":{"total_catches":11,"fish":{"草鱼":{"count":11}}},
        "days":{&day:{"sessions":[old]}}
    });
    fs::write(path, partial.to_string()).unwrap();
    s.note(caught("草鱼"));
    s.persist(None, "").unwrap();
    s.persist(Some(SessionEnd::Completed), "").unwrap();
    let saved = journal(&s);
    assert_eq!(saved["totals"]["total_catches"], 12);
    assert_eq!(saved["totals"]["fish"]["草鱼"]["count"], 12);
    assert_eq!(saved["totals"]["total_sessions"], 2);
    assert_eq!(saved["days"][&day]["sessions"][0], old);
    assert_eq!(saved["days"][&day]["fish"]["草鱼"], 3);
    assert_eq!(saved["days"][&day]["summary"]["catches"], 3);
    assert_eq!(saved["days"][&day]["summary"]["completed_sessions"], 2);
    assert_eq!(
        saved["days"][&day]["summary"]["by_mode"]["spot"]["catches"],
        2
    );
    fs::remove_dir_all(root).unwrap();
}

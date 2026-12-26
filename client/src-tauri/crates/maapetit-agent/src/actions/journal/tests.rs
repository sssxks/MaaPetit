use super::*;
use maapetit_account::Catch;
use serde_json::{json, Value};

fn encode(session: &mut CatchSession) -> String {
    let mut bytes = Vec::new();
    write_commits(
        &mut bytes,
        session.take_commits(),
        b"test-run-only",
        session.account_key(),
    );
    String::from_utf8(bytes).unwrap()
}

#[test]
fn protocol_matches_host_fixture_and_legacy_hosts_stay_quiet() {
    let expected: Value = serde_json::from_str(include_str!(
        "../../../../../../../tests/fixtures/harvest_commit.json"
    ))
    .unwrap();
    let mut commit = expected.clone();
    commit["data"]
        .as_object_mut()
        .unwrap()
        .remove("account_ref");
    let mut bytes = Vec::new();
    write_commits(&mut bytes, vec![commit.clone()], b"", "default");
    assert!(bytes.is_empty());
    write_commits(&mut bytes, vec![commit], b"test-run-only", "default");
    let output = String::from_utf8(bytes).unwrap();
    let raw = output.trim_end().strip_prefix(PREFIX).unwrap();
    assert_eq!(serde_json::from_str::<Value>(raw).unwrap(), expected);
}

#[test]
fn durable_revisions_emit_anonymous_host_receipts() {
    let root = tempfile::tempdir().unwrap();
    let key = "CN:100000003";
    for (kind, scene, name) in [
        (CatchKind::Fishing, "fish", "草鱼"),
        (CatchKind::Shore, "shore", "草莓蟹"),
        (CatchKind::Insect, "insect", "独角仙"),
    ] {
        let mut session =
            CatchSession::start(root.path(), key, kind, "assist", "private-run", 17).unwrap();
        session
            .record(Catch {
                name: Some(name.into()),
                ..Catch::default()
            })
            .unwrap();
        session.flush().unwrap();
        session.upgrade(name, true, true).unwrap();
        session.finish(SessionEnd::Stopped, "private-stop").unwrap();
        let output = encode(&mut session);
        for hidden in [
            "100000003",
            "account_key",
            "private-run",
            "private-stop",
            name,
        ] {
            assert!(!output.contains(hidden));
        }
        assert!(encode(&mut session).is_empty());
        let mut seen = Vec::new();
        for (index, line) in output.lines().enumerate() {
            let raw = line.strip_prefix(PREFIX).unwrap();
            assert!(raw.len() <= 2048);
            let envelope: Value = serde_json::from_str(raw).unwrap();
            let data = &envelope["data"];
            assert_eq!(data["scene"], scene);
            assert_eq!(data["stats"]["catches"], 1);
            assert_eq!(data["revision"], index + 1);
            assert_eq!(data["session_id"], session.id());
            assert_eq!(data["account_ref"], json!(reference(b"test-run-only", key)));
            assert_eq!(data["stats"]["radiant_catches"], u64::from(index >= 2));
            assert_eq!(data["stats"]["new_catches"], u64::from(index >= 2));
            seen.push(data["reason"].as_str().unwrap().to_owned());
        }
        assert_eq!(seen, ["catch", "progress", "upgrade", "finish"]);
        // Replayable with the host's island-replay feature via --nocapture.
        print!("{output}");
    }
}

fn reading(raw: Option<&str>) -> account::Reading {
    account::Reading {
        multi: true,
        raw: raw.map(str::to_owned),
    }
}
fn fish(name: &str, upgrade: bool) -> Event {
    Event {
        kind: CatchKind::Fishing,
        catch: Catch {
            name: Some(name.into()),
            radiant: upgrade,
            ..Catch::default()
        },
        upgrade,
    }
}
fn stored(root: &std::path::Path, uid: &str) -> Value {
    let path = root
        .join("config/fishing_stats")
        .join(format!("{uid}.json"));
    let doc: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    doc["days"].as_object().unwrap().values().next().unwrap()["sessions"][0].clone()
}

#[test]
fn switch_closes_the_old_owner_and_rejects_ambiguous_dialogue() {
    let root = tempfile::tempdir().unwrap();
    let mut ledger = Ledger::open(root.path().into(), "assist", 17);
    let a = Some("CN:100000001");
    let b = Some("CN:100000002");
    ledger.select(reading(a)).unwrap();
    ledger.record(fish("草鱼", false)).unwrap();
    let old = ledger.sessions[&CatchKind::Fishing].id().to_owned();
    for raw in [None, Some("CN:100000"), b, a, b] {
        ledger.select(reading(raw)).unwrap();
        assert_eq!(ledger.sessions[&CatchKind::Fishing].id(), old);
    }
    ledger.record(fish("草鱼", true)).unwrap();
    ledger.select(reading(b)).unwrap();
    assert!(ledger.sessions.is_empty());
    ledger.record(fish("草鱼", true)).unwrap();
    assert!(ledger.sessions.is_empty());
    ledger.record(fish("草鱼", false)).unwrap();
    ledger.record(fish("草鱼", true)).unwrap();
    ledger.record(fish("虹鳟", false)).unwrap();
    ledger.record(fish("虹鳟", true)).unwrap();
    ledger
        .select(account::Reading {
            multi: false,
            raw: b.map(str::to_owned),
        })
        .unwrap();
    assert!(ledger.sessions.is_empty());
    ledger.record(fish("草鱼", false)).unwrap();
    ledger.close(SessionEnd::Stopped, "fixture").unwrap();
    let first = stored(root.path(), "CN/100000001");
    let second = stored(root.path(), "CN/100000002");
    assert_eq!(first["session_id"], old);
    assert_eq!(first["status"], "completed");
    assert_eq!(first["catches"], 1);
    assert_eq!(first["radiant_catches"], 0);
    assert_eq!(second["catches"], 2);
    assert_eq!(second["radiant_catches"], 1);
    assert_eq!(second["last_catch"]["name"], "虹鳟");
    assert_eq!(stored(root.path(), "default")["catches"], 1);
}

#[test]
fn unknown_initial_owner_uses_default_then_requires_confirmation() {
    let root = tempfile::tempdir().unwrap();
    let existing = root.path().join("config/harvest_stats/CN");
    std::fs::create_dir_all(&existing).unwrap();
    std::fs::write(existing.join("100000001.json"), "{}").unwrap();
    let mut account = account::Account::default();
    for key in [
        None,
        Some("CN:100000"),
        Some("CN:1000000010"),
        Some("CN:100000002"),
    ] {
        assert!(!account.update(root.path(), true, key.map(str::to_owned)));
        assert_eq!(account.key(), "default");
    }
    assert!(account.update(root.path(), true, Some("CN:100000002".into())));
    assert_eq!(account.key(), "CN:100000002");
    assert!(!account.update(root.path(), true, None));
    assert_eq!(account.key(), "CN:100000002");
    assert!(account.update(root.path(), false, None));
    assert_eq!(account.key(), "default");
    assert!(account.update(root.path(), true, Some("CN:100000001".into())));
    assert_eq!(account.key(), "CN:100000001");
}

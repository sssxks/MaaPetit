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

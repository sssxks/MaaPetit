#![cfg(windows)]

use serde::Deserialize;
use std::{env, fs, process::Command};

#[test]
fn pretask_rejects_invalid_timeout_before_loading_or_starting_anything(
) -> Result<(), Box<dyn std::error::Error>> {
    #[derive(Deserialize)]
    struct Report {
        success: bool,
        reason: String,
    }
    let dir = tempfile::tempdir()?;
    let command = env::var_os("MAAPETIT_TEST_AGENT")
        .unwrap_or_else(|| env!("CARGO_BIN_EXE_maapetit-agent").into());
    let result = Command::new(command)
        .args(["-m","maapetit.agent.start_game",r#"{"StartGameProgram":{"path":"D:/Test Folder/launcher.exe"},"StartGameTimeout":{"seconds":"29"}}"#])
        .current_dir(dir.path())
        .env("MAAPETIT_DATA_DIR",dir.path())
        .env("MAAFW_BINARY_PATH",dir.path().join("absent"))
        .output()?;
    assert_eq!(result.status.code(), Some(1));
    let report = fs::read_dir(dir.path().join("logs/startup"))?
        .next()
        .ok_or("missing report")??;
    let status: Report = serde_json::from_slice(&fs::read(report.path())?)?;
    assert!(!status.success);
    assert!(status.reason.contains("30至900"));
    Ok(())
}

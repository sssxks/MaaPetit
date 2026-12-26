use maa_framework::{
    agent_client::AgentClient, controller::Controller, custom_controller::CustomControllerCallback,
    resource::Resource, tasker::Tasker,
};
use std::{
    env, fs,
    path::PathBuf,
    process::{Child, Command},
    time::{Duration, Instant},
};

struct Screen;
impl CustomControllerCallback for Screen {
    fn connect(&self) -> bool {
        true
    }

    fn request_uuid(&self) -> Option<String> {
        Some("test".into())
    }

    fn screencap(&self) -> Option<Vec<u8>> {
        Some(include_bytes!("../../../icons/icon.png").to_vec())
    }
}

struct Server(Child);

impl Server {
    fn wait_until(
        &mut self,
        check: impl Fn(&mut Child) -> std::io::Result<bool>,
    ) -> std::io::Result<()> {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !check(&mut self.0)? {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for agent (status {:?})",
                self.0.try_wait()?
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(())
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
#[ignore = "set MAAFW_BINARY_PATH to the directory containing MaaFramework and MaaAgentServer"]
fn runs_desktop_actions() -> Result<(), Box<dyn std::error::Error>> {
    let sdk = PathBuf::from(env::var_os("MAAFW_BINARY_PATH").ok_or("missing MAAFW_BINARY_PATH")?);
    let data = tempfile::tempdir()?;
    #[cfg(windows)]
    winsafe::SetDllDirectory(Some(&sdk.to_string_lossy())).unwrap();
    maa_framework::load_library(&sdk.join(format!(
        "{}MaaFramework{}",
        env::consts::DLL_PREFIX,
        env::consts::DLL_SUFFIX
    )))?;
    maa_framework::configure_logging(&data.path().to_string_lossy())?;
    eprintln!("MaaFramework {}", maa_framework::maa_version());

    let resource = Resource::new()?;
    let mut client = AgentClient::new(None)?;
    client.bind(resource.clone())?;
    client.set_timeout(5000)?;
    let output = data.path().join("stdout.log");
    let agent = env::var_os("MAAPETIT_TEST_AGENT")
        .unwrap_or_else(|| env!("CARGO_BIN_EXE_maapetit-agent").into());
    eprintln!("Testing {}", PathBuf::from(&agent).display());
    let mut process = Server(
        Command::new(agent)
            .arg(
                client
                    .identifier()
                    .ok_or("missing MaaFramework identifier")?,
            )
            .env("MAAPETIT_DATA_DIR", data.path())
            .env("MAAPETIT_NOTIFY_READY", "1")
            .stdout(fs::File::create(&output)?)
            .spawn()?,
    );
    process.wait_until(|child| {
        assert_eq!(
            child.try_wait()?,
            None,
            "agent exited before announcing readiness"
        );
        Ok(fs::read_to_string(&output)?
            .lines()
            .any(|line| line == "MAAPETIT_AGENT_READY"))
    })?;
    client.connect()?;
    assert!(client
        .custom_action_list()?
        .iter()
        .any(|name| name == "LogMessageAction"));

    for file in ["common.json", "custom_movement.json"] {
        let pipeline = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../resource/pipeline")
            .join(file);
        assert!(resource
            .post_pipeline(&pipeline.to_string_lossy())?
            .wait()
            .succeeded());
    }
    let controller = Controller::new_custom(Screen)?;
    assert!(controller.wait(controller.post_connection()?).succeeded());
    let tasker = Tasker::new()?;
    tasker.bind_resource(&resource)?;
    tasker.bind_controller(&controller)?;
    assert!(tasker
        .post_task("MaaPetit_Daily_Message", "{}")?
        .wait()
        .succeeded());
    let wait =
        r#"{"MaaPetit_CustomMovement":{"custom_action_param":{"movements":[["wait",0.01]]}}}"#;
    assert!(tasker
        .post_task("MaaPetit_CustomMovement", wait)?
        .wait()
        .succeeded());
    let invalid =
        r#"{"MaaPetit_CustomMovement":{"custom_action_param":{"movements":[["wait",31]]}}}"#;
    assert!(tasker
        .post_task("MaaPetit_CustomMovement", invalid)?
        .wait()
        .failed());
    #[cfg(windows)]
    assert!(tasker
        .post_task("MaaPetit_CloseGame", "{}")?
        .wait()
        .failed());
    client.disconnect()?;
    process.wait_until(|child| Ok(child.try_wait()?.is_some()))?;
    assert!(process.0.wait()?.success());
    let log = fs::read_dir(data.path().join("debug/messages"))?
        .next()
        .unwrap()?;
    let contents = fs::read_to_string(log.path())?;
    assert!(contents.contains("MaaPetit ready"));
    assert!(contents.contains("MaaPetit_Daily_Message"));
    Ok(())
}

//! Offline MaaFramework OCR tests share a process-global DLL and log directory.
use maa_framework::{
    controller::Controller, custom_controller::CustomControllerCallback, resource::Resource,
    tasker::Tasker,
};
use std::{
    env,
    error::Error,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

pub fn resources() -> PathBuf {
    env::var_os("MAAPETIT_TEST_RESOURCE").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../resource"),
        PathBuf::from,
    )
}

struct Offline;
impl CustomControllerCallback for Offline {
    fn connect(&self) -> bool {
        true
    }
    fn request_uuid(&self) -> Option<String> {
        Some("test".into())
    }
}

/// Set up the agent's packaged DLL search path before opening any model.
/// The ONNX runtime imports sibling libraries from the same SDK directory.
pub fn load_runtime() -> Result<(), String> {
    static DLL: OnceLock<Result<(), String>> = OnceLock::new();
    DLL.get_or_init(|| crate::load_library("MaaFramework").map_err(|e| e.to_string()))
        .clone()
}

pub fn with_tasker(
    replay: impl FnOnce(&Tasker) -> Result<(), Box<dyn Error>>,
) -> Result<(), Box<dyn Error>> {
    static LOGGING: Mutex<()> = Mutex::new(());
    load_runtime()?;
    // Keep the log destination alive until the last tasker handle is dropped.
    let _guard = LOGGING.lock().unwrap_or_else(|e| e.into_inner());
    let data = tempfile::tempdir()?;
    maa_framework::configure_logging(&data.path().to_string_lossy())?;
    let resource = Resource::new()?;
    resource.use_cpu()?;
    assert!(resource
        .post_bundle(&resources().to_string_lossy())?
        .wait()
        .succeeded());
    let controller = Controller::new_custom(Offline)?;
    assert!(controller.wait(controller.post_connection()?).succeeded());
    let tasker = Tasker::new()?;
    tasker.bind(&resource, &controller)?;
    replay(&tasker)
}

mod actions;

use maa_framework::{agent_server::AgentServer, custom::FnAction};
use std::{
    env,
    error::Error,
    fs,
    io::{self, Write},
    path::PathBuf,
};

fn data_dir() -> PathBuf {
    env::var_os("MAAPETIT_DATA_DIR")
        .filter(|dir| !dir.is_empty())
        .map_or_else(|| PathBuf::from("."), PathBuf::from)
}

fn load_server() -> Result<(), Box<dyn Error>> {
    let dir = match env::var_os("MAAFW_BINARY_PATH").filter(|dir| !dir.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => env::current_exe()?.with_file_name("maafw"),
    };
    let library = dir.join(format!(
        "{}MaaAgentServer{}",
        env::consts::DLL_PREFIX,
        env::consts::DLL_SUFFIX
    ));
    #[cfg(windows)]
    winsafe::SetDllDirectory(Some(&dir.to_string_lossy()))
        .map_err(|error| format!("SetDllDirectory({}): {error}", dir.display()))?;
    maa_framework::load_library(&library)
        .map_err(|error| format!("Failed to load {}: {error}", library.display()))?;

    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args().skip(1);
    let socket = args
        .next()
        .filter(|id| !id.is_empty() && args.next().is_none())
        .ok_or("Usage: maapetit-agent <socket_id> | --list-actions")?;
    load_server()?;
    let list = socket == "--list-actions";
    if !list {
        let logs = data_dir().join("debug/agent");
        fs::create_dir_all(&logs)?;
        maa_framework::configure_logging(&logs.to_string_lossy())?;
    }
    for &(name, action) in actions::ACTIONS {
        AgentServer::register_custom_action(name, Box::new(FnAction::new(action)))?;
        if list {
            println!("{name}");
        }
    }
    if list {
        return Ok(());
    }
    actions::register_recognition()?;
    AgentServer::start_up(&socket)?;
    if env::var_os("MAAPETIT_NOTIFY_READY").as_deref() == Some("1".as_ref()) {
        let mut stdout = io::stdout().lock();
        if let Err(error) = writeln!(stdout, "MAAPETIT_AGENT_READY").and_then(|_| stdout.flush()) {
            AgentServer::shut_down();
            return Err(error.into());
        }
    }
    AgentServer::join();
    AgentServer::shut_down();
    Ok(())
}

use anyhow::{Context, Result, ensure};

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    ensure!(
        args.next().is_some_and(|arg| arg == "inspect") && args.len() > 0,
        "usage: petitc inspect MODEL.onnx ..."
    );
    for path in args {
        let path = std::path::PathBuf::from(path);
        let blob = std::fs::read(&path).with_context(|| path.display().to_string())?;
        let info = petit_infer::inspect(&blob).with_context(|| path.display().to_string())?;
        println!("{}\n{info}", path.display());
    }
    Ok(())
}

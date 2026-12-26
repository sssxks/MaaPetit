use anyhow::{Context, Result, bail};
use std::path::PathBuf;

fn main() -> Result<()> {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    match args.as_slice() {
        [cmd, inputs @ ..] if cmd.as_os_str() == "inspect" && !inputs.is_empty() => {
            for path in inputs {
                let blob = std::fs::read(path).with_context(|| path.display().to_string())?;
                let info =
                    petit_infer::inspect(&blob).with_context(|| path.display().to_string())?;
                println!("{}\n{info}", path.display());
            }
        }
        [cmd, input, out] if cmd.as_os_str() == "build" => {
            let bytes = std::fs::read(input)?;
            let model = petit_infer::compile(&bytes)?;
            println!(
                "{:?} -> {:?}, {} steps, arena {} / {} bytes",
                model.input_shape(),
                model.output_shape(),
                model.steps(),
                model.arena_bytes(),
                model.unshared_bytes()
            );
            let artifact = model.encode()?;
            petit_infer::Model::load(&artifact)?;
            std::fs::write(out, artifact)?;
        }
        _ => bail!("usage: petitc inspect MODEL.onnx ... | petitc build MODEL.onnx OUTPUT.petit"),
    }
    Ok(())
}

//! Offline compiler. The calibration reader takes consecutive NCHW float32
//! input tensors, matching the ONNX input exactly.
use anyhow::{Context, Result, bail};
use petit_infer::{Calibrator, Model};
use std::io::Read;
use std::path::{Path, PathBuf};

fn quantize(mut c: Calibrator, file: &Path) -> Result<Model> {
    let mut data: Box<dyn Read> = if file == Path::new("-") {
        Box::new(std::io::stdin().lock())
    } else {
        Box::new(std::fs::File::open(file).with_context(|| file.display().to_string())?)
    };
    if c.model().is_text_line() {
        let mut width = [0; 4];
        let mut frame = Vec::<f32>::new();
        while data.read(&mut width[..1])? != 0 {
            data.read_exact(&mut width[1..])
                .context("truncated crop width")?;
            c.set_text_width(u32::from_le_bytes(width) as usize)?;
            frame.resize(c.model().input_shape().iter().product(), 0.);
            data.read_exact(bytemuck::cast_slice_mut(&mut frame))
                .context("truncated line image")?;
            c.observe(&frame)?;
        }
        println!("{} text crops", c.samples());
        return c.finish();
    }
    let mut frame = vec![0f32; c.model().input_shape().iter().product()];
    let bytes = bytemuck::cast_slice_mut(&mut frame);
    while data.read(&mut bytes[..1])? != 0 {
        data.read_exact(&mut bytes[1..])
            .context("truncated calibration frame")?;
        c.observe(bytemuck::cast_slice(bytes))?;
    }
    println!("{} calibration frames", c.samples());
    c.finish()
}

fn main() -> Result<()> {
    let mut args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let cmd = args
        .first()
        .and_then(|p| p.to_str())
        .unwrap_or("")
        .to_owned();
    let fused_resize = !matches!(cmd.as_str(), "inspect" | "nnapi")
        && args
            .last()
            .is_some_and(|s| s.as_os_str() == "--fused-resize");
    if fused_resize {
        args.pop();
    }
    let (mut model, out) = match (cmd.as_str(), args.as_slice()) {
        ("inspect", [_, inputs @ ..]) if !inputs.is_empty() => {
            for path in inputs {
                let blob = std::fs::read(path).with_context(|| path.display().to_string())?;
                let info =
                    petit_infer::inspect(&blob).with_context(|| path.display().to_string())?;
                println!("{}\n{info}", path.display());
            }
            return Ok(());
        }
        ("nnapi", [_, input, out]) => {
            let plan = petit_infer::compile_nnapi(&std::fs::read(input)?)?;
            std::fs::write(out, plan)?;
            return Ok(());
        }
        ("build", [_, input, out]) => (petit_infer::compile(&std::fs::read(input)?)?, out),
        ("quantize", [_, input, data, out]) => (
            quantize(Calibrator::new(&std::fs::read(input)?)?, data)?,
            out,
        ),
        ("quantize-rec", [_, input, data, out]) => (
            quantize(Calibrator::recognizer(&std::fs::read(input)?)?, data)?,
            out,
        ),
        ("quantize-search", [_, input, data, out]) => (
            quantize(Calibrator::fish_search(&std::fs::read(input)?)?, data)?,
            out,
        ),
        _ => bail!(
            "usage: petitc inspect MODEL.onnx ... | petitc nnapi MODEL.onnx OUTPUT.nn | petitc build MODEL.onnx OUTPUT.petit [--fused-resize] | petitc quantize[-search|-rec] MODEL.onnx <CALIBRATION.f32|-> OUTPUT.petit [--fused-resize]"
        ),
    };
    if fused_resize {
        model = model.with_fused_resize();
    }
    println!(
        "{:?} -> {:?}, {} steps, arena {} / {} bytes",
        model.input_shape(),
        model.output_shape(),
        model.steps(),
        model.arena_bytes(),
        model.unshared_bytes()
    );
    let artifact = model.encode()?;
    Model::load(&artifact)?;
    std::fs::write(out, artifact)?;
    Ok(())
}

use anyhow::{Context, Result};
use petit_infer::Calibrator;
use std::io::{self, Read, Write};

fn main() -> Result<()> {
    let path = std::env::args_os().nth(1).context("expected model")?;
    let data = std::fs::read(path)?;
    let mut c = if std::env::args_os().nth(2).is_some_and(|s| s == "--search") {
        Calibrator::fish_search(&data)?
    } else {
        Calibrator::new(&data)?
    };
    let mut frame = vec![0f32; c.model().input_shape().iter().product()];
    let mut stdin = io::stdin().lock();
    let mut stdout = io::stdout().lock();
    let bytes = bytemuck::cast_slice_mut(&mut frame);
    while stdin.read(&mut bytes[..1])? != 0 {
        stdin.read_exact(&mut bytes[1..])?;
        let out = c.observe(bytemuck::cast_slice(bytes))?;
        stdout.write_all(bytemuck::cast_slice(out))?;
        stdout.flush()?;
    }
    Ok(())
}

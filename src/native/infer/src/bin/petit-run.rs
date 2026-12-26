//! Host and Android validation harness. Raw little-endian f32 frames on stdin and stdout.
use anyhow::{Context, Result, ensure};
use petit_infer::{Model, Session};
use std::io::{self, Read, Write};
use std::path::Path;
use std::time::Instant;

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    ensure!(
        !args.is_empty() && args.len() <= 2,
        "usage: petit-run MODEL.petit [TRACE_DIRECTORY] < frames.f32 > predictions.f32"
    );
    let cpu = if std::env::var_os("PETIT_SCALAR").is_some() {
        petit_infer::Cpu::portable()
    } else if let Ok(name) = std::env::var("PETIT_KERNEL") {
        petit_infer::Cpu::available()
            .find(|k| k.name() == name)
            .context("requested kernel is unavailable")?
    } else {
        petit_infer::Cpu::detect()
    };
    let threads = std::env::var("PETIT_THREADS").map_or(Ok(1), |s| s.parse::<usize>())?;
    eprintln!("kernel: {}, threads: {threads}", cpu.name());
    let mut session = Session::parallel(Model::load(&std::fs::read(&args[0])?)?, cpu, threads)?;
    let mut stdin = io::stdin().lock();
    let mut stdout = io::stdout().lock();
    let mut count = 0;
    let mut times = vec![];
    loop {
        let mut prefix = [0; 4];
        if stdin.read(&mut prefix[..1])? == 0 {
            break;
        }
        stdin
            .read_exact(&mut prefix[1..])
            .context("short frame header")?;
        let line = session.model().is_text_line();
        if line {
            session.set_text_width(u32::from_le_bytes(prefix) as usize)?;
        }
        let mut bytes = bytemuck::cast_slice_mut(session.input_mut());
        if !line {
            bytes[..4].copy_from_slice(&prefix);
            bytes = &mut bytes[4..];
        }
        stdin.read_exact(bytes).context("short frame")?;
        let now = Instant::now();
        let output = if count == 0
            && let Some(dir) = args.get(1)
        {
            let path = Path::new(dir);
            std::fs::create_dir_all(path)?;
            let mut report = std::fs::File::create(path.join("trace.tsv"))?;
            let mut id = 0;
            let mut status = Ok(());
            let output = session.trace(|obs| {
                if status.is_err() {
                    return;
                }
                status = std::fs::write(path.join(format!("{id}.bin")), obs.bytes).and_then(|()| {
                    writeln!(
                        report,
                        "{id}\t{}\t{}\t{}\t{:?}",
                        obs.name,
                        obs.operation,
                        obs.elapsed.as_nanos(),
                        obs.dims
                    )
                });
                id += 1;
            });
            status?;
            output
        } else {
            session.run()
        };
        times.push(now.elapsed().as_micros());
        stdout.write_all(bytemuck::cast_slice(output))?;
        // A replay client may wait for this prediction before sending another frame.
        stdout.flush()?;
        count += 1;
    }
    ensure!(count > 0, "expected one or more f32 frames");
    times.sort_unstable();
    eprintln!(
        "{count} frames, p50={} us, p95={} us",
        times[count / 2],
        times[count * 95 / 100]
    );
    Ok(())
}

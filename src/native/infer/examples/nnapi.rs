//! Set PETIT_DEVICE to an exact NNAPI driver name to disable automatic selection.
//! Android standalone benchmark. Pass a planar f32 frame or concatenated validation frames.
#[cfg(target_os = "android")]
fn main() -> anyhow::Result<()> {
    use std::{fs, io::Write, time::Instant};
    let args: Vec<_> = std::env::args().collect();
    anyhow::ensure!(
        args.len() == 5 || (args.len() == 6 && args[5] == "--strict"),
        "nnapi MODEL FRAMES.f32 RUNS OUTPUT.f32 [--strict]"
    );
    let runs: usize = args[3].parse()?;
    let frames = fs::read(&args[2])?;
    let model = fs::read(&args[1])?;
    let device = std::env::var("PETIT_DEVICE").ok();
    let load = || {
        petit_infer::Accelerator::load_on(
            &model,
            [1, 3, 192, 320],
            args.len() == 5,
            device.as_deref(),
        )
    };
    // Exercise teardown with the process and its binder workers still alive.
    let cycles = std::env::var("PETIT_REOPEN").map_or(Ok(0), |v| v.parse::<usize>())?;
    for _ in 0..cycles {
        let mut probe = load()?;
        let input = bytemuck::cast_slice_mut(probe.input_mut());
        input.copy_from_slice(
            frames
                .get(..input.len())
                .ok_or_else(|| anyhow::anyhow!("incomplete frame"))?,
        );
        probe.run()?;
    }
    if cycles > 0 {
        eprintln!("reopened {cycles} times");
    }
    let start = Instant::now();
    let mut session = load()?;
    let bytes = session.input_mut().len() * 4;
    let n = frames.len() / bytes;
    anyhow::ensure!(n > 0 && frames.len() % bytes == 0 && runs >= n);
    eprintln!("load {:?}", start.elapsed());
    let mut out = fs::File::create(&args[4])?;
    let mut times = Vec::new();
    for i in 0..runs + 8 {
        let base = i.saturating_sub(8) % n * bytes;
        bytemuck::cast_slice_mut(session.input_mut()).copy_from_slice(&frames[base..base + bytes]);
        let t = Instant::now();
        let logits = session.run()?;
        if i >= 8 {
            times.push(t.elapsed());
        }
        if (8..8 + n).contains(&i) {
            out.write_all(bytemuck::cast_slice(logits))?;
        }
    }
    times.sort_unstable();
    eprintln!("p50={:?} p95={:?}", times[runs / 2], times[runs * 95 / 100]);
    Ok(())
}

#[cfg(not(target_os = "android"))]
fn main() {
    eprintln!("requires Android");
}

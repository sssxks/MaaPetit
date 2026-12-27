//! Set PETIT_DEVICE to an exact NNAPI driver name to disable automatic selection.
//! Set PETIT_DETECTOR=1 for a calibrated detector. Planar input conversion
//! is outside the timer; the shared CPU decoder is included.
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
    let detector = std::env::var_os("PETIT_DETECTOR").is_some();
    use petit_infer::{AcceleratedDetector, Accelerator, Model};
    enum Workload {
        Mask(Accelerator),
        Detector(Box<AcceleratedDetector>),
    }
    impl Workload {
        fn bytes(&mut self) -> usize {
            match self {
                Self::Mask(m) => size_of_val(m.input_mut()),
                Self::Detector(d) => 4 * d.input_mut().len(),
            }
        }
        fn write(&mut self, frame: &[u8]) {
            match self {
                Self::Mask(m) => bytemuck::cast_slice_mut(m.input_mut()).copy_from_slice(frame),
                Self::Detector(d) => {
                    let dst = d.input_mut();
                    let plane = dst.len() / 3;
                    for (i, pixel) in dst.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                        for (c, x) in pixel.iter_mut().enumerate() {
                            let base = 4 * (c * plane + i);
                            let v = f32::from_le_bytes(frame[base..base + 4].try_into().unwrap());
                            *x = (v * 255.).round_ties_even() as u8;
                        }
                    }
                }
            }
        }
        fn run(&mut self) -> anyhow::Result<&[f32]> {
            match self {
                Self::Mask(m) => m.run(),
                Self::Detector(d) => d.run(),
            }
        }
    }
    let load = || -> anyhow::Result<Workload> {
        let relaxed = args.len() == 5;
        if detector {
            let model = Model::load(&model)?;
            anyhow::ensure!(matches!(model.input_shape(), [1, 3, _, _]));
            return Ok(Workload::Detector(Box::new(AcceleratedDetector::load_on(
                model,
                1,
                relaxed,
                device.as_deref(),
            )?)));
        }
        Ok(Workload::Mask(Accelerator::load_on(
            &model,
            [1, 3, 192, 320],
            relaxed,
            device.as_deref(),
        )?))
    };
    // Exercise teardown with the process and its binder workers still alive.
    let cycles = std::env::var("PETIT_REOPEN").map_or(Ok(0), |v| v.parse::<usize>())?;
    for _ in 0..cycles {
        let mut probe = load()?;
        let bytes = probe.bytes();
        probe.write(
            frames
                .get(..bytes)
                .ok_or_else(|| anyhow::anyhow!("incomplete frame"))?,
        );
        probe.run()?;
    }
    if cycles > 0 {
        eprintln!("reopened {cycles} times");
    }
    let start = Instant::now();
    let mut session = load()?;
    let bytes = session.bytes();
    let n = frames.len() / bytes;
    anyhow::ensure!(n > 0 && frames.len() % bytes == 0 && runs >= n);
    eprintln!("load {:?}", start.elapsed());
    let mut out = fs::File::create(&args[4])?;
    let mut times = Vec::new();
    for i in 0..runs + 8 {
        let base = i.saturating_sub(8) % n * bytes;
        session.write(&frames[base..base + bytes]);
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

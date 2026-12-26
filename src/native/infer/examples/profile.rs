//! Compare warmed inference separately from per-node tracing on one saved frame.
use anyhow::{Result, ensure};
use petit_infer::{Cpu, Model, Session};
use std::{collections::BTreeMap, hint::black_box, time::Instant};

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Counting;
static ALLOCS: AtomicUsize = AtomicUsize::new(0);

#[global_allocator]
static ALLOCATOR: Counting = Counting;

// SAFETY: every allocation and its corresponding deallocation are passed
// unchanged to System. The counter does not allocate.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        unsafe { System.dealloc(p, layout) }
    }
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    ensure!(
        args.len() == 4,
        "usage: profile MODEL.petit FRAME.f32 THREADS RUNS"
    );
    let model = Model::load(&std::fs::read(&args[0])?)?;
    let threads = args[2].parse::<usize>()?;
    let runs = args[3].parse::<usize>()?;
    ensure!((1..=10000).contains(&runs), "runs must be 1..=10000");
    let cpu = if let Ok(name) = std::env::var("PETIT_KERNEL") {
        Cpu::available()
            .find(|k| k.name() == name)
            .ok_or_else(|| anyhow::anyhow!("requested kernel is unavailable"))?
    } else {
        Cpu::detect()
    };
    let mut session = Session::parallel(model, cpu, threads)?;
    let data = std::fs::read(&args[1])?;
    ensure!(
        std::mem::size_of_val(session.input_mut()) == data.len(),
        "wrong frame size"
    );
    let mut times = Vec::with_capacity(runs);
    for i in 0..runs + 8 {
        bytemuck::cast_slice_mut(session.input_mut()).copy_from_slice(&data);
        if i == 8 {
            ALLOCS.store(0, Ordering::Relaxed);
        }
        let t = Instant::now();
        black_box(session.run());
        if i >= 8 {
            times.push(t.elapsed().as_nanos());
        }
    }
    let allocations = ALLOCS.load(Ordering::Relaxed);
    times.sort_unstable();
    println!(
        "{} {} threads={} runs={} p50={:.3} p95={:.3} ms rust_allocs={allocations}",
        args[0],
        cpu.name(),
        threads,
        runs,
        times[runs / 2] as f64 / 1e6,
        times[runs * 95 / 100] as f64 / 1e6
    );
    let mut rows = vec![("", 0u128); session.model().steps() - 1];
    let profiles = runs.min(24);
    for _ in 0..profiles {
        bytemuck::cast_slice_mut(session.input_mut()).copy_from_slice(&data);
        let mut i = 0;
        session.trace(|obs| {
            rows[i].0 = obs.operation;
            rows[i].1 += obs.elapsed.as_nanos();
            i += 1;
        });
    }
    let mut groups = BTreeMap::new();
    for (op, total) in rows {
        *groups.entry(op).or_insert(0u128) += total;
    }
    let mut groups: Vec<_> = groups.into_iter().collect();
    groups.sort_by_key(|(_, t)| std::cmp::Reverse(*t));
    for (op, total) in groups {
        print!("{op}={:.3} ", total as f64 / profiles as f64 / 1e6);
    }
    println!();
    Ok(())
}

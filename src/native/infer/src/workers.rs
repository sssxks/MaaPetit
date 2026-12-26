//! A frame owns its worker group. The caller runs one partition. The other
//! workers wake on the first parallel layer, stay ready between layers and
//! park on return to the host (including a trace callback unwinding).
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering::*};
use std::thread::{self, JoinHandle};

const IDLE: usize = 0;
// High bits identify the layer. Low bits admit at most 31 helpers.
// A preempted helper which never joined this layer cannot stall the caller.
const COUNT: usize = 63;
const OPEN: usize = 64;
const NEXT: usize = 128;
const STOP: usize = usize::MAX;

#[derive(Default)]
struct Signal {
    state: AtomicUsize,
    job: AtomicPtr<()>,
    failed: AtomicBool,
}

impl Signal {
    fn worker(&self, id: usize, scratch: &mut [u8]) {
        let mut seen = IDLE;
        let mut spins = 0;
        loop {
            let state = self.state.load(Relaxed);
            let epoch = state & !(COUNT | OPEN);
            match state {
                STOP => break,
                IDLE => thread::park(),
                _ if epoch == seen || state & OPEN == 0 => relax(&mut spins),
                _ => {
                    // Win a reference to the current callback or retry from the
                    // new state. A stale observer must never read the job pointer.
                    if self
                        .state
                        .compare_exchange_weak(state, state + 1, Acquire, Relaxed)
                        .is_err()
                    {
                        continue;
                    }
                    let result = catch_unwind(AssertUnwindSafe(|| {
                        // SAFETY: this successful Acquire joins the Release sequence
                        // publishing a Sync job. The owner closes admission and waits
                        // for all acquired references before releasing its stack frame.
                        let job = unsafe { &*self.job.load(Relaxed).cast::<Job<'_>>() };
                        job.0(id, scratch);
                    }));
                    if result.is_err() {
                        self.failed.store(true, Relaxed);
                    }
                    seen = epoch;
                    spins = 0;
                    self.state.fetch_sub(1, Release);
                }
            }
        }
    }

    fn close(&self) {
        let old = self.state.fetch_and(!OPEN, AcqRel);
        if old & COUNT != 0 {
            let mut spins = 0;
            while self.state.load(Acquire) & COUNT != 0 {
                relax(&mut spins);
            }
        }
    }
}

fn relax(spins: &mut u32) {
    *spins += 1;
    if *spins == 512 {
        thread::yield_now();
        *spins = 0;
    } else {
        std::hint::spin_loop();
    }
}

pub(crate) struct Team {
    signal: Arc<Signal>,
    workers: Vec<JoinHandle<()>>,
    epoch: usize,
    local: Vec<u8>,
}

pub(crate) struct Frame<'a>(&'a mut Team);

struct Job<'a>(&'a (dyn Fn(usize, &mut [u8]) + Sync));

impl Team {
    pub fn new(threads: usize, scratch: usize) -> std::io::Result<Self> {
        let mut team = Self {
            signal: Arc::default(),
            workers: Vec::new(),
            epoch: IDLE,
            local: vec![0; scratch],
        };
        for id in 1..threads {
            let signal = team.signal.clone();
            let mut buffer = vec![0; scratch];
            let thread = thread::Builder::new()
                .name(format!("petit-{id}"))
                .spawn(move || signal.worker(id, &mut buffer))?;
            team.workers.push(thread);
        }
        Ok(team)
    }

    pub fn frame(&mut self) -> Frame<'_> {
        Frame(self)
    }
}

impl Frame<'_> {
    pub fn threads(&self) -> usize {
        self.0.workers.len() + 1
    }
    pub fn scratch(&mut self) -> &mut [u8] {
        &mut self.0.local
    }

    /// Acquire disjoint chunks on demand. Workers that finish early can
    /// claim more work without sharing input packing buffers.
    pub fn chunks<T: Send>(
        &mut self,
        out: &mut [T],
        chunk: usize,
        apply: impl Fn(usize, &mut [T], &mut [u8]) + Sync,
    ) {
        if self.threads() == 1 || out.len() <= chunk {
            apply(0, out, self.scratch());
            return;
        }
        let queue = std::sync::Mutex::new(out.chunks_mut(chunk).enumerate());
        self.dispatch(|_, scratch| {
            loop {
                let next = queue.lock().unwrap().next();
                let Some((i, dst)) = next else {
                    break;
                };
                apply(i * chunk, dst, scratch);
            }
        });
    }

    fn dispatch(&mut self, f: impl Fn(usize, &mut [u8]) + Sync) {
        let team = &mut self.0;
        let job = Job(&f);
        team.epoch = team.epoch.wrapping_add(NEXT).max(NEXT);
        team.signal
            .job
            .store(std::ptr::from_ref(&job).cast_mut().cast(), Relaxed);
        if team.signal.state.swap(team.epoch | OPEN, Release) == IDLE {
            for worker in &team.workers {
                worker.thread().unpark();
            }
        }
        let result = catch_unwind(AssertUnwindSafe(|| f(0, &mut team.local)));
        team.signal.close();
        team.signal.job.store(std::ptr::null_mut(), Relaxed);
        let failed = team.signal.failed.swap(false, Relaxed);
        if let Err(payload) = result {
            resume_unwind(payload);
        }
        assert!(!failed, "inference worker panicked");
    }
}

impl Drop for Frame<'_> {
    fn drop(&mut self) {
        self.0.signal.state.store(IDLE, Release);
    }
}

impl Drop for Team {
    fn drop(&mut self) {
        self.signal.state.store(STOP, Release);
        for worker in self.workers.drain(..) {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn participant_panics_release_the_job_before_returning_to_the_caller() {
        let mut team = Team::new(2, 0).unwrap();
        let gate = std::sync::Barrier::new(2);
        let mut frame = team.frame();
        let result = catch_unwind(AssertUnwindSafe(|| {
            frame.dispatch(|id, _| {
                gate.wait();
                assert_eq!(id, 0);
            })
        }));
        assert!(result.is_err());
        frame.dispatch(|_, _| {
            gate.wait();
        });
    }

    #[test]
    fn epochs_survive_idle_frames_and_a_panicking_caller() {
        let mut team = Team::new(3, 8).unwrap();
        for i in 0..128 {
            let mut frame = team.frame();
            if i % 5 == 0 {
                continue;
            }
            if i == 43 {
                assert!(
                    catch_unwind(AssertUnwindSafe(
                        || frame.dispatch(|id, _| assert_ne!(id, 0))
                    ))
                    .is_err()
                );
            }
            let mut counts = [0; 311];
            for _ in 0..8 {
                frame.chunks(&mut counts, 9, |_, chunk, scratch| {
                    scratch[0] = 1;
                    for count in chunk {
                        *count += scratch[0];
                    }
                });
            }
            assert_eq!(counts, [8; 311]);
        }
    }
}

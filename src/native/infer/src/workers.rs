//! A frame owns its worker group. The caller runs one partition. The other
//! workers wake on the first parallel layer, stay ready between layers and
//! park on return to the host (including a trace callback unwinding).
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering::*};
use std::thread::{self, JoinHandle};

const IDLE: usize = 0;
const STOP: usize = usize::MAX;

#[derive(Default)]
struct Signal {
    epoch: AtomicUsize,
    job: AtomicPtr<()>,
    failed: AtomicBool,
}

#[repr(align(64))]
#[derive(Default)]
struct Done(AtomicUsize);

struct Worker {
    done: Arc<Done>,
    thread: JoinHandle<()>,
}

pub(crate) struct Team {
    signal: Arc<Signal>,
    workers: Vec<Worker>,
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
            let done = Arc::<Done>::default();
            let ack = done.clone();
            let mut buffer = vec![0; scratch];
            let thread = thread::Builder::new()
                .name(format!("petit-{id}"))
                .spawn(move || {
                    let mut seen = IDLE;
                    loop {
                        let epoch = signal.epoch.load(Acquire);
                        match epoch {
                            STOP => break,
                            IDLE => thread::park(),
                            e if e == seen => std::hint::spin_loop(),
                            _ => {
                                // SAFETY: the Release publication of this epoch makes the borrowed,
                                // Sync callback visible. Its owner cannot return from dispatch or
                                // publish a replacement until every worker acknowledges this epoch.
                                let result = catch_unwind(AssertUnwindSafe(|| {
                                    let job =
                                        unsafe { &*signal.job.load(Relaxed).cast::<Job<'_>>() };
                                    job.0(id, &mut buffer);
                                }));
                                if result.is_err() {
                                    signal.failed.store(true, Relaxed);
                                }
                                seen = epoch;
                                ack.0.store(epoch, Release);
                            }
                        }
                    }
                })?;
            team.workers.push(Worker { done, thread });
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
        let epoch = if team.epoch == STOP - 1 {
            1
        } else {
            team.epoch + 1
        };
        team.epoch = epoch;
        team.signal
            .job
            .store(std::ptr::from_ref(&job).cast_mut().cast(), Relaxed);
        if team.signal.epoch.swap(epoch, Release) == IDLE {
            for worker in &team.workers {
                worker.thread.thread().unpark();
            }
        }
        let result = catch_unwind(AssertUnwindSafe(|| f(0, &mut team.local)));
        for worker in &team.workers {
            while worker.done.0.load(Acquire) != epoch {
                std::hint::spin_loop();
            }
        }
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
        self.0.signal.epoch.store(IDLE, Release);
    }
}

impl Drop for Team {
    fn drop(&mut self) {
        self.signal.epoch.store(STOP, Release);
        for worker in self.workers.drain(..) {
            worker.thread.thread().unpark();
            let _ = worker.thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
            let count = AtomicUsize::new(0);
            for _ in 0..8 {
                frame.dispatch(|id, buf| {
                    buf[0] = id as u8;
                    count.fetch_add(1, Relaxed);
                });
            }
            assert_eq!(count.load(Relaxed), 24);
        }
    }
}

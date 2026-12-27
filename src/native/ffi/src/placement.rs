//! Local Android CPU placement. Always respect the caller's allowed CPUs.
use libc::cpu_set_t;
use std::{fs, marker::PhantomData, sync::LazyLock};

const BYTES: usize = size_of::<cpu_set_t>();
static CLUSTER: LazyLock<Option<Vec<bool>>> = LazyLock::new(cluster);

fn cluster() -> Option<Vec<bool>> {
    // SAFETY: sysconf returns the configured count or a negative error.
    let n = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_CONF) };
    if !(3..=(BYTES * 8) as libc::c_long).contains(&n) {
        return None;
    }
    let capacities: Vec<u32> = (0..n)
        .map(|i| {
            let path = format!("/sys/devices/system/cpu/cpu{i}/cpu_capacity");
            fs::read_to_string(path).ok()?.trim().parse().ok()
        })
        .collect::<Option<_>>()?;
    // Keep both big and prime cores when they have similar capacity.
    // On homogeneous or unknown hardware leave placement to Android.
    let max = capacities.iter().max()?;
    let fast: Vec<_> = capacities.iter().map(|v| *v >= max - max / 4).collect();
    let count = fast.iter().filter(|&&x| x).count();
    (count >= 2 && count < fast.len()).then_some(fast)
}

// Only the thread that borrowed its CPU set can restore it.
pub(super) struct Restore(cpu_set_t, PhantomData<*mut ()>);

impl Drop for Restore {
    fn drop(&mut self) {
        // SAFETY: same thread and original mask returned by the kernel.
        unsafe { libc::sched_setaffinity(0, BYTES, &self.0) };
    }
}

/// Move a cold thread for one resize. In steady state the scheduler
/// usually already has it on a high-capacity core.
pub(super) fn viewport() -> Option<Restore> {
    borrow(1)
}

/// New CPU helpers inherit their creator's mask. Restrict just the pool
/// being created, and only when there is room for the whole team plus
/// another runnable thread. The caller resumes with its original mask.
#[cfg(feature = "infer")]
pub(super) fn workers(threads: u32) -> Option<Restore> {
    if threads <= 1 {
        return None;
    }
    borrow(threads)
}

fn borrow(threads: u32) -> Option<Restore> {
    let cluster = CLUSTER.as_ref()?;
    // SAFETY: CPU indices are bounded by cpu_set_t, and all masks live
    // through their syscalls. PID zero always selects the calling thread.
    unsafe {
        if threads == 1 && *cluster.get(libc::sched_getcpu() as usize)? {
            return None;
        }
        let mut original: cpu_set_t = std::mem::zeroed();
        if libc::sched_getaffinity(0, BYTES, &mut original) != 0 {
            return None;
        }
        let mut selected: cpu_set_t = std::mem::zeroed();
        for (cpu, &fast) in cluster.iter().enumerate() {
            if fast && libc::CPU_ISSET(cpu, &original) {
                libc::CPU_SET(cpu, &mut selected);
            }
        }
        if libc::CPU_COUNT(&selected) as u32 <= threads
            || libc::CPU_COUNT(&selected) == libc::CPU_COUNT(&original)
            || libc::sched_setaffinity(0, BYTES, &selected) != 0
        {
            return None;
        }
        Some(Restore(original, PhantomData))
    }
}

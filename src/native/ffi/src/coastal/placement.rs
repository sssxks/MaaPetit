//! Android can resume a sleeping patrol thread on an efficiency core.
//! Borrow faster cores for the resize only, respecting the caller's mask.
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

pub(super) fn viewport() -> Option<Restore> {
    let cluster = CLUSTER.as_ref()?;
    // SAFETY: CPU indices are bounded by cpu_set_t, and all masks live
    // through their syscalls. PID zero always selects the calling thread.
    unsafe {
        if *cluster.get(libc::sched_getcpu() as usize)? {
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
        if libc::CPU_COUNT(&selected) < 2 || libc::sched_setaffinity(0, BYTES, &selected) != 0 {
            return None;
        }
        Some(Restore(original, PhantomData))
    }
}

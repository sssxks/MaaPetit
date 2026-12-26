mod catch;
mod coastal;
mod detection;
mod food;
#[cfg(feature = "infer")]
mod infer;
mod patrol;
mod reticle;
mod run;
mod touch;
mod vision;

pub use vision::{
    FlowerAtlas, Image, Point, Probe, Stack, maapetit_flower_changed_v1,
    maapetit_flower_preview_v1, maapetit_flower_read_v1, maapetit_flower_scan_v1,
};

use serde_json::{Value, json};
use std::{panic::catch_unwind, ptr, slice};

fn flower_plan(request: &[u8]) -> Value {
    match petit_task::prepare_flowers(request) {
        Ok(plan) => {
            let targets: Vec<_> = plan
                .targets
                .into_iter()
                .map(|t| json!({"name": t.name,"col":t.col,"row":t.row}))
                .collect();
            json!({
                "targets":targets,
                "required":plan.required,
                "confirmed":plan.confirmed,
                "stock":plan.stock,
                "card":plan.card,
            })
        }
        Err(error) => json!({"error": error}),
    }
}

/// Plan a placement without performing input or modifying a checkpoint.
/// Returns the required byte count. An undersized buffer is left untouched.
/// Zero signals an invalid buffer, an oversized request or an internal failure.
///
/// # Safety
/// The input must be readable for `len` bytes. A non-null output must be
/// writable for `capacity` bytes. No other thread may mutate these buffers
/// during the call. The library retains neither pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_flower_plan_v1(
    input: *const u8,
    len: u32,
    output: *mut u8,
    capacity: u32,
) -> u32 {
    // SAFETY: both buffers satisfy the shared ABI contract above.
    unsafe { respond(input, len, output, capacity, flower_plan) }
}

/// Return the next action or final result for one tile's evidence log.
///
/// # Safety
/// The buffer contract is identical to [maapetit_flower_plan_v1].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_flower_step_v1(
    input: *const u8,
    len: u32,
    output: *mut u8,
    capacity: u32,
) -> u32 {
    // SAFETY: both buffers satisfy the shared ABI contract above.
    unsafe {
        respond(input, len, output, capacity, |request| {
            petit_task::next_placement(request).unwrap_or_else(|error| json!({"error":error}))
        })
    }
}

/// Map a normalized pickup or projected layout into the physical touch viewport.
///
/// # Safety
/// The buffer contract is identical to [maapetit_flower_plan_v1].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_flower_touch_v1(
    input: *const u8,
    len: u32,
    output: *mut u8,
    capacity: u32,
) -> u32 {
    // SAFETY: both buffers satisfy the shared ABI contract above.
    unsafe {
        respond(input, len, output, capacity, |request| {
            touch::touch(request).unwrap_or_else(|error| json!({"error":error}))
        })
    }
}

/// Combine visible buds and blooms without counting page overlap twice.
///
/// # Safety
/// The buffer contract is identical to [maapetit_flower_plan_v1].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_flower_stock_v1(
    input: *const u8,
    len: u32,
    output: *mut u8,
    capacity: u32,
) -> u32 {
    // SAFETY: both buffers satisfy the shared ABI contract above.
    unsafe {
        respond(input, len, output, capacity, |request| {
            petit_task::flower_stock(request).unwrap_or_else(|error| json!({"error":error}))
        })
    }
}

// SAFETY: see maapetit_flower_plan_v1. All exports retain caller ownership.
unsafe fn respond(
    input: *const u8,
    len: u32,
    output: *mut u8,
    capacity: u32,
    handler: fn(&[u8]) -> Value,
) -> u32 {
    if input.is_null() || len == 0 || len > 1024 * 1024 || (output.is_null() && capacity != 0) {
        return 0;
    }
    // SAFETY: the caller guarantees the input range, bounded above to fit isize.
    let request = unsafe { slice::from_raw_parts(input, len as usize) };
    let Ok(response) = catch_unwind(|| handler(request).to_string()) else {
        return 0;
    };
    let Ok(size) = u32::try_from(response.len()) else {
        return 0;
    };
    if size > 0 && size <= capacity {
        // SAFETY: the destination has enough space and the source is a fresh
        // Rust allocation that cannot alias any caller-supplied storage.
        unsafe { ptr::copy_nonoverlapping(response.as_ptr(), output, response.len()) };
    }
    size
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn size_query_and_retry_do_not_truncate_utf8() {
        let request = r#"{"names":["白百合"],"params":{"rows":1,"cols":2,"cells":["白百合","白百合"],"reserve":{"白百合":3}}}"#;
        let call = |buf: &mut [u8]| {
            // SAFETY: both slices remain live and have their declared lengths.
            unsafe {
                maapetit_flower_plan_v1(
                    request.as_ptr(),
                    request.len() as u32,
                    buf.as_mut_ptr(),
                    buf.len() as u32,
                )
            }
        };
        let mut short = [42; 5];
        let len = call(&mut short);
        assert_eq!(short, [42; 5]);
        let mut out = vec![0; len as usize];
        assert_eq!(call(&mut out), len);
        let plan: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(plan["required"], json!([["白百合", 5]]));
        assert_eq!(plan["targets"][1], json!({"name":"白百合","col":1,"row":0}));
    }
}

//! Optional compiled fish model. The host only transfers pixels and kept boxes.
use petit_infer::{Cpu, Model, Session};
use serde::Serialize;
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    ptr, slice,
};

pub struct Fish {
    session: Session,
    profile: Option<Vec<Cost>>,
}

#[derive(Serialize)]
struct Cost {
    name: String,
    args: Args,
    dur: f64,
    calls: usize,
}

#[derive(Serialize)]
struct Args {
    op_name: &'static str,
}

/// # Safety
/// The caller supplies len model bytes valid until return.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_fish_new_v1(
    data: *const u8,
    len: u32,
    threads: u32,
    profile: i32,
) -> *mut Fish {
    if data.is_null() || len as usize > isize::MAX as usize {
        return ptr::null_mut();
    }
    // SAFETY: caller supplies a readable slice with the bounded length.
    let bytes = unsafe { slice::from_raw_parts(data, len as usize) };
    catch_unwind(|| {
        let model = Model::load(bytes).ok()?;
        if model.input_shape() != [1, 3, 384, 640] || model.output_shape() != [1, 6, 5040] {
            return None;
        }
        let session = Session::parallel(model, Cpu::detect(), threads as usize).ok()?;
        let profile = (profile != 0).then(Vec::new);
        Some(Box::into_raw(Box::new(Fish { session, profile })))
    })
    .ok()
    .flatten()
    .unwrap_or(ptr::null_mut())
}

/// # Safety
/// Exclusive live handle, 1280x720 BGRA input, disjoint aligned output
/// containing capacity rows of six floats. Null output requires zero capacity.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_fish_detect_v1(
    fish: *mut Fish,
    data: *const u8,
    len: u32,
    out: *mut f32,
    capacity: u32,
) -> i32 {
    if fish.is_null() || data.is_null() || len != 1280 * 720 * 4 || (capacity > 0 && out.is_null())
    {
        return -1;
    }
    // SAFETY: caller provides an exclusive session and a full-sized frame.
    let (fish, pixels) = unsafe { (&mut *fish, slice::from_raw_parts(data, len as usize)) };
    catch_unwind(AssertUnwindSafe(|| {
        if petit_hud::fish_tensor(pixels, fish.session.input_mut()).is_none() {
            return -1;
        }
        let result = if let Some(costs) = &mut fish.profile {
            let mut i = 0;
            fish.session.trace(|obs| {
                if i == costs.len() {
                    costs.push(Cost {
                        name: format!("{}_kernel_time", obs.name),
                        args: Args {
                            op_name: obs.operation,
                        },
                        dur: 0.,
                        calls: 0,
                    });
                }
                costs[i].dur += obs.elapsed.as_secs_f64() * 1e6;
                costs[i].calls += 1;
                i += 1;
            })
        } else {
            fish.session.run()
        };
        // SAFETY: result lives until the next run. This ABI uses the same
        // row contract as the standalone postprocessor.
        unsafe {
            crate::detection::maapetit_fish_boxes_v1(
                result.as_ptr(),
                result.len() as u32,
                out,
                capacity,
            )
        }
    }))
    .unwrap_or(-1)
}

/// # Safety
/// Exclusive live handle. Supply capacity writable bytes or null with zero
/// capacity. Returns required bytes without a trailing NUL, zero on error.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_fish_profile_v1(
    fish: *const Fish,
    out: *mut u8,
    capacity: u32,
) -> u32 {
    if fish.is_null() || (out.is_null() && capacity > 0) {
        return 0;
    }
    // SAFETY: caller guarantees a live, quiescent handle.
    let Some(costs) = (unsafe { &*fish }).profile.as_ref() else {
        return 0;
    };
    let Ok(data) = serde_json::to_vec(costs) else {
        return 0;
    };
    let Ok(len) = u32::try_from(data.len()) else {
        return 0;
    };
    if len <= capacity {
        // SAFETY: fresh allocation cannot overlap output. Checked capacity.
        unsafe { ptr::copy_nonoverlapping(data.as_ptr(), out, data.len()) };
    }
    len
}

/// # Safety
/// Pass a live exclusive handle exactly once or null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_fish_free_v1(fish: *mut Fish) {
    if !fish.is_null() {
        // SAFETY: returned by Box::into_raw in maapetit_fish_new_v1.
        unsafe { drop(Box::from_raw(fish)) };
    }
}

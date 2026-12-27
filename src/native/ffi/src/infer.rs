//! Exclusive compiled image-model sessions shared by the mobile adapters.
#[cfg(target_os = "android")]
mod scan;

use petit_hud::{CatchReader, TOAST_WIDTH};
use petit_infer::{Cpu, Model, Observation, Output, Session};
use serde::Serialize;
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    ptr, slice,
};

pub struct ImageModel {
    session: Engine,
    profile: Option<Vec<Option<Cost>>>,
}

enum Engine {
    Cpu(Session),
    #[cfg(target_os = "android")]
    Nnapi(petit_infer::Accelerator),
    #[cfg(target_os = "android")]
    Detector(Box<petit_infer::AcceleratedDetector>),
}

impl Engine {
    fn cpu(&mut self) -> Option<&mut Session> {
        match self {
            Self::Cpu(cpu) => Some(cpu),
            #[cfg(target_os = "android")]
            Self::Nnapi(_) | Self::Detector(_) => None,
        }
    }

    // Reject a bad count before changing a CPU session's input layout.
    fn accepts(&self, count: u32) -> bool {
        match self {
            Self::Cpu(cpu) => cpu.model().input_shape().iter().product::<usize>() == count as usize,
            #[cfg(target_os = "android")]
            Self::Nnapi(_) | Self::Detector(_) => true,
        }
    }

    fn input_mut(&mut self) -> Option<&mut [f32]> {
        match self {
            Self::Cpu(cpu) => Some(cpu.input_mut()),
            #[cfg(target_os = "android")]
            Self::Nnapi(nn) => Some(nn.input_mut()),
            #[cfg(target_os = "android")]
            Self::Detector(_) => None,
        }
    }

    fn rgb_mut(&mut self) -> Option<&mut [u8]> {
        match self {
            Self::Cpu(cpu) => cpu.rgb_mut(),
            #[cfg(target_os = "android")]
            Self::Detector(d) => Some(d.input_mut()),
            #[cfg(target_os = "android")]
            Self::Nnapi(_) => None,
        }
    }

    fn fish_input(&mut self, pixels: &[u8]) -> Option<()> {
        if let Some(rgb) = self.rgb_mut() {
            return petit_hud::fish_rgb(pixels, rgb);
        }
        petit_hud::fish_tensor(pixels, self.input_mut()?)
    }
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

// Index by tape step, even if alternating input formats skip a prefix.
fn record(
    costs: &mut Vec<Option<Cost>>,
    index: usize,
    name: &str,
    op_name: &'static str,
    elapsed: std::time::Duration,
) {
    if costs.len() <= index {
        costs.resize_with(index + 1, || None);
    }
    let cost = costs[index].get_or_insert_with(|| Cost {
        name: format!("{name}_kernel_time"),
        args: Args { op_name },
        dur: 0.,
        calls: 0,
    });
    cost.dur += elapsed.as_secs_f64() * 1e6;
    cost.calls += 1;
}

impl ImageModel {
    pub(super) fn line(&mut self, line: petit_hud::TextLine<'_>) -> Option<&[f32]> {
        self.session
            .cpu()?
            .set_text_width(line.model_width())
            .ok()?;
        if !line.write(self.session.input_mut()?) {
            return None;
        }
        self.run()
    }

    fn run(&mut self) -> Option<&[f32]> {
        self.predict(Output::All)
    }

    fn predict(&mut self, mode: Output) -> Option<&[f32]> {
        match &mut self.session {
            Engine::Cpu(cpu) => {
                let Some(costs) = &mut self.profile else {
                    return Some(cpu.predict(mode, None));
                };
                let mut observe = |obs: Observation<'_>| {
                    record(costs, obs.index, obs.name, obs.operation, obs.elapsed)
                };
                Some(cpu.predict(mode, Some(&mut observe)))
            }
            #[cfg(target_os = "android")]
            Engine::Nnapi(nn) => {
                let start = self.profile.as_ref().map(|_| std::time::Instant::now());
                let output = nn.run().ok()?;
                if let (Some(costs), Some(start)) = (&mut self.profile, start) {
                    record(costs, 0, "NNAPI", "NNAPI", start.elapsed());
                }
                Some(output)
            }
            #[cfg(target_os = "android")]
            Engine::Detector(d) => {
                let Some(costs) = &mut self.profile else {
                    return Some(d.run_observed(mode, |_| {}));
                };
                let start = std::time::Instant::now();
                let mut split = None;
                let output = d.run_observed(mode, |success| {
                    if success {
                        split = Some(std::time::Instant::now());
                    }
                });
                if let Some(split) = split {
                    record(costs, 0, "NNAPI", "NNAPI", split - start);
                    record(costs, 1, "Decode", "Decode", split.elapsed());
                } else {
                    record(costs, 2, "CPU_fallback", "CPU_fallback", start.elapsed());
                }
                Some(output)
            }
        }
    }
}

/// # Safety
/// Caller supplies len readable bytes until return. Kind selects a fixed
/// input and output contract, checked before allocating worker threads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_model_new_v1(
    data: *const u8,
    len: u32,
    kind: u32,
    threads: u32,
    profile: i32,
) -> *mut ImageModel {
    if data.is_null() || len as usize > isize::MAX as usize {
        return ptr::null_mut();
    }
    // SAFETY: caller supplies a readable slice with the bounded length.
    let bytes = unsafe { slice::from_raw_parts(data, len as usize) };
    catch_unwind(|| {
        let profile = (profile != 0).then(Vec::new);
        #[cfg(target_os = "android")]
        if matches!(kind, 5 | 6) {
            let nn = petit_infer::Accelerator::load(bytes, [1, 3, 192, 320], kind == 6).ok()?;
            return Some(Box::into_raw(Box::new(ImageModel {
                session: Engine::Nnapi(nn),
                profile,
            })));
        }
        let model = Model::load(bytes).ok()?;
        let (input, output): (&[usize], &[usize]) = match kind {
            1 => (&[1, 3, 384, 640], &[1, 6, 5040]),
            #[cfg(target_os = "android")]
            7 => (&[1, 3, 384, 640], &[1, 6, 5040]),
            2 => (&[1, 3, 192, 320], &[1, 3, 192, 320]),
            3 => (&[1, 3, 96, 96], &[1, 4]),
            4 if model.is_text_line() => {
                let width = model.input_shape()[3];
                (&[1, 3, 48, width], &[1, width.div_ceil(4) / 2, 18710])
            }
            _ => return None,
        };
        if model.input_shape() != input || model.output_shape() != output {
            return None;
        }
        #[cfg(target_os = "android")]
        if kind == 7 {
            let mut detector =
                petit_infer::AcceleratedDetector::load_on(model, threads as usize, true, None)
                    .ok()?;
            // Some drivers defer compilation. Exercise the complete device
            // graph before the task touches the screen.
            detector.input_mut().fill(114);
            let values = detector.run().ok()?;
            if !values.iter().all(|x| x.is_finite()) {
                return None;
            }
            return Some(Box::into_raw(Box::new(ImageModel {
                session: Engine::Detector(Box::new(detector)),
                profile,
            })));
        }
        let session = {
            #[cfg(target_os = "android")]
            let _placement = crate::placement::workers(threads);
            Session::parallel(model, Cpu::detect(), threads as usize).ok()?
        };
        let session = Engine::Cpu(session);
        Some(Box::into_raw(Box::new(ImageModel { session, profile })))
    })
    .ok()
    .flatten()
    .unwrap_or(ptr::null_mut())
}

/// # Safety
/// Pass a live exclusive handle. The returned allocation belongs to this
/// session and can be written only until its next call. Count is in floats.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_model_input_v1(model: *mut ImageModel, count: u32) -> *mut f32 {
    // SAFETY: caller owns this session exclusively.
    let Some(model) = (unsafe { model.as_mut() }) else {
        return ptr::null_mut();
    };
    if !model.session.accepts(count) {
        return ptr::null_mut();
    }
    model
        .session
        .input_mut()
        .filter(|data| data.len() == count as usize)
        .map_or(ptr::null_mut(), <[f32]>::as_mut_ptr)
}

/// # Safety
/// Pass a live quiescent model handle. A failed NNAPI detector reports
/// CPU once it has retried its first failed frame.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_model_accelerated_v1(model: *const ImageModel) -> i32 {
    // SAFETY: caller guarantees a live model with no concurrent writer.
    let Some(model) = (unsafe { model.as_ref() }) else {
        return 0;
    };
    match &model.session {
        Engine::Cpu(_) => 0,
        #[cfg(target_os = "android")]
        Engine::Nnapi(_) => 1,
        #[cfg(target_os = "android")]
        Engine::Detector(d) => i32::from(d.is_accelerated()),
    }
}

/// # Safety
/// As for maapetit_model_input_v1. Returns null for incompatible graphs.
/// Count is the number of interleaved RGB bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_model_rgb_v1(model: *mut ImageModel, count: u32) -> *mut u8 {
    // SAFETY: caller owns this session exclusively.
    let Some(model) = (unsafe { model.as_mut() }) else {
        return ptr::null_mut();
    };
    if !model.session.accepts(count) {
        return ptr::null_mut();
    }
    model
        .session
        .rgb_mut()
        .filter(|rgb| rgb.len() == count as usize)
        .map_or(ptr::null_mut(), <[u8]>::as_mut_ptr)
}

/// # Safety
/// Pass a live exclusive handle after filling its input. The returned
/// output is read-only and borrowed until the next call. Count is in floats.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_model_run_v1(model: *mut ImageModel, count: u32) -> *const f32 {
    // SAFETY: caller owns this session exclusively.
    let Some(model) = (unsafe { model.as_mut() }) else {
        return ptr::null();
    };
    let expected = match &model.session {
        Engine::Cpu(cpu) => cpu.model().output_shape().iter().product::<usize>(),
        #[cfg(target_os = "android")]
        Engine::Nnapi(_) => 3 * 192 * 320,
        #[cfg(target_os = "android")]
        Engine::Detector(_) => 6 * 5040,
    };
    if expected != count as usize {
        return ptr::null();
    }
    catch_unwind(AssertUnwindSafe(|| {
        model.run().map_or(ptr::null(), <[f32]>::as_ptr)
    }))
    .unwrap_or(ptr::null())
}

/// Recognize a single unscaled toast row and vote without copying the score
/// matrix across the language boundary. Status matches maapetit_catch_vote_v1.
///
/// # Safety
/// Pass disjoint, exclusive model and reader handles. The caller provides
/// count aligned, readable ARGB pixels in 24 tightly packed rows.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_catch_recognize_v1(
    model: *mut ImageModel,
    reader: *mut CatchReader,
    pixels: *const u32,
    count: u32,
    width: u32,
) -> i32 {
    // SAFETY: both handles are exclusively borrowed by this call.
    let (Some(model), Some(reader)) = (unsafe { (model.as_mut(), reader.as_mut()) }) else {
        return -1;
    };
    let width = width as usize;
    if !(4..=TOAST_WIDTH).contains(&width)
        || count as usize != width * 24
        || pixels.is_null()
        || !pixels.is_aligned()
    {
        return -1;
    }
    // SAFETY: count is bounded by the maximum toast width.
    let pixels = unsafe { slice::from_raw_parts(pixels, count as usize) };
    catch_unwind(AssertUnwindSafe(|| {
        let Some(cpu) = model.session.cpu() else {
            return -1;
        };
        if cpu.set_text_width(width * 2).is_err() {
            return -1;
        }
        let [1, _, classes] = *cpu.model().output_shape() else {
            return -1;
        };
        if classes != reader.classes() {
            return -2;
        }
        if !petit_hud::catch_input(pixels, cpu.input_mut()) {
            return -1;
        }
        model
            .run()
            .map_or(-1, |scores| i32::from(reader.vote(scores, width)))
    }))
    .unwrap_or(-1)
}

/// # Safety
/// Exclusive live handle, 1280x720 BGRA input, disjoint aligned output
/// containing capacity rows of six floats. Null output requires zero capacity.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_fish_detect_v1(
    fish: *mut ImageModel,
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
        if fish.session.fish_input(pixels).is_none() {
            return -1;
        }
        let Some(result) = fish.predict(Output::BoxesAbove(petit_hud::FISH_SCORE_FLOOR)) else {
            return -1;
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
pub unsafe extern "C" fn maapetit_model_profile_v1(
    fish: *const ImageModel,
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
    let Ok(data) = serde_json::to_vec(&costs.iter().flatten().collect::<Vec<_>>()) else {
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
pub unsafe extern "C" fn maapetit_model_free_v1(fish: *mut ImageModel) {
    if !fish.is_null() {
        // SAFETY: returned by Box::into_raw in maapetit_model_new_v1.
        unsafe { drop(Box::from_raw(fish)) };
    }
}

/// # Safety
/// See maapetit_model_new_v1.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_fish_new_v1(
    data: *const u8,
    len: u32,
    threads: u32,
    profile: i32,
) -> *mut ImageModel {
    // SAFETY: identical caller contract and fixed fish model kind.
    unsafe { maapetit_model_new_v1(data, len, 1, threads, profile) }
}

/// # Safety
/// See maapetit_model_profile_v1.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_fish_profile_v1(
    fish: *const ImageModel,
    out: *mut u8,
    capacity: u32,
) -> u32 {
    // SAFETY: same caller contract.
    unsafe { maapetit_model_profile_v1(fish, out, capacity) }
}

/// # Safety
/// See maapetit_model_free_v1.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_fish_free_v1(fish: *mut ImageModel) {
    // SAFETY: same caller contract.
    unsafe { maapetit_model_free_v1(fish) }
}

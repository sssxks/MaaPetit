//! Synchronous transport for the touch shop. Model and device callbacks
//! are borrowed until return. Only recognition runs on a scoped worker.
use petit_game::{FoodDevice, FoodJob, FoodSelection, FoodShop};
use petit_hud::{Alphabet, Gesture, LineReader, RecipeNames, TextLine};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
    ptr, slice,
    time::{Duration, Instant},
};

type Frame = extern "C" fn(u32, *mut u32, u32) -> i32;
type Swipe = extern "C" fn(i32, i32, i32, i32, u32, u32) -> i32;
type Progress = extern "C" fn(u32, u32);
type Network = extern "C" fn(*const f32, u32, *mut f32, u32) -> i32;

struct Device {
    frame: Frame,
    // Optional bounded trace: elapsed ms, action duration, physical
    // endpoints and cumulative frame count. No image or OCR content.
    start: Option<Instant>,
    inputs: Vec<[u32; 7]>,
    swipe: Swipe,
    report: Progress,
    frames: u32,
    gestures: u32,
    taps: u32,
    tap_time: Duration,
    delays: u64,
    capture_time: Duration,
    gesture_time: Duration,
}

impl FoodDevice for Device {
    fn capture(&mut self, delay_ms: u32, pixels: &mut [u32]) -> bool {
        let begin = Instant::now();
        let ok = (self.frame)(delay_ms, pixels.as_mut_ptr(), pixels.len() as u32) > 0;
        self.frames += 1;
        self.delays += u64::from(delay_ms);
        self.capture_time += begin.elapsed();
        ok
    }
    fn gesture(&mut self, g: Gesture) -> bool {
        let begin = Instant::now();
        let ok = (self.swipe)(g.from[0], g.from[1], g.to[0], g.to[1], g.duration, g.hold) > 0;
        self.gestures += 1;
        let elapsed = begin.elapsed();
        self.gesture_time += elapsed;
        if let Some(start) = self.start
            && self.inputs.len() < 512
        {
            self.inputs.push([
                begin.duration_since(start).as_millis() as u32,
                elapsed.as_millis() as u32,
                g.from[0] as u32,
                g.from[1] as u32,
                g.to[0] as u32,
                g.to[1] as u32,
                self.frames,
            ]);
        }
        if g.from == g.to {
            self.taps += 1;
            self.tap_time += elapsed;
        }
        ok
    }
    fn progress(&mut self, index: usize, checked: usize) {
        (self.report)(index as u32, checked as u32);
    }
}

enum Engine<'a> {
    #[cfg(feature = "infer")]
    Compiled(&'a mut crate::infer::ImageModel),
    Host(&'a Network, Vec<f32>, Vec<f32>),
}

struct Reader<'a> {
    engine: Engine<'a>,
    keys: Alphabet<'a>,
    lines: u32,
    elapsed: Duration,
}

impl Reader<'_> {
    fn recognize(&mut self, line: TextLine<'_>, threshold: f32) -> Option<String> {
        let scores = match &mut self.engine {
            #[cfg(feature = "infer")]
            Engine::Compiled(model) => model.line(line)?,
            Engine::Host(call, input, output) => {
                let w = line.model_width();
                input.resize(3 * 48 * w, 0.);
                output.resize(w.div_ceil(4) / 2 * self.keys.classes(), 0.);
                if !line.write(input)
                    || call(
                        input.as_ptr(),
                        w as u32,
                        output.as_mut_ptr(),
                        output.len() as u32,
                    ) <= 0
                {
                    return None;
                }
                output.as_slice()
            }
        };
        self.keys.recognize(scores, threshold)
    }
}

impl LineReader for Reader<'_> {
    fn read(&mut self, line: TextLine<'_>, threshold: f32) -> Option<String> {
        let begin = Instant::now();
        let result = self.recognize(line, threshold);
        self.lines += 1;
        self.elapsed += begin.elapsed();
        result
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase")]
enum Action {
    Scan,
    Select { selection: FoodSelection },
    Rehearse { selection: FoodSelection },
}

#[derive(Deserialize)]
struct Request {
    keys: String,
    recipes: String,
    #[serde(default)]
    timings: bool,
    #[serde(flatten)]
    action: Action,
}

fn run(input: &[u8], mut device: Device, engine: Engine<'_>) -> Option<Value> {
    let req: Request = serde_json::from_slice(input).ok()?;
    let names = RecipeNames::parse(&req.recipes)?;
    let keys = Alphabet::new(&req.keys);
    if keys.classes() != 18710 {
        return None;
    }
    let mut reader = Reader {
        engine,
        keys,
        lines: 0,
        elapsed: Duration::ZERO,
    };
    let job = match &req.action {
        Action::Scan => FoodJob::Scan,
        Action::Select { selection } => FoodJob::Select(selection),
        Action::Rehearse { selection } => FoodJob::Rehearse(selection),
    };
    let start = Instant::now();
    device.start = req.timings.then_some(start);
    let result = FoodShop::new(&mut device, &mut reader, &names).run(job);
    let mut response = match result {
        Ok(inventory) => json!({"inventory":inventory}),
        Err(error) => json!({"error":error}),
    };
    response["profile"] = json!({
        "totalMs":start.elapsed().as_millis(),"inputs":device.inputs,
        "frames":device.frames,"delayMs":device.delays,
        "frameMs":device.capture_time.as_millis(),
        "taps":device.taps,"tapMs":device.tap_time.as_millis(),
        "gestures":device.gestures,"gestureMs":device.gesture_time.as_millis(),
        "lines":reader.lines,"ocrMs":reader.elapsed.as_millis()
    });
    Some(response)
}

/// Writes one result. A failure must never be retried just to size the buffer.
///
/// # Safety
/// The caller provides disjoint readable input and writable output buffers of
/// the specified lengths. The optional model must be a live exclusive OCR
/// handle. Callbacks are synchronous, must not unwind or re-enter the session
/// and may access buffers only until they return. Frame writes exactly n
/// pixels. Network may run on a worker and reads 3*48*w floats and writes
/// exactly n scores on success. All workers complete before return.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_food_run_v1(
    input: *const u8,
    len: u32,
    output: *mut u8,
    capacity: u32,
    model: *mut c_void,
    network: Option<Network>,
    frame: Option<Frame>,
    swipe: Option<Swipe>,
    report: Option<Progress>,
) -> u32 {
    if input.is_null() || len > 1024 * 1024 || output.is_null() || capacity < 512 * 1024 {
        return 0;
    }
    let Some((frame, (swipe, report))) = frame.zip(swipe.zip(report)) else {
        return 0;
    };
    let engine = if !model.is_null() {
        #[cfg(feature = "infer")]
        {
            // SAFETY: caller supplies a live exclusive OCR model until return.
            Engine::Compiled(unsafe { &mut *model.cast() })
        }
        #[cfg(not(feature = "infer"))]
        {
            return 0;
        }
    } else if let Some(network) = &network {
        Engine::Host(network, Vec::new(), Vec::new())
    } else {
        return 0;
    };
    let device = Device {
        frame,
        start: None,
        inputs: Vec::new(),
        swipe,
        report,
        frames: 0,
        gestures: 0,
        taps: 0,
        tap_time: Duration::ZERO,
        delays: 0,
        capture_time: Duration::ZERO,
        gesture_time: Duration::ZERO,
    };
    // SAFETY: input is borrowed for exactly the bounded request length.
    let bytes = unsafe { slice::from_raw_parts(input, len as usize) };
    catch_unwind(AssertUnwindSafe(|| {
        let response = serde_json::to_vec(&run(bytes, device, engine)?).ok()?;
        if response.len() > capacity as usize {
            return None;
        }
        // SAFETY: response is separate and fits in the output buffer.
        unsafe {
            ptr::copy_nonoverlapping(response.as_ptr(), output, response.len());
        }
        Some(response.len() as u32)
    }))
    .ok()
    .flatten()
    .unwrap_or(0)
}

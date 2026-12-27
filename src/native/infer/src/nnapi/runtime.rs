use super::{MAGIC, Plan, partition::Partition};
use crate::{Cpu, Model, Output, Session};
use anyhow::{Context, Result, ensure};
use memmap2::MmapMut;
use std::{
    ffi::{CStr, c_char, c_void},
    fs::File,
    os::fd::FromRawFd,
    ptr,
    sync::LazyLock,
    time::{Duration, Instant},
};

#[link(name = "android")]
unsafe extern "C" {
    fn ASharedMemory_create(name: *const c_char, size: usize) -> i32;
}

type Handle = *mut c_void;

#[repr(C)]
struct OperandType {
    kind: i32,
    rank: u32,
    dims: *const u32,
    scale: f32,
    zero: i32,
}

#[repr(C)]
struct ChannelScales {
    axis: u32,
    count: u32,
    scales: *const f32,
}

// Resolve the NDK ABI at session creation. API 28 clients can still load the
// agent even when the API 29 device selection and compute symbols are absent.
macro_rules! bindings {
    ($($name:ident($($arg:ty),*) -> $ret:ty;)+) => {
        #[allow(non_snake_case)]
        struct Api {
            $($name:unsafe extern "C" fn($($arg),*) -> $ret,)+
            _library:libloading::Library,
        }
        impl Api {
            fn load()->Result<Self>{
                // SAFETY: system library, signatures from android/NeuralNetworks.h.
                // The library outlives every function pointer and native handle.
                unsafe {
                    let lib=libloading::Library::new("libneuralnetworks.so")?;
                    Ok(Self{
                        $($name:*lib.get(concat!("ANeuralNetworks",stringify!($name),"\0").as_bytes())?,)+
                        _library:lib,
                    })
                }
            }
        }
    }
}
bindings! {
    _getDeviceCount(*mut u32)->i32;
    _getDevice(u32,*mut Handle)->i32;
    Device_getName(Handle,*mut *const c_char)->i32;
    Device_getType(Handle,*mut i32)->i32;
    Model_getSupportedOperationsForDevices(Handle,*const Handle,u32,*mut bool)->i32;
    Model_create(*mut Handle)->i32;
    Model_addOperand(Handle,*const OperandType)->i32;
    Model_setOperandSymmPerChannelQuantParams(Handle,i32,*const ChannelScales)->i32;
    Model_setOperandValue(Handle,i32,*const c_void,usize)->i32;
    Model_addOperation(Handle,i32,u32,*const u32,u32,*const u32)->i32;
    Model_identifyInputsAndOutputs(Handle,u32,*const u32,u32,*const u32)->i32;
    Model_relaxComputationFloat32toFloat16(Handle,bool)->i32;
    Model_finish(Handle)->i32;
    Model_free(Handle)->();
    Compilation_createForDevices(Handle,*const Handle,u32,*mut Handle)->i32;
    Compilation_setPreference(Handle,i32)->i32;
    Compilation_finish(Handle)->i32;
    Compilation_free(Handle)->();
    Execution_create(Handle,*mut Handle)->i32;
    Memory_createFromFd(usize,i32,i32,usize,*mut Handle)->i32;
    Memory_free(Handle)->();
    Execution_setInputFromMemory(Handle,i32,*const OperandType,Handle,usize,usize)->i32;
    Execution_setOutputFromMemory(Handle,i32,*const OperandType,Handle,usize,usize)->i32;
    Execution_setMeasureTiming(Handle,bool)->i32;
    Execution_compute(Handle)->i32;
    Execution_startCompute(Handle,*mut Handle)->i32;
    Event_wait(Handle)->i32;
    Event_free(Handle)->();
    Execution_getDuration(Handle,i32,*mut u64)->i32;
    Execution_free(Handle)->();
}

fn check(status: i32) -> Result<()> {
    ensure!(status == 0, "NNAPI status {status}");
    Ok(())
}

// Android binder workers can outlive the last model. Keep the library and
// its dispatch table loaded for the process lifetime, including between runs.
static API: LazyLock<Result<Api>> = LazyLock::new(Api::load);

/// One session-owned tensor. The mapped bytes and the NNAPI memory object
/// share backing storage, with no live Rust slices during device execution.
struct SharedTensor {
    mapping: MmapMut,
    handle: Handle,
    api: &'static Api,
}

impl SharedTensor {
    fn new(api: &'static Api, operand: &super::Operand) -> Result<Self> {
        let width = match operand.kind {
            3 => size_of::<f32>(),
            5 => size_of::<u8>(),
            _ => anyhow::bail!("unsupported shared tensor type"),
        };
        let size = operand
            .dims
            .iter()
            .try_fold(width, |a, &b| a.checked_mul(b as usize))
            .context("tensor too large")?;
        ensure!((1..=64 * 1024 * 1024).contains(&size));
        // SAFETY: null requests an anonymous region. A successful call
        // transfers ownership of a new descriptor to this process.
        let fd = unsafe { ASharedMemory_create(ptr::null(), size) };
        if fd < 0 {
            return Err(std::io::Error::last_os_error()).context("creating NNAPI shared memory");
        }
        // SAFETY: the descriptor is fresh, uniquely owned and size-stable.
        // NNAPI gets its own duplicate; the original closes at scope exit.
        let file = unsafe { File::from_raw_fd(fd) };
        // SAFETY: the region is private to this session. Only synchronous
        // NNAPI calls may write it and those require exclusive session access.
        let mapping = unsafe { memmap2::MmapOptions::new().len(size).map_mut(&file) }?;
        let mut handle = ptr::null_mut();
        // SAFETY: file is live and maps exactly size bytes from offset zero.
        check(unsafe {
            (api.Memory_createFromFd)(size, libc::PROT_READ | libc::PROT_WRITE, fd, 0, &mut handle)
        })?;
        Ok(Self {
            mapping,
            handle,
            api,
        })
    }
}

impl Drop for SharedTensor {
    fn drop(&mut self) {
        // SAFETY: all executions finish before either memory object is
        // released. The mapping is still live and drops immediately after.
        unsafe { (self.api.Memory_free)(self.handle) }
    }
}

/// Nested NNAPI durations. A driver can decline either counter.
#[derive(Default)]
pub struct DeviceTiming {
    pub hardware: Option<Duration>,
    pub driver: Option<Duration>,
    /// Wall time in the synchronous compute call, excluding CPU decoding.
    pub compute: Duration,
}

/// A synchronous single-image execution on non-CPU Android devices.
pub struct Accelerator {
    api: &'static Api,
    model: Handle,
    compilation: Handle,
    // NNAPI may borrow large constant buffers until the model is freed.
    plan: Plan,
    input: SharedTensor,
    outputs: Vec<SharedTensor>,
}

// SAFETY: NNAPI models and compilations have no thread affinity. Only
// finished handles leave load(), and no execution escapes its exclusive borrow.
// Moving the session preserves the backing allocations for borrowed constants.
unsafe impl Send for Accelerator {}

impl Drop for Accelerator {
    fn drop(&mut self) {
        // SAFETY: uniquely owned handles, including partially built sessions.
        unsafe {
            if !self.compilation.is_null() {
                (self.api.Compilation_free)(self.compilation);
            }
            if !self.model.is_null() {
                (self.api.Model_free)(self.model);
            }
        }
    }
}

/// Private so a caller cannot forget the fence and reuse the mapped input
/// while the device still owns it. Always release the event before the job.
struct Execution<'a> {
    session: &'a mut Accelerator,
    handle: Handle,
    event: Handle,
}

impl Execution<'_> {
    fn start(&mut self) -> Result<()> {
        let mut event = ptr::null_mut();
        // SAFETY: the bound tensors are borrowed until this execution drops.
        unsafe {
            check((self.session.api.Execution_startCompute)(
                self.handle,
                &mut event,
            ))?
        };
        self.event = event;
        Ok(())
    }

    fn wait(&mut self) -> Result<()> {
        let event = std::mem::replace(&mut self.event, ptr::null_mut());
        if event.is_null() {
            return Ok(());
        }
        let api = self.session.api;
        // SAFETY: start succeeded, this is the only waiter and owner.
        unsafe {
            let status = (api.Event_wait)(event);
            (api.Event_free)(event);
            check(status)
        }
    }
}

impl Drop for Execution<'_> {
    fn drop(&mut self) {
        let _ = self.wait();
        // SAFETY: the job never started, finished, or was drained above.
        unsafe { (self.session.api.Execution_free)(self.handle) };
    }
}

impl Accelerator {
    pub fn load(bytes: &[u8], shape: [u32; 4], relax: bool) -> Result<Self> {
        Self::load_on(bytes, shape, relax, None)
    }

    /// Restrict compilation to one exact NNAPI device name for profiling.
    /// An unavailable or unsupported device fails without CPU fallback.
    pub fn load_on(
        bytes: &[u8],
        shape: [u32; 4],
        relax: bool,
        device: Option<&str>,
    ) -> Result<Self> {
        let plan = if let Some(data) = bytes.strip_prefix(MAGIC) {
            let (plan, rest): (Plan, _) = postcard::take_from_bytes(data)?;
            ensure!(
                rest.is_empty() && !plan.operations.is_empty(),
                "invalid NNAPI plan"
            );
            plan
        } else {
            Plan::from_int8(&crate::Model::load(bytes)?)?
        };
        for operand in [plan.operands.first(), plan.operands.last()]
            .into_iter()
            .flatten()
        {
            ensure!(
                operand.kind == 3 && operand.dims == shape && operand.data.is_empty(),
                "invalid image boundary"
            );
        }
        ensure!(plan.operands.len() >= 2 && plan.operands.len() <= i32::MAX as usize);
        let last = plan.operands.len() as u32 - 1;
        Self::open(plan, &[last], relax, device)
    }

    fn open(plan: Plan, ids: &[u32], relax: bool, device: Option<&str>) -> Result<Self> {
        let api = API.as_ref().map_err(|e| anyhow::anyhow!("{e:#}"))?;
        let mut session = Self {
            api,
            model: ptr::null_mut(),
            compilation: ptr::null_mut(),
            input: SharedTensor::new(api, &plan.operands[0]).context("NNAPI input")?,
            outputs: ids
                .iter()
                .map(|&id| SharedTensor::new(api, &plan.operands[id as usize]))
                .collect::<Result<_>>()
                .context("NNAPI output")?,
            plan,
        };
        session.compile(relax, device, ids)?;
        Ok(session)
    }

    fn compile(&mut self, relax: bool, selected: Option<&str>, ids: &[u32]) -> Result<()> {
        let api = self.api;
        // SAFETY: indices and lengths describe live plan slices. The driver
        // validates the graph. Device pointers are borrowed from the system.
        unsafe {
            let mut count = 0;
            check((api._getDeviceCount)(&mut count))?;
            let mut devices = Vec::new();
            for i in 0..count {
                let mut device = ptr::null_mut();
                let mut kind = 0;
                check((api._getDevice)(i, &mut device))?;
                check((api.Device_getType)(device, &mut kind))?;
                if kind == 2 {
                    continue;
                }
                if let Some(selected) = selected {
                    let mut name = ptr::null();
                    check((api.Device_getName)(device, &mut name))?;
                    // NNAPI owns this NUL-terminated name for the device lifetime.
                    if name.is_null() || CStr::from_ptr(name).to_bytes() != selected.as_bytes() {
                        continue;
                    }
                }
                devices.push(device);
            }
            ensure!(!devices.is_empty(), "no accelerator");
            check((api.Model_create)(&mut self.model))?;
            let m = self.model;
            for (i, operand) in self.plan.operands.iter().enumerate() {
                let dims = &operand.dims;
                ensure!(dims.len() <= 4);
                let ty = OperandType {
                    kind: operand.kind,
                    rank: dims.len() as u32,
                    dims: if dims.is_empty() {
                        ptr::null()
                    } else {
                        dims.as_ptr()
                    },
                    scale: operand.quant.map_or(0., |q| q.scale),
                    zero: operand.quant.map_or(0, |q| i32::from(q.zero)),
                };
                check((api.Model_addOperand)(m, &ty)).with_context(|| format!("operand {i}"))?;
                if let Some((axis, scales)) = &operand.channels {
                    let params = ChannelScales {
                        axis: *axis,
                        count: scales.len() as u32,
                        scales: scales.as_ptr(),
                    };
                    check((api.Model_setOperandSymmPerChannelQuantParams)(
                        m, i as i32, &params,
                    ))
                    .with_context(|| format!("per-channel filter {i}"))?;
                }
                if !operand.data.is_empty() {
                    check((api.Model_setOperandValue)(
                        m,
                        i as i32,
                        operand.data.as_ptr().cast(),
                        operand.data.len(),
                    ))?;
                }
            }
            for op in &self.plan.operations {
                check((api.Model_addOperation)(
                    m,
                    op.code,
                    op.inputs.len() as u32,
                    op.inputs.as_ptr(),
                    1,
                    &op.output,
                ))
                .with_context(|| format!("operation {} at {}", op.code, op.output))?;
            }
            check((api.Model_identifyInputsAndOutputs)(
                m,
                1,
                &0,
                ids.len() as u32,
                ids.as_ptr(),
            ))?;
            check((api.Model_relaxComputationFloat32toFloat16)(m, relax))?;
            check((api.Model_finish)(m)).context("model finish")?;
            if let Some(name) = selected {
                let ops = &self.plan.operations;
                let mut supported = vec![false; ops.len()];
                check((api.Model_getSupportedOperationsForDevices)(
                    m,
                    devices.as_ptr(),
                    devices.len() as u32,
                    supported.as_mut_ptr(),
                ))
                .context("query device support")?;
                let mut missing = std::collections::BTreeMap::new();
                for (op, allowed) in ops.iter().zip(supported) {
                    if !allowed {
                        *missing.entry(op.code).or_insert(0usize) += 1;
                    }
                }
                ensure!(
                    missing.is_empty(),
                    "{name}: unsupported operation counts by NNAPI code: {missing:?} ({} operations total)",
                    ops.len()
                );
            }
            check((api.Compilation_createForDevices)(
                m,
                devices.as_ptr(),
                devices.len() as u32,
                &mut self.compilation,
            ))
            .context("device selection")?;
            // Match the short, latency-sensitive scans used during patrol.
            const FAST_SINGLE_ANSWER: i32 = 1;
            check((api.Compilation_setPreference)(
                self.compilation,
                FAST_SINGLE_ANSWER,
            ))?;
            check((api.Compilation_finish)(self.compilation)).context("compilation")?;
        }
        Ok(())
    }

    pub fn input_mut(&mut self) -> &mut [f32] {
        bytemuck::cast_slice_mut(&mut self.input.mapping[..])
    }

    pub fn run(&mut self) -> Result<&[f32]> {
        self.run_with_timing(None)
    }

    /// Timing requires compilation for exactly one named device.
    pub fn run_with_timing(&mut self, timing: Option<&mut DeviceTiming>) -> Result<&[f32]> {
        self.compute(timing)?;
        Ok(bytemuck::cast_slice(&self.outputs[0].mapping[..]))
    }

    fn bind(&mut self) -> Result<Execution<'_>> {
        let api = self.api;
        let mut handle = ptr::null_mut();
        // SAFETY: these disjoint buffers belong to the borrowed session.
        // The guard also frees a partially bound job on any error.
        unsafe {
            check((api.Execution_create)(self.compilation, &mut handle))?;
            let job = Execution {
                session: self,
                handle,
                event: ptr::null_mut(),
            };
            let input = &job.session.input;
            check((api.Execution_setInputFromMemory)(
                handle,
                0,
                ptr::null(),
                input.handle,
                0,
                input.mapping.len(),
            ))?;
            for (i, output) in job.session.outputs.iter().enumerate() {
                check((api.Execution_setOutputFromMemory)(
                    handle,
                    i as i32,
                    ptr::null(),
                    output.handle,
                    0,
                    output.mapping.len(),
                ))?;
            }
            Ok(job)
        }
    }

    fn compute(&mut self, timing: Option<&mut DeviceTiming>) -> Result<()> {
        let api = self.api;
        let job = self.bind()?;
        let execution = job.handle;
        // SAFETY: the bound execution remains live until compute returns.
        unsafe {
            let Some(timing) = timing else {
                return check((api.Execution_compute)(execution));
            };
            check((api.Execution_setMeasureTiming)(execution, true))
                .context("NNAPI timing requires one selected device")?;
            let start = Instant::now();
            check((api.Execution_compute)(execution))?;
            let compute = start.elapsed();
            let duration = |code| -> Result<Option<Duration>> {
                let mut ns = 0;
                check((api.Execution_getDuration)(execution, code, &mut ns))?;
                Ok((ns != u64::MAX).then(|| Duration::from_nanos(ns)))
            };
            *timing = DeviceTiming {
                hardware: duration(0)?,
                driver: duration(1)?,
                compute,
            };
        }
        Ok(())
    }
}

/// A detector taking NHWC image bytes. Only feature extraction runs on
/// the device. Scores and box distributions use the original CPU tape.
pub struct AcceleratedDetector {
    device: Accelerator,
    partition: Partition,
    session: Session,
    failed: bool,
}

impl AcceleratedDetector {
    pub fn load_on(
        model: Model,
        threads: usize,
        relaxed: bool,
        device: Option<&str>,
    ) -> Result<Self> {
        let (plan, partition) = Partition::detector(&model, relaxed)?;
        let device = Accelerator::open(plan, &partition.outputs, relaxed, device)?;
        // CPU preparation may recenter signed-dot-product biases. Lower
        // the device plan before handing ownership to the CPU session.
        let session = Session::parallel(model, Cpu::detect(), threads)?;
        Ok(Self {
            device,
            partition,
            session,
            failed: false,
        })
    }

    pub fn input_mut(&mut self) -> &mut [u8] {
        &mut self.device.input.mapping
    }

    /// Strict execution for backend comparisons. Driver errors are observable.
    pub fn run(&mut self) -> Result<&[f32]> {
        self.run_with_timing(None)
    }

    /// The optional counters cover the device subgraph only.
    pub fn run_with_timing(&mut self, timing: Option<&mut DeviceTiming>) -> Result<&[f32]> {
        self.device.compute(timing)?;
        Ok(self.partition.decode(&mut self.session, Output::All, |i| {
            &self.device.outputs[i].mapping
        }))
    }

    pub fn is_accelerated(&self) -> bool {
        !self.failed
    }

    /// Patrol retries the current frame on CPU, and never resubmits to a
    /// failing driver. The session-owned input stays valid in both modes.
    pub fn run_or_cpu(&mut self) -> &[f32] {
        self.run_observed(Output::All, |_| {})
    }

    /// The callback marks the boundary between a successful device call
    /// and CPU decoding, or the start of CPU inference after a failure.
    pub fn run_observed(&mut self, mode: Output, submitted: impl FnOnce(bool)) -> &[f32] {
        let success = !self.failed && self.device.compute(None).is_ok();
        submitted(success);
        self.decode(mode, success)
    }

    /// Submit this detector first and do independent work before waiting.
    /// None means no work was launched and the caller may use the synchronous
    /// path. A failed completion retries the detector on CPU, never the work.
    pub fn run_during<T>(
        &mut self,
        mode: Output,
        work: impl FnOnce() -> T,
        resolved: impl FnOnce(bool),
    ) -> Option<(T, &[f32])> {
        if self.failed {
            return None;
        }
        let (value, success) = {
            let mut job = self.device.bind().ok()?;
            job.start().ok()?;
            let value = work();
            (value, job.wait().is_ok())
        };
        resolved(success);
        Some((value, self.decode(mode, success)))
    }

    fn decode(&mut self, mode: Output, success: bool) -> &[f32] {
        if success {
            return self
                .partition
                .decode(&mut self.session, mode, |i| &self.device.outputs[i].mapping);
        }
        self.failed = true;
        self.partition
            .retry(&mut self.session, &self.device.input.mapping, mode)
    }
}

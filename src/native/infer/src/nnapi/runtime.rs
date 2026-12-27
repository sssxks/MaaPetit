use super::{MAGIC, Plan};
use anyhow::{Context, Result, ensure};
use std::{ffi::c_void, ptr, sync::LazyLock};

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
    Device_getType(Handle,*mut i32)->i32;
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
    Execution_setInput(Handle,i32,*const OperandType,*const c_void,usize)->i32;
    Execution_setOutput(Handle,i32,*const OperandType,*mut c_void,usize)->i32;
    Execution_compute(Handle)->i32;
    Execution_free(Handle)->();
}

fn check(status: i32) -> Result<()> {
    ensure!(status == 0, "NNAPI status {status}");
    Ok(())
}

// Android binder workers can outlive the last model. Keep the library and
// its dispatch table loaded for the process lifetime, including between runs.
static API: LazyLock<Result<Api>> = LazyLock::new(Api::load);

/// A synchronous single-image execution on non-CPU Android devices.
pub struct Accelerator {
    api: &'static Api,
    model: Handle,
    compilation: Handle,
    // NNAPI may borrow large constant buffers until the model is freed.
    plan: Plan,
    input: Vec<f32>,
    output: Vec<f32>,
}

// SAFETY: NNAPI models and compilations have no thread affinity. Only
// finished handles leave load(), and no execution survives a synchronous run.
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

impl Accelerator {
    pub fn load(bytes: &[u8], shape: [u32; 4], relax: bool) -> Result<Self> {
        let plan = if let Some(data) = bytes.strip_prefix(MAGIC) {
            let (plan, rest): (Plan, _) = postcard::take_from_bytes(data)?;
            ensure!(
                rest.is_empty() && !plan.operations.is_empty(),
                "invalid NNAPI plan"
            );
            plan
        } else {
            Plan::from_int8(crate::Model::load(bytes)?)?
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
        let len = shape
            .into_iter()
            .try_fold(1usize, |a, b| a.checked_mul(b as usize))
            .context("image too large")?;
        ensure!((1..=16_777_216).contains(&len));
        let mut session = Self {
            api: API.as_ref().map_err(|e| anyhow::anyhow!("{e:#}"))?,
            model: ptr::null_mut(),
            compilation: ptr::null_mut(),
            plan,
            input: vec![0.; len],
            output: vec![0.; len],
        };
        session.compile(relax)?;
        Ok(session)
    }

    fn compile(&mut self, relax: bool) -> Result<()> {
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
                if kind != 2 {
                    devices.push(device);
                }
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
            let last = self.plan.operands.len() as u32 - 1;
            check((api.Model_identifyInputsAndOutputs)(m, 1, &0, 1, &last))?;
            check((api.Model_relaxComputationFloat32toFloat16)(m, relax))?;
            check((api.Model_finish)(m)).context("model finish")?;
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
        &mut self.input
    }

    pub fn run(&mut self) -> Result<&[f32]> {
        let api = self.api;
        let mut execution = ptr::null_mut();
        // SAFETY: both disjoint buffers remain live until synchronous compute
        // returns and the execution is freed, including on binding failures.
        unsafe {
            check((api.Execution_create)(self.compilation, &mut execution))?;
            let result = (|| {
                check((api.Execution_setInput)(
                    execution,
                    0,
                    ptr::null(),
                    self.input.as_ptr().cast(),
                    self.input.len() * 4,
                ))?;
                check((api.Execution_setOutput)(
                    execution,
                    0,
                    ptr::null(),
                    self.output.as_mut_ptr().cast(),
                    self.output.len() * 4,
                ))?;
                check((api.Execution_compute)(execution))
            })();
            (api.Execution_free)(execution);
            result?;
        }
        Ok(&self.output)
    }
}

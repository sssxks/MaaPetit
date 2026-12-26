use super::*;
use std::{
    mem::ManuallyDrop,
    sync::{
        Arc,
        mpsc::{RecvTimeoutError, SyncSender, sync_channel},
    },
    time::Instant,
};
use windows::Win32::System::{
    Com::{
        BLOB,
        StructuredStorage::{PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0},
    },
    Variant::VT_BLOB,
};
use windows_core::{ComObject, GUID, HRESULT, Ref, implement};

// windows-implement supplies the agile COM identity and atomic reference count.
// The system holds a reference until completion, even if our receiver times out.
// No Python object, apartment-bound interface or stream lives in this callback.
#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Completion {
    done: SyncSender<()>,
    iid: GUID,
    variant: ManuallyDrop<PROPVARIANT>,
    _params: Arc<AUDIOCLIENT_ACTIVATION_PARAMS>,
}

impl IActivateAudioInterfaceCompletionHandler_Impl for Completion_Impl {
    fn ActivateCompleted(
        &self,
        _: Ref<'_, IActivateAudioInterfaceAsyncOperation>,
    ) -> windows_core::Result<()> {
        let _ = self.done.try_send(());
        Ok(())
    }
}

impl Completion {
    fn new(pid: NonZeroU32, done: SyncSender<()>) -> Self {
        let params = Arc::new(AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                    TargetProcessId: pid.get(),
                    ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
                },
            },
        });
        // Arc::as_ptr stays valid when Completion moves into the COM allocation.
        // The input-only BLOB borrows this storage. Suppress PROPVARIANT::drop
        // (PropVariantClear would free it with the COM allocator).
        let blob = BLOB {
            cbSize: size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
            pBlobData: Arc::as_ptr(&params).cast_mut().cast(),
        };
        let variant = ManuallyDrop::new(PROPVARIANT {
            Anonymous: PROPVARIANT_0 {
                Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                    vt: VT_BLOB,
                    Anonymous: PROPVARIANT_0_0_0 { blob },
                    ..Default::default()
                }),
            },
        });
        Self {
            done,
            iid: IAudioClient::IID,
            variant,
            _params: params,
        }
    }
}

pub(super) fn activate(
    pid: NonZeroU32,
    timeout: Duration,
    mut stopped: impl FnMut() -> bool,
) -> Result<IAudioClient> {
    let (done, receiver) = sync_channel(1);
    let handler = ComObject::new(Completion::new(pid, done));
    // SAFETY: all input pointers are static or kept stable by the COM object.
    let operation = unsafe {
        api::activate(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &handler.iid,
            &handler.variant,
            &handler.as_interface::<IActivateAudioInterfaceCompletionHandler>(),
        )
    }
    .at("ActivateAudioInterfaceAsync(process loopback)")?;
    let start = Instant::now();
    loop {
        match receiver.recv_timeout(Duration::from_millis(20)) {
            Ok(()) => break,
            Err(RecvTimeoutError::Disconnected) => {
                return Err("process loopback activation disconnected".into());
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        if stopped() {
            return Err("stopped while activating process loopback".into());
        }
        if start.elapsed() >= timeout {
            return Err("process loopback activation timed out".into());
        }
    }
    let mut status = HRESULT::default();
    let mut unknown = None;
    // SAFETY: the operation completed and both out parameters are valid.
    unsafe { operation.GetActivateResult(&mut status, &mut unknown) }.at("GetActivateResult")?;
    status.ok().at("process loopback activation")?;
    unknown
        .ok_or("process loopback activation returned no interface")?
        .cast()
        .at("QueryInterface(IAudioClient)")
}

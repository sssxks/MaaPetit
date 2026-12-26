use super::*;
use windows::Win32::Media::{
    KernelStreaming::{KSDATAFORMAT_SUBTYPE_PCM, WAVE_FORMAT_EXTENSIBLE},
    Multimedia::{KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, WAVE_FORMAT_IEEE_FLOAT},
};

pub(super) const PROCESS_FORMAT: WAVEFORMATEX = WAVEFORMATEX {
    wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
    nChannels: 2,
    nSamplesPerSec: 48_000,
    nAvgBytesPerSec: 384_000,
    nBlockAlign: 8,
    wBitsPerSample: 32,
    cbSize: 0,
};

#[derive(Clone, Copy, Debug)]
pub struct MixFormat {
    pub rate: NonZeroU32,
    pub channels: u16,
    pub sample: SampleFormat,
    pub block_align: u16,
}

impl MixFormat {
    /// Safety: `wave` must point to a WAVEFORMATEX followed by the advertised
    /// extension (GetMixFormat), or a standalone format with cbSize == 0.
    pub(super) unsafe fn parse(wave: *const WAVEFORMATEX) -> Result<Self> {
        // SAFETY: the caller guarantees a readable packed header.
        let Some(header) = (unsafe { wave.as_ref() }) else {
            return Err("invalid mix format".into());
        };
        let float = match header.wFormatTag as u32 {
            WAVE_FORMAT_PCM => false,
            WAVE_FORMAT_IEEE_FLOAT => true,
            WAVE_FORMAT_EXTENSIBLE => {
                const EXTRA: usize = size_of::<WAVEFORMATEXTENSIBLE>() - size_of::<WAVEFORMATEX>();
                let size = header.cbSize;
                if usize::from(size) < EXTRA {
                    return Err(format!(
                        "truncated extensible mix format (cbSize {size} < {EXTRA})"
                    ));
                }
                // SAFETY: checked cbSize before accessing the packed extension.
                let guid = unsafe { (*wave.cast::<WAVEFORMATEXTENSIBLE>()).SubFormat };
                if guid == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT {
                    true
                } else if guid == KSDATAFORMAT_SUBTYPE_PCM {
                    false
                } else {
                    return Err(format!("unsupported mix subformat {{{guid:?}}}"));
                }
            }
            tag => return Err(format!("unsupported mix format tag {tag}")),
        };
        let rate = NonZeroU32::new(header.nSamplesPerSec).ok_or("invalid mix format")?;
        let channels = header.nChannels;
        let block_align = header.nBlockAlign;
        if channels == 0 || block_align == 0 {
            return Err("invalid mix format".into());
        }
        let bits = header.wBitsPerSample;
        let sample = match (float, bits) {
            (true, 32) => SampleFormat::Float32,
            (true, 64) => SampleFormat::Float64,
            (false, 16) => SampleFormat::Pcm16,
            (false, 24) => SampleFormat::Pcm24,
            (false, 32) => SampleFormat::Pcm32,
            _ => {
                let kind = if float { "float" } else { "PCM" };
                return Err(format!("unsupported mix sample type: {bits}-bit {kind}"));
            }
        };
        if channels.checked_mul(bits / 8) != Some(block_align) {
            return Err(format!(
                "unsupported mix layout: {channels} ch x {bits} bit in {block_align}-byte frames"
            ));
        }
        Ok(Self {
            rate,
            channels,
            sample,
            block_align,
        })
    }
}

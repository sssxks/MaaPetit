use super::*;
use windows::Win32::Media::{
    KernelStreaming::WAVE_FORMAT_EXTENSIBLE, Multimedia::WAVE_FORMAT_IEEE_FLOAT,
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
        let rate = NonZeroU32::new(header.nSamplesPerSec).ok_or("invalid mix format")?;
        let channels = header.nChannels;
        let block_align = header.nBlockAlign;
        let extra = header.cbSize;
        let subtype = if header.wFormatTag as u32 == WAVE_FORMAT_EXTENSIBLE
            && usize::from(extra) >= size_of::<WAVEFORMATEXTENSIBLE>() - size_of::<WAVEFORMATEX>()
        {
            // SAFETY: checked cbSize before accessing the packed extension.
            let guid = unsafe { (*wave.cast::<WAVEFORMATEXTENSIBLE>()).SubFormat };
            Some(guid.to_u128())
        } else {
            None
        };
        let sample = SampleFormat::from_wave(
            header.wFormatTag,
            channels,
            header.wBitsPerSample,
            block_align,
            extra,
            subtype,
        )?;
        Ok(Self {
            rate,
            channels,
            sample,
            block_align,
        })
    }
}

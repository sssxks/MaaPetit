/// Packed little-endian samples, interleaved by channel.
#[derive(Clone, Copy, Debug)]
pub enum SampleFormat {
    Pcm16,
    Pcm24,
    Pcm32,
    Float32,
    Float64,
}

impl SampleFormat {
    /// Decode complete frames into reusable storage. Clipping belongs after resampling.
    pub fn decode_mono(
        self,
        raw: &[u8],
        channels: usize,
        frames: usize,
        out: &mut Vec<f64>,
    ) -> Result<(), &'static str> {
        match self {
            Self::Pcm16 => decode(raw, channels, frames, out, |b| {
                i16::from_le_bytes(b) as f64 / 32768.0
            }),
            Self::Pcm24 => decode(raw, channels, frames, out, |[a, b, c]| {
                i32::from_le_bytes([0, a, b, c]) as f64 / 2147483648.0
            }),
            Self::Pcm32 => decode(raw, channels, frames, out, |b| {
                i32::from_le_bytes(b) as f64 / 2147483648.0
            }),
            Self::Float32 => decode(raw, channels, frames, out, |b| f32::from_le_bytes(b) as f64),
            Self::Float64 => decode(raw, channels, frames, out, f64::from_le_bytes),
        }
    }
}

fn decode<const N: usize>(
    raw: &[u8],
    channels: usize,
    frames: usize,
    out: &mut Vec<f64>,
    sample: impl Fn([u8; N]) -> f64,
) -> Result<(), &'static str> {
    let (samples, _) = raw.as_chunks::<N>();
    if channels == 0 || frames > samples.len() / channels {
        return Err("invalid channel count or truncated audio packet");
    }
    let samples = &samples[..frames * channels];
    out.clear();
    out.extend(samples.chunks_exact(channels).map(|frame| {
        if let [a, b] = frame {
            return (sample(*a) + sample(*b)) * 0.5;
        }
        if let [a] = frame {
            return sample(*a);
        }
        frame.iter().copied().map(&sample).sum::<f64>() / channels as f64
    }));
    Ok(())
}

#[test]
fn packed_pcm24_keeps_sign_and_frame_boundaries() {
    let raw = [0, 0, 128, 255, 255, 127, 0, 0, 64, 0, 0, 0];
    let mut out = Vec::new();
    SampleFormat::Pcm24
        .decode_mono(&raw, 2, 2, &mut out)
        .unwrap();
    assert_eq!(out, [-1.0 / 16777216.0, 0.25]);
    assert!(
        SampleFormat::Pcm24
            .decode_mono(&raw[..11], 2, 2, &mut out)
            .is_err()
    );
}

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
    pub fn packed(bits: u16, float: bool) -> Option<Self> {
        match (float, bits) {
            (true, 32) => Some(Self::Float32),
            (true, 64) => Some(Self::Float64),
            (false, 16) => Some(Self::Pcm16),
            (false, 24) => Some(Self::Pcm24),
            (false, 32) => Some(Self::Pcm32),
            _ => None,
        }
    }

    pub fn is_float(self) -> bool {
        matches!(self, Self::Float32 | Self::Float64)
    }

    /// Validate the layout of a packed WAVE frame before decoding any data.
    /// The extensible subtype is the full GUID in canonical integer order.
    pub fn from_wave(
        tag: u16,
        channels: u16,
        bits: u16,
        block_align: u16,
        extra: u16,
        subtype: Option<u128>,
    ) -> Result<Self, String> {
        const PCM: u128 = 0x00000001_0000_0010_8000_00aa00389b71;
        const FLOAT: u128 = 0x00000003_0000_0010_8000_00aa00389b71;
        let float = match tag {
            1 => false,
            3 => true,
            0xfffe => match subtype {
                _ if extra < 22 => {
                    return Err(format!(
                        "truncated extensible mix format (cbSize {extra} < 22)"
                    ));
                }
                Some(PCM) => false,
                Some(FLOAT) => true,
                Some(guid) => {
                    let hex = format!("{guid:032X}");
                    return Err(format!(
                        "unsupported mix subformat {{{}-{}-{}-{}-{}}}",
                        &hex[..8],
                        &hex[8..12],
                        &hex[12..16],
                        &hex[16..20],
                        &hex[20..]
                    ));
                }
                None => return Err("missing mix subformat".into()),
            },
            _ => return Err(format!("unsupported mix format tag {tag}")),
        };
        if channels == 0 || block_align == 0 {
            return Err("invalid mix format".into());
        }
        let sample = Self::packed(bits, float).ok_or_else(|| {
            let kind = if float { "float" } else { "PCM" };
            format!("unsupported mix sample type: {bits}-bit {kind}")
        })?;
        if channels.checked_mul(bits / 8) != Some(block_align) {
            return Err(format!(
                "unsupported mix layout: {channels} ch x {bits} bit in {block_align}-byte frames"
            ));
        }
        Ok(sample)
    }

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

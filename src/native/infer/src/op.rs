//! Portable operations. Tensor IDs are positions in a topologically sorted tape.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub(crate) struct Step {
    pub name: String,
    pub inputs: Vec<usize>,
    pub op: Op,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub(crate) struct Quant {
    pub scale: f32,
    pub zero: u8,
}

impl Quant {
    pub fn validate(self) -> Result<()> {
        ensure!(
            self.scale.is_finite() && self.scale > 0.,
            "invalid quantization scale"
        );
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Linear {
    pub lo: usize,
    pub hi: usize,
    pub mix: f32,
}

/// Four sides, each represented by 16 quantized logits per spatial location.
#[derive(Serialize, Deserialize)]
pub(crate) struct Projection {
    pub levels: Vec<Quant>,
    pub probability: Quant,
    pub kernel: [i8; 16],
    pub bias: i32,
    pub scale: f32,
    pub zero: u8,
    #[serde(skip)]
    pub exp: Vec<f32>,
}

/// One signed 3x3 kernel per channel. Weights are ordered [kernel row, column, channel].
#[derive(Serialize, Deserialize)]
pub(crate) struct Depthwise {
    pub stride: usize,
    pub input_zero: u8,
    pub zero: u8,
    #[serde(with = "serde_bytes")]
    pub weights: Vec<u8>,
    pub bias: Vec<i32>,
    pub scale: Vec<f32>,
}

impl Depthwise {
    pub(crate) fn validate(&self, channels: usize, taps: usize) -> Result<()> {
        ensure!(
            (1..=4096).contains(&channels)
                && matches!(self.stride, 1 | 2)
                && self.weights.len() == taps * channels
                && self.bias.len() == channels
                && self.scale.len() == channels,
            "invalid depthwise geometry"
        );
        ensure!(
            self.scale.iter().all(|s| s.is_finite() && *s > 0.)
                && self
                    .bias
                    .iter()
                    .all(|v| v.unsigned_abs() <= i32::MAX as u32 - taps as u32 * 255 * 128),
            "invalid depthwise parameters"
        );
        Ok(())
    }
}

/// Weights are interleaved by groups of 16 outputs and 4 input bytes.
/// The bias accounts for the input zero point with *unsigned* activations.
/// Both the scalar implementation and dot-product kernels use this format.
#[derive(Serialize, Deserialize)]
pub(crate) struct Conv {
    pub channels: usize,
    pub outputs: usize,
    pub kernel: usize,
    pub stride: usize,
    pub pad_value: u8,
    pub zero: u8,
    #[serde(with = "serde_bytes")]
    pub weights: Vec<u8>,
    pub bias: Vec<i32>,
    pub scale: Vec<f32>,
    #[serde(with = "serde_bytes")]
    pub activation: Vec<u8>,
}

impl Conv {
    pub fn depth(&self) -> usize {
        (self.channels * self.kernel * self.kernel).next_multiple_of(4)
    }

    pub fn validate(&self) -> Result<()> {
        self.validate_packed(4096)
    }

    pub fn validate_dense(&self) -> Result<()> {
        ensure!(
            self.kernel == 1
                && self.stride == 1
                && self.activation.is_empty()
                && self.pad_value == 128
                && self.zero == 0,
            "invalid dense projection"
        );
        self.validate_packed(65536)
    }

    fn validate_packed(&self, max_outputs: usize) -> Result<()> {
        ensure!(
            (1..=4096).contains(&self.channels) && (1..=max_outputs).contains(&self.outputs),
            "invalid channels"
        );
        ensure!(
            matches!(self.kernel, 1 | 3) && matches!(self.stride, 1 | 2),
            "invalid convolution geometry"
        );
        let n = self.outputs.next_multiple_of(16);
        ensure!(
            self.weights.len() == n * self.depth() && self.scale.len() == n && self.bias.len() == n,
            "packed weight dimensions"
        );
        ensure!(
            self.scale.iter().all(|s| s.is_finite() && *s > 0.),
            "invalid multiplier"
        );
        ensure!(
            matches!(self.activation.len(), 0 | 256),
            "invalid activation table"
        );
        // The worst case dot product plus bias must fit both scalar and SIMD accumulators.
        let bound = self.depth() as i64 * 128 * 256;
        ensure!(
            self.bias
                .iter()
                .all(|&v| i64::from(v).abs() + bound <= i64::from(i32::MAX)),
            "convolution may overflow i32"
        );
        Ok(())
    }
}

#[derive(Serialize, Deserialize, Clone, Copy)]
pub(crate) enum Binary {
    Add,
    Sub,
    Mul,
    Div,
}

#[derive(Serialize, Deserialize)]
pub(crate) enum Op {
    Input(Vec<usize>),
    Constant {
        dims: Vec<usize>,
        data: Vec<f32>,
    },
    Quantize(Quant),
    Dequantize(Quant),
    Conv(Box<Conv>),
    Lookup(#[serde(with = "serde_bytes")] Vec<u8>),
    QuantAdd([Quant; 3]),
    Concat {
        axis: usize,
        tables: Vec<Vec<u8>>,
    },
    MaxPool {
        size: usize,
    },
    // One zero extent may be inferred from the source volume.
    Reshape(Vec<usize>),
    Transpose(Vec<usize>),
    GatherRows {
        dims: Vec<usize>,
        indices: Vec<usize>,
    },
    // A zero extent preserves the full source axis, starting at zero.
    Slice {
        start: Vec<usize>,
        dims: Vec<usize>,
    },
    Resize {
        height: usize,
        width: usize,
    },
    PadLast(usize),
    Softmax(usize),
    Sigmoid,
    Binary(Binary),
    Sample {
        rows: Vec<Linear>,
        cols: Vec<Linear>,
        quant: Quant,
    },
    Distribution(Box<Projection>),
    Depthwise(Box<Depthwise>),
    Upsample2x,
    MaxPool2x2,
    GlobalMean([Quant; 2]),
    SpatialDepthwise {
        filter: Box<Depthwise>,
        kernel: [usize; 2],
        stride_x: usize,
    },
    ChannelScale([Quant; 3]),
    Mean3x2([Quant; 2]),
    MatMul,
    Dense(Box<Conv>),
    LayerNorm {
        epsilon: f32,
        gain: Vec<f32>,
        bias: Vec<f32>,
    },
    TextLine(usize),
    #[cfg(feature = "compiler")]
    #[serde(skip)]
    Calibration(Box<crate::compiler::Reference>),
}

impl Op {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Input(_) | Self::TextLine(_) => "Input",
            Self::Constant { .. } => "Constant",
            Self::Quantize(_) => "Quantize",
            Self::Dequantize(_) => "Dequantize",
            Self::Conv(c) if c.kernel == 1 => "Conv1x1",
            Self::Conv(_) => "Conv3x3",
            Self::Lookup(_) => "Lookup",
            Self::QuantAdd(_) => "QuantAdd",
            Self::Concat { .. } => "Concat",
            Self::MaxPool { .. } | Self::MaxPool2x2 => "MaxPool",
            Self::ChannelScale(_) => "ChannelScale",
            Self::Mean3x2(_) => "AveragePool3x2",
            Self::GlobalMean(_) => "GlobalAveragePool",
            Self::Reshape(_) => "Reshape",
            Self::Transpose(_) => "Transpose",
            Self::GatherRows { .. } => "Gather",
            Self::Slice { .. } => "Slice",
            Self::Resize { .. } => "Resize",
            Self::PadLast(_) => "Pad",
            Self::LayerNorm { .. } => "LayerNorm",
            Self::Dense(_) => "DenseInt8",
            Self::MatMul => "MatMul",
            Self::Softmax(_) => "Softmax",
            Self::Sigmoid => "Sigmoid",
            Self::Binary(_) => "Binary",
            Self::Sample { .. } => "Sample",
            Self::Distribution(_) => "Distribution",
            Self::Depthwise(_) => "Depthwise3x3",
            Self::SpatialDepthwise { kernel: [1, 7], .. } => "Depthwise1x7",
            Self::SpatialDepthwise { kernel: [7, 7], .. } => "Depthwise7x7",
            Self::SpatialDepthwise { .. } => "Depthwise3x3",
            Self::Upsample2x => "Upsample2x",
            #[cfg(feature = "compiler")]
            Self::Calibration(_) => "Calibration",
        }
    }
}

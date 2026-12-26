use super::node::Attributes;
use crate::op::{Conv, Quant};
use crate::shape::elements;
use anyhow::{Context, Result, ensure};
use onnx_rs::ast::{DataType, Node, TensorProto};
use std::borrow::Cow;
use std::collections::HashMap;

pub(super) type Weights<'a> = HashMap<&'a str, &'a TensorProto<'a>>;

pub(super) fn dimensions(raw: &[i64]) -> Result<Vec<usize>> {
    raw.iter()
        .map(|&n| usize::try_from(n).context("negative dimension"))
        .collect()
}

pub(super) fn floats<'a>(t: &'a TensorProto<'_>) -> Result<Cow<'a, [f32]>> {
    let data = match t.data_type() {
        DataType::Float => t.as_f32().context("missing floats")?,
        DataType::Float16 => {
            let raw = t.as_raw().context("expected raw FP16 weights")?;
            let (pairs, tail) = raw.as_chunks::<2>();
            ensure!(tail.is_empty(), "truncated FP16 data");
            Cow::Owned(
                pairs
                    .iter()
                    .map(|&v| half::f16::from_le_bytes(v).to_f32())
                    .collect(),
            )
        }
        _ => anyhow::bail!("expected floating point tensor"),
    };
    let n = elements(&dimensions(t.dims())?)?;
    ensure!(data.len() == n, "invalid float tensor length");
    Ok(data)
}

pub(super) struct Params<'a> {
    pub integers: &'a HashMap<&'a str, Vec<i64>>,
    pub node: &'a Node<'a>,
    pub weights: &'a Weights<'a>,
}

impl<'a> Params<'a> {
    pub fn get(&self, index: usize) -> Result<&'a TensorProto<'a>> {
        let name = self.node.input.get(index).context("missing input")?;
        self.weights
            .get(name)
            .copied()
            .with_context(|| format!("expected constant {name}"))
    }

    pub fn ints(&self, index: usize) -> Result<Cow<'a, [i64]>> {
        if let Some(key) = self.node.input.get(index)
            && let Some(values) = self.integers.get(key)
        {
            return Ok(Cow::Borrowed(values));
        }
        let t = self.get(index)?;
        ensure!(t.data_type() == DataType::Int64, "expected int64");
        t.as_i64().context("missing integers")
    }

    pub fn int_scalar(&self, index: usize) -> Result<i64> {
        let data = self.ints(index)?;
        ensure!(data.len() == 1, "expected scalar integer");
        Ok(data[0])
    }
    pub fn floats(&self, index: usize) -> Result<Cow<'a, [f32]>> {
        floats(self.get(index)?)
    }

    pub fn bytes(&self, index: usize, kind: DataType) -> Result<Cow<'a, [u8]>> {
        let t = self.get(index)?;
        ensure!(t.data_type() == kind, "expected {kind:?} in {}", t.name());
        let len = elements(&dimensions(t.dims())?)?;
        if let Some(raw) = t.as_raw() {
            ensure!(raw.len() == len, "invalid byte payload");
            return Ok(Cow::Borrowed(raw));
        }
        let v = t.as_i32().context("missing byte payload")?;
        let range = if kind == DataType::Int8 {
            -128..=127
        } else {
            0..=255
        };
        ensure!(
            v.len() == len && v.iter().all(|n| range.contains(n)),
            "invalid byte payload"
        );
        Ok(Cow::Owned(v.iter().map(|&n| n as u8).collect()))
    }

    pub fn quant(&self, index: usize) -> Result<Quant> {
        let scale = self.floats(index)?;
        let zero = self.bytes(index + 1, DataType::Uint8)?;
        ensure!(
            scale.len() == 1 && zero.len() == 1,
            "expected per-tensor activations"
        );
        let q = Quant {
            scale: scale[0],
            zero: zero[0],
        };
        q.validate()?;
        Ok(q)
    }

    // Lower the channels_last variant produced by the ORT layout pass.
    // Source kernels remain OIHW, even though activations are NHWC.
    pub fn conv(&self) -> Result<Conv> {
        let node = self.node;
        let x = self.quant(1)?;
        let y = self.quant(6)?;
        let dims = dimensions(self.get(3)?.dims())?;
        let &[outputs, channels, kernel, width] = dims.as_slice() else {
            anyhow::bail!("expected OIHW")
        };
        ensure!(
            (1..=4096).contains(&outputs) && (1..=4096).contains(&channels),
            "invalid channels"
        );
        ensure!(
            kernel == width && matches!(kernel, 1 | 3),
            "expected 1x1 or 3x3 kernel"
        );
        let k = kernel as i64;
        let pad = k / 2;
        let strides = node.list("strides").unwrap_or(&[1, 1]);
        ensure!(
            matches!(strides, [1, 1] | [2, 2])
                && node.int("group", 1) == 1
                && node.int("channels_last", 0) == 1
                && node.list("dilations").is_none_or(|d| d == [1, 1])
                && node.list("kernel_shape").is_none_or(|d| d == [k, k])
                && node.string("auto_pad", b"NOTSET") == b"NOTSET"
                && node.list("pads").unwrap_or(&[0; 4]) == [pad; 4],
            "unsupported convolution geometry"
        );
        let w = self.bytes(3, DataType::Int8)?;
        let scales = self.floats(4)?;
        let zero = self.bytes(5, DataType::Int8)?;
        ensure!(
            zero.iter().all(|&v| v == 0) && scales.len() == outputs && zero.len() == outputs,
            "expected symmetric per-channel weights"
        );
        let raw_bias = if node.input.len() == 9 {
            let t = self.get(8)?;
            ensure!(t.data_type() == DataType::Int32, "expected int32 bias");
            t.as_i32().context("missing bias")?
        } else {
            Cow::Owned(vec![0; outputs])
        };
        ensure!(raw_bias.len() == outputs, "invalid bias length");
        pack(
            [outputs, channels, kernel, strides[0] as usize],
            &w,
            &raw_bias,
            &scales,
            x,
            y,
        )
    }
}

// Both imported QLinearConv and native quantization start from OIHW.
pub(super) fn pack(
    [outputs, channels, kernel, stride]: [usize; 4],
    w: &[u8],
    raw_bias: &[i32],
    scales: &[f32],
    x: Quant,
    y: Quant,
) -> Result<Conv> {
    let n = outputs.next_multiple_of(16);
    let depth = (channels * kernel * kernel).next_multiple_of(4);
    let mut weights = vec![0; n * depth];
    let mut bias = vec![0; n];
    let mut scale = vec![1.; n];
    for o in 0..outputs {
        let mut sum = 0i32;
        for xy in 0..kernel * kernel {
            for c in 0..channels {
                let v = w[(o * channels + c) * kernel * kernel + xy];
                let p = xy * channels + c;
                let index = (o / 16) * depth * 16 + (p / 4) * 64 + (o % 16) * 4 + p % 4;
                weights[index] = v;
                sum += v as i8 as i32;
            }
        }
        bias[o] = raw_bias[o]
            .checked_sub(sum * i32::from(x.zero))
            .context("bias overflow")?;
        scale[o] = x.scale * scales[o] / y.scale;
    }
    Ok(Conv {
        channels,
        outputs,
        kernel,
        stride,
        pad_value: x.zero,
        zero: y.zero,
        weights,
        bias,
        scale,
        activation: vec![],
    })
}

pub(super) fn remap(from: Quant, to: Quant) -> Vec<u8> {
    if from == to {
        return vec![];
    }
    (0..=255)
        .map(|i| {
            let f = (i - i32::from(from.zero)) as f32 * from.scale / to.scale;
            (f.round_ties_even() + f32::from(to.zero)) as u8
        })
        .collect()
}

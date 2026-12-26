//! Resolve constants and shape expressions before allocating any runtime tensors.
use super::lower::Builder;
use super::node::{Attributes, axis};
use super::params::Params;
use anyhow::{Context, Result, bail, ensure};
use onnx_rs::ast::{DataType, Node};

impl<'a> Builder<'a> {
    pub(super) fn fold(&mut self, n: &'a Node<'a>) -> Result<bool> {
        let &[out] = n.output.as_slice() else {
            return Ok(false);
        };
        if !n.domain.is_empty() {
            return Ok(false);
        }
        let op = n.op_type.as_str();
        if op == "Constant" {
            let t = n
                .attribute
                .iter()
                .find(|a| a.name == "value")
                .and_then(|a| a.t.as_ref())
                .context("expected tensor constant")?;
            self.weights.insert(out, t);
            return Ok(true);
        }
        let Some(&key) = n.input.first() else {
            return Ok(false);
        };
        let is_integer = |key: &str| {
            self.integers.contains_key(key)
                || self
                    .weights
                    .get(key)
                    .is_some_and(|t| t.data_type() == DataType::Int64)
        };
        if op == "Identity" || op == "Cast" {
            if op == "Cast" {
                let to = n.int("to", 0);
                ensure!(
                    to == 1
                        && self.weights.get(key).is_some_and(|t| matches!(
                            t.data_type(),
                            DataType::Float16 | DataType::Float
                        )),
                    "expected a floating point initializer cast to FP32"
                );
            }
            if let Some(&t) = self.weights.get(key) {
                self.weights.insert(out, t);
            } else if let Some(v) = self.integers.get(key) {
                self.integers.insert(out, v.clone());
            } else {
                self.ids
                    .insert(out, *self.ids.get(key).context("missing alias")?);
            }
            return Ok(true);
        }
        let p = Params {
            node: n,
            weights: &self.weights,
            integers: &self.integers,
        };
        let result = if op == "Shape" {
            let dims = &self.shapes[*self.ids.get(key).context("expected runtime tensor")?].dims;
            ensure!(
                n.int("start", 0) == 0 && n.int("end", dims.len() as i64) == dims.len() as i64,
                "partial Shape"
            );
            dims.iter().map(|&v| v as i64).collect()
        } else if is_integer(key) {
            let x = p.ints(0)?;
            match op {
                "Squeeze" | "Unsqueeze" => x.into_owned(),
                "Gather" => {
                    ensure!(n.int("axis", 0) == 0, "expected vector gather");
                    p.ints(1)?
                        .iter()
                        .map(|&v| Ok(x[axis(v, x.len())?]))
                        .collect::<Result<_>>()?
                }
                "Slice" => {
                    ensure!(
                        *p.ints(3)? == [0] && (n.input.len() == 4 || *p.ints(4)? == [1]),
                        "expected unit shape slice"
                    );
                    let a = p.int_scalar(1)?;
                    let b = p.int_scalar(2)?;
                    let wrap = |v: i64| {
                        (if v < 0 { x.len() as i64 + v } else { v }).clamp(0, x.len() as i64)
                            as usize
                    };
                    x.get(wrap(a)..wrap(b))
                        .context("reversed shape slice")?
                        .to_vec()
                }
                "Concat" => {
                    ensure!(n.int("axis", 0) == 0, "expected concatenated shape vectors");
                    let mut result = Vec::new();
                    for k in 0..n.input.len() {
                        result.extend_from_slice(&p.ints(k)?);
                    }
                    result
                }
                "Add" | "Sub" | "Mul" | "Div" => {
                    let y = p.ints(1)?;
                    let len = x.len().max(y.len());
                    ensure!(
                        [x.len(), y.len()].iter().all(|&n| n == 1 || n == len),
                        "incompatible shape arithmetic"
                    );
                    (0..len)
                        .map(|j| {
                            let (a, b) = (x[j % x.len()], y[j % y.len()]);
                            match op {
                                "Add" => a.checked_add(b),
                                "Sub" => a.checked_sub(b),
                                "Mul" => a.checked_mul(b),
                                _ => a.checked_div(b),
                            }
                            .context("invalid shape arithmetic")
                        })
                        .collect::<Result<_>>()?
                }
                _ => bail!("unsupported integer operation {op}"),
            }
        } else {
            return Ok(false);
        };
        self.integers.insert(out, result);
        Ok(true)
    }
}

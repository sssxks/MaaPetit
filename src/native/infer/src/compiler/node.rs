use anyhow::{Context, Result, ensure};
use onnx_rs::ast::Node;

pub(super) trait Attributes {
    fn int(&self, name: &str, default: i64) -> i64;
    fn list(&self, name: &str) -> Option<&[i64]>;
    fn float(&self, name: &str, default: f32) -> f32;
    fn string<'b>(&'b self, name: &str, default: &'b [u8]) -> &'b [u8];
}

impl Attributes for Node<'_> {
    fn float(&self, name: &str, default: f32) -> f32 {
        self.attribute
            .iter()
            .find(|a| a.name == name)
            .map_or(default, |a| a.f)
    }
    fn int(&self, name: &str, default: i64) -> i64 {
        self.attribute
            .iter()
            .find(|a| a.name == name)
            .map_or(default, |a| a.i)
    }
    fn list(&self, name: &str) -> Option<&[i64]> {
        self.attribute
            .iter()
            .find(|a| a.name == name)
            .map(|a| a.ints.as_slice())
    }
    fn string<'b>(&'b self, name: &str, default: &'b [u8]) -> &'b [u8] {
        self.attribute
            .iter()
            .find(|a| a.name == name)
            .map_or(default, |a| a.s)
    }
}

pub(super) fn axis(n: i64, rank: usize) -> Result<usize> {
    let d = if n < 0 { rank as i64 + n } else { n };
    ensure!((0..rank as i64).contains(&d), "axis {n} out of range");
    Ok(d as usize)
}

pub(super) fn reshape(src: &[usize], target: &[i64]) -> Result<Vec<usize>> {
    let mut dims = vec![];
    let mut missing = None;
    for (d, &v) in target.iter().enumerate() {
        dims.push(match v {
            -1 => {
                ensure!(missing.replace(d).is_none(), "multiple inferred dims");
                1
            }
            0 => *src.get(d).context("invalid reshape copy")?,
            _ => usize::try_from(v)?,
        });
    }
    if let Some(d) = missing {
        dims[d] = crate::shape::elements(src)? / crate::shape::elements(&dims)?;
    }
    Ok(dims)
}

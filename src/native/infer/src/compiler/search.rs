//! Fish search uses the touch patrol's crop, but takes the same 640×384
//! tensor and returns the same 5040-anchor viewport coordinates as a full scan.
//! Apply the crop before observing activations, including the new head grids.
use crate::Model;
use crate::op::{Binary, Op, Step};
use anyhow::{Result, bail, ensure};

const FULL: usize = 5040;
const SEARCH: usize = FULL / 4;
const LEFT: usize = 64;
const WIDTH: usize = 512;
const HEIGHT: usize = 288;
const W: usize = 320;
const H: usize = 192;

fn grid(width: usize, height: usize, origin: f32) -> (Vec<f32>, Vec<f32>) {
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    let mut strides = Vec::new();
    for stride in [8, 16, 32] {
        for y in 0..height / stride {
            for x in 0..width / stride {
                xs.push(x as f32 + 0.5 + origin / stride as f32);
                ys.push(y as f32 + 0.5);
                strides.push(stride as f32);
            }
        }
    }
    xs.extend(ys);
    (xs, strides)
}

fn step(name: &str, inputs: &[usize], op: Op) -> Step {
    Step {
        name: format!("search.{name}"),
        inputs: inputs.to_vec(),
        op,
    }
}

pub(super) fn crop(model: Model) -> Result<Model> {
    ensure!(
        model.input_shape() == [1, 3, 384, 640] && model.output_shape() == [1, 6, FULL],
        "search requires the 640x384 fish detector"
    );
    let (anchors, strides) = grid(640, 384, 0.);
    let (target, scales) = grid(W, H, (LEFT * W) as f32 / WIDTH as f32);
    let mut original = model.steps.into_iter();
    let mut steps = vec![
        original.next().unwrap(),
        step(
            "crop",
            &[0],
            Op::Slice {
                start: vec![0, 0, 0, LEFT],
                dims: vec![1, 3, HEIGHT, WIDTH],
            },
        ),
        step(
            "resize",
            &[1],
            Op::Resize {
                height: H,
                width: W,
            },
        ),
    ];
    let mut grids = 0;
    let mut levels = 0;
    for mut s in original {
        for i in &mut s.inputs {
            // All users of the original input now consume the resized viewport.
            *i += 2;
        }
        match &mut s.op {
            Op::Constant { dims, data } if *dims == [1, 2, FULL] && *data == anchors => {
                grids += 1;
                dims[2] = SEARCH;
                data.clone_from(&target);
            }
            Op::Constant { dims, data } if *dims == [1, FULL] && *data == strides => {
                levels += 1;
                dims[1] = SEARCH;
                data.clone_from(&scales);
            }
            Op::Reshape(dims) => match dims.as_mut_slice() {
                [1, 64 | 2, n @ (3840 | 960 | 240)] => *n /= 4,
                [1, 4, n @ FULL] | [1, 4, 16, n @ FULL] => *n = SEARCH,
                _ => bail!("unknown fish head reshape {dims:?}"),
            },
            Op::Slice { start, dims } => match dims.as_mut_slice() {
                [1, _, h, w] if start[2..] == [0, 0] && *h % 2 == 0 && *w % 2 == 0 => {
                    *h /= 2;
                    *w /= 2;
                }
                [1, 2, n @ FULL] if start[2] == 0 => *n = SEARCH,
                _ => bail!("unknown fish split {dims:?}"),
            },
            _ => {}
        }
        steps.push(s);
    }
    ensure!(
        (grids, levels) == (2, 1),
        "expected two matching anchor grids and a stride map"
    );
    let head = steps.len() - 1;
    let sx = WIDTH as f32 / W as f32;
    let sy = HEIGHT as f32 / H as f32;
    steps.push(step(
        "ratio",
        &[],
        Op::Constant {
            dims: vec![1, 6, 1],
            data: vec![sx, sy, sx, sy, 1., 1.],
        },
    ));
    steps.push(step("rescale", &[head, head + 1], Op::Binary(Binary::Mul)));
    steps.push(step("pad", &[head + 2], Op::PadLast(FULL - SEARCH)));
    let out = Model::prepare(steps)?;
    ensure!(out.output_shape() == [1, 6, FULL], "invalid search output");
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centers_across_pyramid_levels_are_in_full_viewport_units() {
        let (coords, strides) = grid(W, H, (LEFT * W) as f32 / WIDTH as f32);
        let mut start = 0;
        for step in [8, 16, 32] {
            let end = start + (W / step) * (H / step);
            let stride = step as f32;
            let x = |i: usize| coords[i] * strides[i] * WIDTH as f32 / W as f32;
            let y = |i: usize| coords[i + SEARCH] * strides[i] * HEIGHT as f32 / H as f32;
            let dx = stride * 0.5 * WIDTH as f32 / W as f32;
            let dy = stride * 0.5 * HEIGHT as f32 / H as f32;
            assert_eq!([x(start), y(start)], [LEFT as f32 + dx, dy]);
            assert!((x(end - 1) - (LEFT + WIDTH) as f32 + dx).abs() < 0.0001);
            assert_eq!(y(end - 1), HEIGHT as f32 - dy);
            start = end;
        }
        assert_eq!(start, SEARCH);
    }
}

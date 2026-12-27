use crate::kernels;
use crate::model::Model;
use crate::op::Op;
use crate::shape::{Kind, Shape};
use crate::workers::{Frame, Team};
use anyhow::{Result, ensure};
use std::time::{Duration, Instant};

/// Coordinates of anchors scoring at or below the requested cutoff may
/// be omitted. Scores and coordinates of surviving anchors are unchanged.
#[derive(Clone, Copy)]
pub enum Output {
    All,
    BoxesAbove(f32),
}

/// One reusable execution context. Fill the input before each run.
pub struct Session {
    model: Model,
    cpu: kernels::Cpu,
    arena: Vec<f32>,
    team: Team,
    input_step: usize,
}

/// Borrowed for one callback only. Future steps may reuse this storage.
pub struct Observation<'a> {
    pub index: usize,
    pub name: &'a str,
    pub operation: &'static str,
    pub dims: &'a [usize],
    pub bytes: &'a [u8],
    pub elapsed: Duration,
}

impl Session {
    pub fn new(model: Model) -> Self {
        Self::with_cpu(model, kernels::Cpu::detect())
    }
    pub fn with_cpu(model: Model, cpu: kernels::Cpu) -> Self {
        Self::parallel(model, cpu, 1).expect("single-thread sessions start no threads")
    }
    pub fn parallel(mut model: Model, cpu: kernels::Cpu, threads: usize) -> Result<Self> {
        ensure!((1..=32).contains(&threads), "expected 1..=32 threads");
        let scratch = model
            .steps
            .iter_mut()
            .filter_map(|step| match &mut step.op {
                Op::Conv(c) => {
                    cpu.prepare(c);
                    Some(cpu.scratch(c))
                }
                Op::Dense(c) => {
                    cpu.prepare(c);
                    Some(cpu.tile() * c.depth())
                }
                Op::Distribution(p) => {
                    p.prepare();
                    None
                }
                _ => None,
            })
            .max()
            .unwrap_or(0);
        Ok(Self {
            arena: vec![0.; model.words],
            team: Team::new(threads, scratch)?,
            input_step: 0,
            model,
            cpu,
        })
    }
    #[cfg(feature = "compiler")]
    pub(crate) fn into_model(self) -> Model {
        self.model
    }

    pub fn model(&self) -> &Model {
        &self.model
    }
    /// Change only the spatial layout of a compiled line recognizer. Keep
    /// packed weights, worker scratch and the largest allocated arena.
    pub fn set_text_width(&mut self, width: usize) -> Result<()> {
        ensure!(self.model.is_text_line(), "expected a text recognizer");
        if self.model.input_shape()[3] != width {
            self.model.replan(Op::TextLine(width))?;
            if self.arena.len() < self.model.words {
                self.arena.resize(self.model.words, 0.);
            }
        }
        Ok(())
    }

    pub fn input_mut(&mut self) -> &mut [f32] {
        self.input_step = 0;
        &mut self.arena[..self.model.shapes[0].len()]
    }

    /// Write interleaved RGB directly into the first convolution's input.
    /// The next run or trace skips quantization and layout conversion.
    /// Models with other scales, crops or additional input users need input_mut().
    pub fn rgb_mut(&mut self) -> Option<&mut [u8]> {
        if !matches!(self.model.input_shape(), [1, 3, _, _]) {
            return None;
        }
        self.model.packed_input()?;
        self.input_step = 2;
        let offset = self.model.offsets[2];
        let shape = &self.model.shapes[2];
        let bytes = bytemuck::cast_slice_mut(&mut self.arena[offset..offset + shape.words()]);
        Some(&mut bytes[..shape.len()])
    }

    pub fn run(&mut self) -> &[f32] {
        self.predict(Output::All, None)
    }
    pub fn trace(&mut self, mut observer: impl FnMut(Observation<'_>)) -> &[f32] {
        self.predict(Output::All, Some(&mut observer))
    }

    pub fn predict(
        &mut self,
        output: Output,
        observer: Option<&mut dyn FnMut(Observation<'_>)>,
    ) -> &[f32] {
        match observer {
            Some(observer) => self.execute::<true>(self.schedule(), output, observer),
            None => self.execute::<false>(self.schedule(), output, |_| {}),
        }
    }

    fn schedule(&self) -> impl Iterator<Item = (usize, Option<&'static [u8]>)> + use<> {
        (self.input_step + 1..self.model.steps()).map(|i| (i, None))
    }

    #[cfg(any(target_os = "android", all(feature = "compiler", test)))]
    pub(crate) fn resume<'a>(
        &mut self,
        schedule: impl Iterator<Item = (usize, Option<&'a [u8]>)>,
        output: Output,
    ) -> &[f32] {
        self.execute::<false>(schedule, output, |_| {})
    }

    fn execute<'a, const TRACE: bool>(
        &mut self,
        schedule: impl Iterator<Item = (usize, Option<&'a [u8]>)>,
        output: Output,
        mut observer: impl FnMut(Observation<'_>),
    ) -> &[f32] {
        let mut frame = self.team.frame();
        let model = &self.model;
        for (i, imported) in schedule {
            let step = &model.steps[i];
            let offset = model.offsets[i];
            let shape = &model.shapes[i];
            let words = shape.words();
            if let Some(data) = imported {
                let dst: &mut [u8] =
                    bytemuck::cast_slice_mut(&mut self.arena[offset..offset + words]);
                dst[..shape.len()].copy_from_slice(data);
                continue;
            }
            let start = TRACE.then(Instant::now);
            if !matches!(step.op, Op::Reshape(_)) {
                // The memory planner has proved every live input disjoint from this output.
                let (before, right) = self.arena.split_at_mut(offset);
                let (out, after) = right.split_at_mut(words);
                let src = Inputs {
                    model,
                    ids: &step.inputs,
                    before,
                    after,
                    end: offset + words,
                };
                if let (Output::BoxesAbove(min), Op::Distribution(p)) = (output, &step.op)
                    && let Some(logits) = model.anchor_logits(i)
                {
                    p.selected(
                        &src,
                        src.tensor(logits),
                        min,
                        &mut bytemuck::cast_slice_mut(out)[..shape.len()],
                    );
                } else {
                    dispatch(&mut frame, self.cpu, &step.op, &src, shape, out);
                }
            }
            if let Some(start) = start {
                let elapsed = start.elapsed();
                observer(Observation {
                    index: i,
                    name: &step.name,
                    operation: step.op.label(),
                    dims: &shape.dims,
                    bytes: bytes(shape, &self.arena[offset..offset + words]),
                    elapsed,
                });
            }
        }
        let id = model.steps.len() - 1;
        let base = model.offsets[id];
        &self.arena[base..base + model.shapes[id].len()]
    }
}

fn bytes<'a>(shape: &Shape, words: &'a [f32]) -> &'a [u8] {
    let data = bytemuck::cast_slice(words);
    if shape.kind == Kind::Byte {
        &data[..shape.len()]
    } else {
        data
    }
}

pub(crate) struct Inputs<'a> {
    model: &'a Model,
    ids: &'a [usize],
    before: &'a [f32],
    after: &'a [f32],
    end: usize,
}
impl Inputs<'_> {
    pub fn len(&self) -> usize {
        self.ids.len()
    }
    pub fn dims(&self, i: usize) -> &[usize] {
        &self.model.shapes[self.ids[i]].dims
    }
    fn words(&self, i: usize) -> &[f32] {
        self.tensor(self.ids[i])
    }
    fn tensor(&self, id: usize) -> &[f32] {
        let p = self.model.offsets[id];
        let n = self.model.shapes[id].words();
        if p >= self.end {
            &self.after[p - self.end..][..n]
        } else {
            &self.before[p..p + n]
        }
    }
    pub fn bytes(&self, i: usize) -> &[u8] {
        bytes(&self.model.shapes[self.ids[i]], self.words(i))
    }
}

fn conv(
    frame: &mut Frame<'_>,
    cpu: kernels::Cpu,
    c: &crate::op::Conv,
    x: &[u8],
    dims: &[usize],
    out: &mut [u8],
) {
    let threads = frame.threads();
    let pixels = out.len() / c.outputs;
    if threads == 1 || c.depth() * out.len() < 512 * 1024 || pixels < threads * cpu.tile() {
        cpu.convolve(c, x, dims, 0, out, frame.scratch());
        return;
    }
    let rows = pixels.div_ceil(threads * 4).next_multiple_of(cpu.tile());
    frame.chunks(out, rows * c.outputs, |offset, dst, scratch| {
        cpu.convolve(c, x, dims, offset / c.outputs, dst, scratch);
    });
}

fn dispatch(
    frame: &mut Frame<'_>,
    cpu: kernels::Cpu,
    op: &Op,
    x: &Inputs<'_>,
    shape: &Shape,
    out: &mut [f32],
) {
    let dims = &shape.dims;
    let n = shape.len();
    macro_rules! movement{
        ($func:ident, $($arg:expr),*)=>{
            match shape.kind{
                Kind::Byte=>kernels::$func(x.bytes(0),$($arg),*,&mut bytemuck::cast_slice_mut(out)[..n]),
                Kind::Float=>kernels::$func(x.words(0),$($arg),*,out),
            }
        }
    }
    match op {
        Op::Input(_) | Op::TextLine(_) | Op::Reshape(_) => unreachable!(),
        Op::Constant { data, .. } => out.copy_from_slice(data),
        Op::Quantize(q) => {
            let grain = 65536.max(n.div_ceil(frame.threads() * 4));
            frame.chunks(
                &mut bytemuck::cast_slice_mut(out)[..n],
                grain,
                |i, out, _| {
                    kernels::quantize(&x.words(0)[i..i + out.len()], *q, out);
                },
            );
        }
        Op::Dequantize(q) => kernels::dequantize(x.bytes(0), *q, out),
        Op::Conv(c) => conv(
            frame,
            cpu,
            c,
            x.bytes(0),
            x.dims(0),
            &mut bytemuck::cast_slice_mut(out)[..n],
        ),
        #[cfg(feature = "compiler")]
        Op::Calibration(layer) => layer.run(x.words(0), x.dims(0), out),
        Op::Upsample2x => {
            let channels = dims[3];
            let grain = 16384
                .max(n.div_ceil(frame.threads() * 4))
                .next_multiple_of(channels);
            frame.chunks(
                &mut bytemuck::cast_slice_mut(out)[..n],
                grain,
                |offset, out, _| {
                    kernels::upsample(x.bytes(0), x.dims(0), offset / channels, out);
                },
            );
        }
        Op::Depthwise(c) | Op::SpatialDepthwise { filter: c, .. } => {
            let sx = match op {
                Op::SpatialDepthwise { stride_x, .. } => *stride_x,
                _ => c.stride,
            };
            let channels = dims[3];
            let grain = 8192
                .max(n.div_ceil(frame.threads() * 6))
                .next_multiple_of(channels);
            frame.chunks(
                &mut bytemuck::cast_slice_mut(out)[..n],
                grain,
                |offset, out, _| {
                    kernels::depthwise(c, sx, x.bytes(0), x.dims(0), offset / channels, out);
                },
            );
        }
        Op::Distribution(p) => {
            let grain = 128.max(n.div_ceil(frame.threads() * 8));
            frame.chunks(
                &mut bytemuck::cast_slice_mut(out)[..n],
                grain,
                |offset, out, _| p.run(x, dims[2], offset, out),
            );
        }
        Op::Lookup(table) => {
            kernels::lookup(x.bytes(0), table, &mut bytemuck::cast_slice_mut(out)[..n])
        }
        Op::ChannelScale(q) => {
            let channels = dims[3];
            frame.chunks(
                &mut bytemuck::cast_slice_mut(out)[..n],
                32768usize.next_multiple_of(channels),
                |i, out, _| {
                    kernels::channel_scale(&x.bytes(0)[i..i + out.len()], x.bytes(1), *q, out)
                },
            );
        }
        Op::QuantAdd(q) => {
            frame.chunks(
                &mut bytemuck::cast_slice_mut(out)[..n],
                32768,
                |i, out, _| {
                    let range = i..i + out.len();
                    kernels::add(&x.bytes(0)[range.clone()], &x.bytes(1)[range], *q, out);
                },
            );
        }
        Op::Concat { axis, tables } => {
            let data = bytemuck::cast_slice_mut(out);
            let len = if shape.kind == Kind::Byte { n } else { n * 4 };
            let rows = dims[..*axis].iter().product::<usize>();
            let stride = len / rows;
            let grain = 32768
                .max(len.div_ceil(frame.threads() * 4))
                .next_multiple_of(stride);
            frame.chunks(&mut data[..len], grain, |offset, dst, _| {
                kernels::concat(x, tables, rows, stride, offset / stride, dst);
            });
        }
        Op::MaxPool2x2 => kernels::max_pool2(
            x.bytes(0),
            x.dims(0),
            &mut bytemuck::cast_slice_mut(out)[..n],
        ),
        Op::Mean3x2(q) => kernels::pool3x2(
            x.bytes(0),
            x.dims(0),
            *q,
            &mut bytemuck::cast_slice_mut(out)[..n],
        ),
        Op::GlobalMean(q) => {
            kernels::global_mean(x.bytes(0), *q, &mut bytemuck::cast_slice_mut(out)[..n])
        }
        Op::MaxPool { size } => kernels::max_pool(
            x.bytes(0),
            x.dims(0),
            *size,
            &mut bytemuck::cast_slice_mut(out)[..n],
        ),
        Op::Transpose(perm) => movement!(transpose, x.dims(0), perm),
        Op::Slice { start, .. } => movement!(slice, x.dims(0), start, dims),
        Op::GatherRows { indices, .. } => movement!(gather, x.dims(0)[1], indices),
        Op::PadLast(pad) => movement!(pad, *x.dims(0).last().unwrap(), *pad),
        Op::Sample { rows, cols, quant } => {
            let stride = cols.len() * 3;
            let lines = rows.len().div_ceil(frame.threads() * 4);
            frame.chunks(
                &mut bytemuck::cast_slice_mut(out)[..n],
                lines * stride,
                |offset, dst, _| {
                    kernels::sample(
                        x.words(0),
                        x.dims(0),
                        &rows[offset / stride..],
                        cols,
                        *quant,
                        x.model.fused_resize,
                        dst,
                    );
                },
            );
        }
        Op::Resize { height, width } => {
            let chunk = 4096
                .max(n.div_ceil(frame.threads() * 4))
                .next_multiple_of(*width);
            frame.chunks(out, chunk, |offset, dst, _| {
                kernels::resize(
                    x.words(0),
                    x.dims(0),
                    *height,
                    *width,
                    x.model.fused_resize,
                    offset / width,
                    dst,
                )
            });
        }
        Op::LayerNorm {
            epsilon,
            gain,
            bias,
        } => kernels::layer_norm(x.words(0), *epsilon, gain, bias, out),
        Op::Dense(c) => {
            let tokens = n / c.outputs;
            let rows = if n * c.channels < 512 * 1024 {
                tokens
            } else {
                tokens
                    .div_ceil(frame.threads() * 2)
                    .next_multiple_of(cpu.tile())
            };
            frame.chunks(out, rows * c.outputs, |offset, dst, scratch| {
                let base = offset / c.outputs * c.channels;
                let len = dst.len() / c.outputs * c.channels;
                cpu.project(c, &x.words(0)[base..base + len], dst, scratch);
            });
        }
        Op::MatMul => kernels::matmul(x.words(0), x.dims(0), x.words(1), dims[dims.len() - 1], out),
        Op::Softmax(axis) if *axis + 1 == dims.len() && dims[*axis] >= 1024 => {
            let classes = dims[*axis];
            let rows = (n / classes).div_ceil(frame.threads() * 2);
            frame.chunks(out, rows * classes, |i, dst, _| {
                kernels::softmax(&x.words(0)[i..i + dst.len()], dims, *axis, dst);
            });
        }
        Op::Softmax(axis) => kernels::softmax(x.words(0), dims, *axis, out),
        Op::Sigmoid => {
            for (&v, y) in x.words(0).iter().zip(out) {
                *y = kernels::sigmoid(v);
            }
        }
        Op::Binary(b) => kernels::binary(
            *b,
            (x.words(0), x.dims(0)),
            (x.words(1), x.dims(1)),
            out,
            dims,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::op::{Binary, Projection, Quant, Step};

    #[test]
    fn parallel_concat_keeps_the_same_input_row_across_uneven_chunks() -> Result<()> {
        let step = |op, inputs| Step {
            name: String::new(),
            op,
            inputs,
        };
        let q = Quant { scale: 1., zero: 0 };
        let model = Model::prepare(vec![
            step(Op::Input(vec![8193, 7]), vec![]),
            step(Op::Quantize(q), vec![0]),
            step(
                Op::Slice {
                    start: vec![0, 1],
                    dims: vec![8193, 3],
                },
                vec![1],
            ),
            step(
                Op::Concat {
                    axis: 1,
                    tables: vec![vec![], (0..=255).rev().collect()],
                },
                vec![1, 2],
            ),
            step(Op::Dequantize(q), vec![3]),
        ])?;
        let mut session = Session::parallel(model, kernels::Cpu::detect(), 3)?;
        for (i, v) in session.input_mut().iter_mut().enumerate() {
            *v = f32::from(i as u8);
        }
        for (i, row) in session.run().as_chunks::<10>().0.iter().enumerate() {
            let source = |j| f32::from((7 * i + j) as u8);
            let expected: [f32; 7] = std::array::from_fn(source);
            assert_eq!(row[..7], expected);
            assert_eq!(row[7..], [1, 2, 3].map(|j| 255. - source(j)));
        }
        Ok(())
    }

    #[test]
    fn box_filter_preserves_both_classes_and_rejects_mixed_anchor_layouts() -> Result<()> {
        let step = |op, inputs| Step {
            name: String::new(),
            op,
            inputs,
        };
        let q = Quant { scale: 1., zero: 0 };
        let head = |axes| {
            let projection = Projection {
                levels: vec![q],
                probability: Quant {
                    scale: 1. / 255.,
                    zero: 0,
                },
                kernel: [0; 16],
                bias: 17,
                scale: 1.,
                zero: 0,
                exp: vec![],
            };
            Model::prepare(vec![
                step(Op::Input(vec![1, 2, 3, 64]), vec![]),
                step(
                    Op::Slice {
                        start: vec![0; 4],
                        dims: vec![1, 2, 3, 1],
                    },
                    vec![0],
                ),
                step(Op::Reshape(vec![1, 2, 3]), vec![1]),
                step(
                    Op::Slice {
                        start: vec![0; 4],
                        dims: vec![1, 1, 3, 64],
                    },
                    vec![0],
                ),
                step(Op::Quantize(q), vec![3]),
                step(Op::Distribution(Box::new(projection)), vec![4]),
                step(Op::Transpose(axes), vec![5]),
                step(Op::Dequantize(q), vec![6]),
                step(Op::Reshape(vec![1, 4, 3]), vec![7]),
                step(Op::Sigmoid, vec![2]),
                step(
                    Op::Concat {
                        axis: 1,
                        tables: vec![],
                    },
                    vec![8, 9],
                ),
            ])
        };
        let fill = |cpu: &mut Session| {
            let input = cpu.input_mut();
            input.fill(0.);
            input[64] = 1.;
            input[5 * 64] = 1.;
        };
        let mut cpu = Session::new(head(vec![0, 3, 1, 2])?);
        fill(&mut cpu);
        let all = cpu.run().to_vec();
        fill(&mut cpu);
        let selected = cpu.predict(Output::BoxesAbove(0.5), None);
        assert_eq!(selected[..12], [0., 17., 17.].repeat(4));
        assert_eq!(selected[12..], all[12..]);
        fill(&mut cpu);
        assert_eq!(cpu.run(), all);
        let mut mixed = Session::new(head(vec![0, 3, 2, 1])?);
        fill(&mut mixed);
        assert_eq!(mixed.predict(Output::BoxesAbove(0.5), None), all);
        Ok(())
    }

    #[test]
    fn interleaved_pixels_skip_only_the_equivalent_planar_prefix() -> Result<()> {
        let step = |op, inputs| Step {
            name: String::new(),
            op,
            inputs,
        };
        let model = |scale, branch| {
            let q = Quant { scale, zero: 0 };
            let mut steps = vec![
                step(Op::Input(vec![1, 3, 1, 3]), vec![]),
                step(Op::Quantize(q), vec![0]),
                step(Op::Transpose(vec![0, 2, 3, 1]), vec![1]),
                step(Op::Dequantize(q), vec![2]),
            ];
            if branch {
                steps.push(step(Op::Transpose(vec![0, 2, 3, 1]), vec![0]));
                steps.push(step(Op::Binary(Binary::Add), vec![3, 4]));
            }
            Model::prepare(steps)
        };
        let scale = 1. / 255.;
        let mut session = Session::new(model(scale, false)?);
        let mut seen = Vec::new();
        let pixels = [1, 10, 255, 2, 20, 254, 3, 30, 253];
        session.rgb_mut().unwrap().copy_from_slice(&pixels);
        let rgb = session.trace(|op| seen.push(op.index)).to_vec();
        assert_eq!(seen, [3]);
        session
            .input_mut()
            .copy_from_slice(&[1., 2., 3., 10., 20., 30., 255., 254., 253.].map(|x| x * scale));
        assert_eq!(session.trace(|op| seen.push(op.index)), rgb);
        assert_eq!(seen, [3, 1, 2, 3]);
        session.rgb_mut().unwrap().fill(0);
        assert_eq!(session.run(), &[0.; 9]);
        assert!(Session::new(model(0.5, false)?).rgb_mut().is_none());
        assert!(Session::new(model(scale, true)?).rgb_mut().is_none());
        Ok(())
    }

    #[test]
    fn changing_line_width_replans_views_and_leaves_the_previous_layout_on_error() {
        let step = |op, inputs| Step {
            name: String::new(),
            op,
            inputs,
        };
        let m = Model::prepare(vec![
            step(Op::TextLine(8), vec![]),
            step(
                Op::Slice {
                    start: vec![0, 1, 0, 0],
                    dims: vec![1, 1, 1, 0],
                },
                vec![0],
            ),
            step(Op::Reshape(vec![1, 0]), vec![1]),
        ])
        .unwrap();
        let mut s = Session::new(m);
        for width in [8, 120, 832, 15, 8] {
            s.set_text_width(width).unwrap();
            assert_eq!(s.model().output_shape(), &[1, width]);
            s.input_mut()[48 * width..49 * width].fill(width as f32);
            assert!(s.set_text_width(0).is_err());
            assert_eq!(s.run(), vec![width as f32; width]);
        }
        let m = Model::prepare(vec![
            step(Op::TextLine(8), vec![]),
            step(Op::Reshape(vec![3 * 48, 8]), vec![0]),
        ])
        .unwrap();
        let mut s = Session::new(m);
        assert!(s.set_text_width(56).is_err());
        assert_eq!(s.model().input_shape(), &[1, 3, 48, 8]);
        assert_eq!(s.run().len(), 3 * 48 * 8);
    }

    #[test]
    fn shared_views_survive_branch_reuse_and_new_frames() {
        let mut steps = vec![];
        let mut push = |op, src: &[usize]| {
            steps.push(Step {
                name: String::new(),
                op,
                inputs: src.to_vec(),
            })
        };
        push(Op::Input(vec![2, 2]), &[]);
        push(Op::Reshape(vec![4]), &[0]);
        push(Op::Transpose(vec![1, 0]), &[0]);
        push(Op::Reshape(vec![4]), &[2]);
        push(Op::Binary(Binary::Sub), &[1, 3]);
        push(
            Op::Concat {
                axis: 0,
                tables: vec![],
            },
            &[4, 1],
        );
        let mut session = Session::new(Model::prepare(steps).unwrap());
        for z in [1., 2., -4.] {
            session.input_mut().copy_from_slice(&[0., z, 3., 5.]);
            assert_eq!(session.run(), &[0., z - 3., 3. - z, 0., 0., z, 3., 5.]);
        }
    }
}

use crate::kernels;
use crate::model::Model;
use crate::op::Op;
use crate::shape::{Kind, Shape};
use anyhow::{Result, ensure};
use rayon::prelude::*;
use std::time::{Duration, Instant};

/// One reusable execution context. Write directly into input_mut() before each run.
pub struct Session {
    pool: Option<rayon::ThreadPool>,
    state: State,
}

struct State {
    model: Model,
    worker: Worker,
    arena: Vec<f32>,
}

struct Worker {
    cpu: kernels::Cpu,
    threads: usize,
    scratch: Vec<u8>,
}

/// Borrowed for one callback only. Future steps may reuse this storage.
pub struct Observation<'a> {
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
        Self {
            pool: None,
            state: State::new(model, cpu, 1),
        }
    }
    /// Worker threads and scratch space are private to this session.
    pub fn parallel(model: Model, cpu: kernels::Cpu, threads: usize) -> Result<Self> {
        ensure!((1..=32).contains(&threads), "expected 1..=32 threads");
        if threads == 1 {
            return Ok(Self::with_cpu(model, cpu));
        }
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(|n| format!("petit-{n}"))
            .build()?;
        Ok(Self {
            pool: Some(pool),
            state: State::new(model, cpu, threads),
        })
    }
    pub fn model(&self) -> &Model {
        &self.state.model
    }
    pub fn input_mut(&mut self) -> &mut [f32] {
        &mut self.state.arena[..self.state.model.shapes[0].len()]
    }
    pub fn run(&mut self) -> &[f32] {
        self.execute::<false>(|_| {})
    }
    pub fn trace(&mut self, observer: impl FnMut(Observation<'_>) + Send) -> &[f32] {
        self.execute::<true>(observer)
    }

    fn execute<const TRACE: bool>(
        &mut self,
        observer: impl FnMut(Observation<'_>) + Send,
    ) -> &[f32] {
        let state = &mut self.state;
        if let Some(pool) = &self.pool {
            pool.install(move || state.execute::<TRACE>(observer))
        } else {
            state.execute::<TRACE>(observer)
        }
    }
}

const JOBS_PER_THREAD: usize = 4;
impl Worker {
    fn conv(&mut self, c: &crate::op::Conv, x: &[u8], dims: &[usize], out: &mut [u8]) {
        let cpu = self.cpu;
        let pixels = out.len() / c.outputs;
        let work = c.depth() * out.len();
        if self.threads == 1 || work < 512 * 1024 || pixels < self.threads * cpu.tile() {
            cpu.convolve(c, x, dims, 0, out, &mut self.scratch);
            return;
        }
        let rows = pixels
            .div_ceil(self.threads * JOBS_PER_THREAD)
            .next_multiple_of(cpu.tile());
        let stride = cpu.scratch(c.depth());
        out.par_chunks_mut(rows * c.outputs)
            .zip(self.scratch.par_chunks_mut(stride))
            .enumerate()
            .for_each(|(i, (dst, scratch))| {
                cpu.convolve(c, x, dims, i * rows, dst, scratch);
            });
    }
}

impl State {
    fn new(mut model: Model, cpu: kernels::Cpu, threads: usize) -> Self {
        let depth = model
            .steps
            .iter_mut()
            .filter_map(|step| match &mut step.op {
                Op::Conv(c) => {
                    cpu.prepare(c);
                    Some(c.depth())
                }
                _ => None,
            })
            .max()
            .unwrap_or(0);
        Self {
            arena: vec![0.; model.words],
            worker: Worker {
                cpu,
                threads,
                scratch: vec![
                    0;
                    cpu.scratch(depth)
                        * if threads == 1 {
                            1
                        } else {
                            threads * JOBS_PER_THREAD
                        }
                ],
            },
            model,
        }
    }
    fn execute<const TRACE: bool>(&mut self, mut observer: impl FnMut(Observation<'_>)) -> &[f32] {
        let model = &self.model;
        for (i, step) in model.steps.iter().enumerate().skip(1) {
            let offset = model.offsets[i];
            let shape = &model.shapes[i];
            let words = shape.words();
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
                dispatch(&mut self.worker, &step.op, &src, shape, out);
            }
            if let Some(start) = start {
                let elapsed = start.elapsed();
                observer(Observation {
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
        let id = self.ids[i];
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

fn dispatch(worker: &mut Worker, op: &Op, x: &Inputs<'_>, shape: &Shape, out: &mut [f32]) {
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
        Op::Input(_) | Op::Reshape(_) => unreachable!(),
        Op::Constant { data, .. } => out.copy_from_slice(data),
        Op::Quantize(q) => {
            kernels::quantize(x.words(0), *q, &mut bytemuck::cast_slice_mut(out)[..n])
        }
        Op::Dequantize(q) => kernels::dequantize(x.bytes(0), *q, out),
        Op::Conv(c) => worker.conv(
            c,
            x.bytes(0),
            x.dims(0),
            &mut bytemuck::cast_slice_mut(out)[..n],
        ),
        Op::Lookup(table) => {
            kernels::lookup(x.bytes(0), table, &mut bytemuck::cast_slice_mut(out)[..n])
        }
        Op::QuantAdd(q) => kernels::add(
            x.bytes(0),
            x.bytes(1),
            *q,
            &mut bytemuck::cast_slice_mut(out)[..n],
        ),
        Op::Concat { axis, tables } => {
            let data = bytemuck::cast_slice_mut(out);
            let len = if shape.kind == Kind::Byte { n } else { n * 4 };
            kernels::concat(x, *axis, tables, &mut data[..len]);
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
        Op::Resize { height, width } => {
            kernels::resize(x.words(0), x.dims(0), *height, *width, out)
        }
        Op::Softmax(axis) => kernels::softmax(x.words(0), dims, *axis, out),
        Op::Sigmoid => {
            for (&v, y) in x.words(0).iter().zip(out) {
                *y = 1. / (1. + (-v).exp());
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
    use crate::op::{Binary, Step};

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

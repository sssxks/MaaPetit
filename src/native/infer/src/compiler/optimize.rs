//! Local rewrites on a shape-checked tape. Mark from the final value after
//! rewriting so shared producers stay live when another branch needs them.
use crate::op::{Op, Step};
use crate::shape::Shape;

fn transpose(step: &Step, perm: &[usize]) -> bool {
    matches!(&step.op,Op::Transpose(order) if order==perm)
}

// The ONNX exporter implements upsampling as a row gather in HWC and
// then a CHW transpose. Carry NHWC through the skip connection instead.
fn join_nhwc(i: usize, steps: &mut [Step], shapes: &[Shape], uses: &[usize]) {
    if !transpose(&steps[i], &[0, 2, 3, 1]) {
        return;
    }
    let join = steps[i].inputs[0];
    if !matches!(steps[join].op, Op::Concat { axis: 1, .. }) || uses[join] != 1 {
        return;
    }
    let mut sources = vec![];
    let mut views = vec![];
    for &id in &steps[join].inputs {
        if transpose(&steps[id], &[0, 3, 1, 2]) {
            sources.push(steps[id].inputs[0]);
        } else if matches!(steps[id].op, Op::Reshape(_)) && uses[id] == 1 {
            let t = steps[id].inputs[0];
            let [1, c, h, w] = shapes[id].dims[..] else {
                return;
            };
            if !transpose(&steps[t], &[2, 0, 1]) || shapes[t].dims != [c, h, w] {
                return;
            }
            views.push((id, steps[t].inputs[0], vec![1, h, w, c]));
            sources.push(id);
        } else {
            return;
        }
    }
    for (id, source, dims) in views {
        steps[id].inputs[0] = source;
        steps[id].op = Op::Reshape(dims);
        steps[id].name.push_str(".nhwc");
    }
    let Op::Concat { tables, .. } = &mut steps[join].op else {
        unreachable!()
    };
    let tables = std::mem::take(tables);
    steps[i].op = Op::Concat { axis: 3, tables };
    steps[i].inputs = sources;
}

// Compose crop, bilinear resize, quantization and planar-to-packed
// conversion. Precompute both axes with the original half-pixel rule.
fn sample(i: usize, steps: &mut [Step], shapes: &[Shape]) {
    if !transpose(&steps[i], &[0, 2, 3, 1]) {
        return;
    }
    let q = steps[i].inputs[0];
    let Op::Quantize(quant) = steps[q].op else {
        return;
    };
    let resize = steps[q].inputs[0];
    let Op::Resize { height, width } = steps[resize].op else {
        return;
    };
    let crop = steps[resize].inputs[0];
    let Op::Slice { start, dims } = &steps[crop].op else {
        return;
    };
    let src = steps[crop].inputs[0];
    if shapes[src].dims[..2] != [1, 3] || dims[..2] != [1, 3] {
        return;
    }
    let grid = |axis: usize, n: usize| {
        (0..n)
            .map(|j| {
                let (lo, hi, mix) = crate::kernels::coordinate(j, dims[axis], n);
                crate::op::Linear {
                    lo: lo + start[axis],
                    hi: hi + start[axis],
                    mix,
                }
            })
            .collect()
    };
    steps[i].op = Op::Sample {
        rows: grid(2, height),
        cols: grid(3, width),
        quant,
    };
    steps[i].inputs[0] = src;
}

// Recover a quantized distribution focal loss (DFL) head. Read the packed
// logits before any layout changes, preserving each level's own quantization.
fn distribution(i: usize, steps: &mut [Step], shapes: &[Shape]) {
    let Op::Conv(c) = &steps[i].op else { return };
    if (c.channels, c.outputs, c.kernel, c.stride) != (16, 1, 1, 1) || !c.activation.is_empty() {
        return;
    }
    let t = steps[i].inputs[0];
    if !matches!(steps[t].op, Op::Transpose(_)) {
        return;
    }
    let q = steps[t].inputs[0];
    let Op::Quantize(probability) = steps[q].op else {
        return;
    };
    let s = steps[q].inputs[0];
    // All supported exports normalize exactly the 16 bins then pack
    // [1, 4, anchors, 16] for the pointwise projection.
    let r = match steps[s].op {
        Op::Softmax(2) if transpose(&steps[t], &[0, 1, 3, 2]) => steps[s].inputs[0],
        Op::Softmax(1) if transpose(&steps[t], &[0, 2, 3, 1]) => {
            let swap = steps[s].inputs[0];
            if !transpose(&steps[swap], &[0, 2, 1, 3]) {
                return;
            }
            steps[swap].inputs[0]
        }
        // Opset 12 flattens the softmax suffix, so the exporter puts
        // the bins last, then restores NCHW before our NHWC conversion.
        Op::Transpose(_)
            if transpose(&steps[t], &[0, 2, 3, 1]) && transpose(&steps[s], &[0, 3, 2, 1]) =>
        {
            let norm = steps[s].inputs[0];
            if !matches!(steps[norm].op, Op::Softmax(3)) {
                return;
            }
            let swap = steps[norm].inputs[0];
            if !transpose(&steps[swap], &[0, 3, 1, 2]) {
                return;
            }
            steps[swap].inputs[0]
        }
        _ => return,
    };
    if !matches!(&steps[r].op,Op::Reshape(d) if matches!(d[..],[1,4,16,_])) {
        return;
    }
    let j = steps[r].inputs[0];
    if !matches!(&steps[j].op,Op::Concat{axis:2,tables} if tables.is_empty())
        || !matches!(shapes[j].dims[..], [1, 64, _])
        || steps[j].inputs.len() > 8
    {
        return;
    }
    let mut levels = Vec::new();
    let mut inputs = Vec::new();
    for &d in &steps[j].inputs {
        // Reshape and scalar dequantization commute.
        let (logit, transpose_id) = match steps[d].op {
            Op::Dequantize(q) => {
                let view = &steps[steps[d].inputs[0]];
                if !matches!(view.op, Op::Reshape(_)) {
                    return;
                }
                (q, view.inputs[0])
            }
            Op::Reshape(_) => {
                let dequant = &steps[steps[d].inputs[0]];
                let Op::Dequantize(q) = dequant.op else {
                    return;
                };
                (q, dequant.inputs[0])
            }
            _ => return,
        };
        if !transpose(&steps[transpose_id], &[0, 3, 1, 2]) {
            return;
        }
        let input = steps[transpose_id].inputs[0];
        if !matches!(shapes[input].dims[..], [1, _, _, 64]) {
            return;
        }
        levels.push(logit);
        inputs.push(input);
    }
    let kernel = std::array::from_fn(|k| c.weights[64 * (k / 4) + k % 4] as i8);
    let projection = crate::op::Projection {
        levels,
        probability,
        kernel,
        bias: c.bias[0],
        scale: c.scale[0],
        zero: c.zero,
        exp: Vec::new(),
    };
    steps[i].inputs = inputs;
    steps[i].op = Op::Distribution(Box::new(projection));
}

pub(super) fn optimize(steps: Vec<Step>, shapes: &[Shape]) -> Vec<Step> {
    optimize_with(steps, shapes, |_, _| {})
}

pub(super) fn optimize_with(
    mut steps: Vec<Step>,
    shapes: &[Shape],
    keep: impl FnMut(usize, &Op),
) -> Vec<Step> {
    let mut uses = vec![0; steps.len()];
    for step in &steps {
        for &src in &step.inputs {
            uses[src] += 1;
        }
    }
    for i in 1..steps.len() {
        distribution(i, &mut steps, shapes);
        sample(i, &mut steps, shapes);
        join_nhwc(i, &mut steps, shapes, &uses);
        if matches!(steps[i].op, Op::Lookup(_)) {
            let src = steps[i].inputs[0];
            if uses[src] == 1 && matches!(&steps[src].op,Op::Conv(c) if c.activation.is_empty()) {
                let (prior, current) = steps.split_at_mut(i);
                let producer = &mut prior[src];
                let consumer = &mut current[0];
                std::mem::swap(&mut producer.op, &mut consumer.op);
                let (Op::Conv(c), Op::Lookup(table)) = (&mut consumer.op, &mut producer.op) else {
                    unreachable!()
                };
                c.activation = std::mem::take(table);
                consumer.inputs = std::mem::take(&mut producer.inputs);
            }
        }
    }
    compact_with(steps, keep)
}

pub(super) fn compact(steps: Vec<Step>) -> Vec<Step> {
    compact_with(steps, |_, _| {})
}

fn compact_with(steps: Vec<Step>, mut keep: impl FnMut(usize, &Op)) -> Vec<Step> {
    let mut live = vec![false; steps.len()];
    *live.last_mut().unwrap() = true;
    for (i, s) in steps.iter().enumerate().rev() {
        if live[i] {
            for &src in &s.inputs {
                live[src] = true;
            }
        }
    }
    let mut ids = vec![0; steps.len()];
    let mut compact = vec![];
    for (i, mut step) in steps.into_iter().enumerate() {
        if live[i] {
            for src in &mut step.inputs {
                *src = ids[*src];
            }
            ids[i] = compact.len();
            keep(i, &step.op);
            compact.push(step);
        }
    }
    compact
}

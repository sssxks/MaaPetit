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

pub(super) fn optimize(mut steps: Vec<Step>, shapes: &[Shape]) -> Vec<Step> {
    let mut uses = vec![0; steps.len()];
    for step in &steps {
        for &src in &step.inputs {
            uses[src] += 1;
        }
    }
    for i in 1..steps.len() {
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
            compact.push(step);
        }
    }
    compact
}

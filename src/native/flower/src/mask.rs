#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Bounds {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

/// Bounding boxes of eight-connected regions, left to right. Consumes the scratch mask.
pub fn components(mask: &mut [bool], width: usize) -> Vec<Bounds> {
    assert!(width != 0 && mask.len().is_multiple_of(width));
    let height = mask.len() / width;
    let mut boxes = vec![];
    let mut stack = vec![];
    for start in 0..mask.len() {
        if !mask[start] {
            continue;
        }
        mask[start] = false;
        stack.push(start);
        let (mut x0, y0) = (start % width, start / width);
        let (mut x1, mut y1) = (x0, y0);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % width, i / width);
            x0 = x0.min(x);
            x1 = x1.max(x);
            y1 = y1.max(y);
            for r in y.saturating_sub(1)..=(y + 1).min(height - 1) {
                for c in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                    let j = r * width + c;
                    if std::mem::take(&mut mask[j]) {
                        stack.push(j);
                    }
                }
            }
        }

        boxes.push(Bounds {
            x: x0,
            y: y0,
            width: x1 - x0 + 1,
            height: y1 - y0 + 1,
        });
    }
    boxes.sort_unstable();
    boxes
}

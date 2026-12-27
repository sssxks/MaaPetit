//! Coastal model decisions in desktop viewport coordinates.
use crate::reticle::State;

const ANCHORS: usize = 5040;
pub type FishOutput = [[f32; ANCHORS]; 6];

#[derive(Clone, Copy, Debug)]
pub struct Fish {
    pub bounds: [f32; 4],
    pub score: f32,
    pub gold: bool,
}

impl Fish {
    /// The detector rounds the four bounds before computing the center.
    pub fn center(self) -> [f64; 2] {
        let [x, y, w, h] = self.bounds.map(|v| f64::from(v).round_ties_even());
        [x + w.max(1.) / 2., y + h.max(1.) / 2.]
    }

    fn distance_squared(self) -> f64 {
        // Rounded centers are half-pixels, so squared distances are exact.
        let [cx, cy] = self.center();
        (cx - 640.).powi(2) + (cy - 420.).powi(2)
    }
}

fn intersection([x, y, w, h]: [f32; 4], [ox, oy, ow, oh]: [f32; 4]) -> f32 {
    let dx = (x + w).min(ox + ow) - x.max(ox);
    let dy = (y + h).min(oy + oh) - y.max(oy);
    dx.max(0.) * dy.max(0.)
}

fn overlaps(a: [f32; 4], b: [f32; 4]) -> bool {
    let both = intersection(a, b);
    both > 0.45 * (a[2] * a[3] + b[2] * b[3] - both)
}

// Foam beside a dark fish can yield a second box enclosing both. Its IoU
// with the fish is small, yet its center can be a full fish-width away.
// Do not infer duplicate targets from overlap alone, especially in schools.
fn includes_wake(fish: Fish, wide: Fish) -> bool {
    let [x, _, w, h] = fish.bounds;
    let [left, _, width, height] = wide.bounds;
    !fish.gold
        && !wide.gold
        && fish.score > wide.score
        && width * height >= 4. * w * h
        && (left + width / 2. - (x + w / 2.)).abs() >= w
        && intersection(fish.bounds, wide.bounds) >= 0.8 * w * h
}

const NORMAL_MIN: f64 = 0.28;
const GOLD_MIN: f64 = 0.35;
/// Both classes participate in suppression before the per-class cutoff.
pub const FISH_SCORE_FLOOR: f32 = if NORMAL_MIN < GOLD_MIN {
    NORMAL_MIN
} else {
    GOLD_MIN
} as f32;

/// Decode [1, 6, 5040] planes and return survivors nearest first.
pub fn fish(output: &FishOutput) -> Vec<Fish> {
    decode(output, NORMAL_MIN, GOLD_MIN, 595.)
}

/// A dark shadow and a gold rim have different thresholds. Apply the
/// lower cutoff before suppression and the class cutoff afterwards.
pub fn coastal_shadows(output: &FishOutput, normal_scale: f64, gold_scale: f64) -> Vec<Fish> {
    let normal = (0.20 * normal_scale).clamp(0.16, 0.45);
    let gold = (0.26 * gold_scale).clamp(0.20, 0.55);
    decode(output, normal, gold, 665.)
}

fn decode(
    [xs, ys, widths, heights, normals, golds]: &FishOutput,
    normal_minimum: f64,
    gold_minimum: f64,
    bottom: f64,
) -> Vec<Fish> {
    let minimum = normal_minimum.min(gold_minimum) as f32;
    let mut boxes = Vec::new();
    for i in 0..ANCHORS {
        let (normal, gold) = (normals[i], golds[i]);
        // Java Math.max propagates either NaN.
        let score = normal.max(gold);
        if normal.is_nan() || gold.is_nan() || score <= minimum {
            continue;
        }
        let cx = 2. * xs[i];
        let cy = 2. * (ys[i] - 12.);
        let x = (cx - widths[i]).clamp(0., 1279.);
        let y = (cy - heights[i]).clamp(0., 719.);
        let w = (cx + widths[i]).clamp(1., 1280.) - x;
        let h = (cy + heights[i]).clamp(1., 720.) - y;
        if w > 0. && h > 0. {
            boxes.push(Fish {
                bounds: [x, y, w, h],
                score,
                gold: gold > normal,
            });
        }
    }

    // Stable ties preserve anchor order, then descending score for equal distance.
    boxes.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut kept = 0;
    for i in 0..boxes.len() {
        let candidate = boxes[i];
        if !boxes[..kept]
            .iter()
            .any(|prev| overlaps(candidate.bounds, prev.bounds))
        {
            boxes[kept] = candidate;
            kept += 1;
        }
    }
    boxes.truncate(kept);
    // Even a rejected box can suppress a lower-scoring box across classes.
    // Java's gold cutoff is a double literal (0.35f is slightly below it).
    boxes.retain(|b| {
        let cutoff = if b.gold { gold_minimum } else { normal_minimum };
        f64::from(b.score) >= cutoff && (65.0..=bottom).contains(&b.center()[1])
    });
    // Still score-ordered. Apply this only to an isolated pair of survivors.
    if let [strong, weak] = boxes.as_slice()
        && includes_wake(*strong, *weak)
    {
        boxes.pop();
    }
    boxes.sort_by(|a, b| a.distance_squared().total_cmp(&b.distance_squared()));
    boxes
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Label {
    None,
    Miss,
    Solid,
    Red,
}

/// A rejected proposal lets the caller try the next template match.
pub fn reticle(state: State, label: Label, confidence: f64) -> Option<State> {
    match state {
        State::Red if label != Label::Red || confidence < 0.70 => None,
        State::Red => Some(State::Red),
        State::Unknown if confidence < 0.85 => None,
        State::Unknown => match label {
            Label::Miss => Some(State::Miss),
            Label::Solid => Some(State::Hit),
            _ => None,
        },
        State::Miss | State::Hit => match label {
            Label::None if confidence >= 0.80 => None,
            Label::Miss if confidence >= 0.50 => Some(State::Miss),
            Label::Solid if confidence >= 0.72 => Some(State::Hit),
            Label::Red if confidence >= 0.78 => Some(State::Red),
            _ => Some(state),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn planes(rows: &[[f32; 6]]) -> FishOutput {
        let mut output = [[0.; ANCHORS]; 6];
        for (i, row) in rows.iter().enumerate() {
            for (plane, value) in row.iter().enumerate() {
                output[plane][i] = *value;
            }
        }
        output
    }

    fn detect(rows: &[[f32; 6]]) -> Vec<Fish> {
        fish(&planes(rows))
    }

    #[test]
    fn foam_enclosing_a_dark_fish_cannot_authorize_a_cast_beside_it() {
        // Recorded at 88.951 s. A solid reticle over the foam passed the
        // ellipse of the 222 x 109 box, 88 pixels from the actual fish.
        let fish = [296.25, 142.75, 31.5, 33.5, 0.738, 0.];
        let foam = [336.5, 150.25, 111., 54.5, 0.472, 0.];
        let output = planes(&[fish, foam]);
        for found in [super::fish(&output), coastal_shadows(&output, 1., 1.)] {
            assert_eq!(found.len(), 1);
            let [x, y] = found[0].center();
            assert_eq!([x, y], [592.5, 261.5]);
            let ring = [678., 281.];
            assert!(!crate::aligned_boxes(ring, &[[x, y, 63., 67.]]));
            assert_eq!(
                crate::drag(crate::ROD_BUTTON, ring, &[[x, y]]),
                Some([2085, 778])
            );
        }
        let other = [150., 152., 31., 31., 0.8, 0.];
        assert_eq!(detect(&[fish, foam, other]).len(), 3);
        for adjacent in [
            [336.5, 150.25, 111., 54.5, 0., 0.47], // gold
            [336.5, 150.25, 111., 54.5, 0.85, 0.], // stronger large detection
            [303., 150.25, 111., 54.5, 0.47, 0.],  // centered
            [360., 150.25, 111., 54.5, 0.47, 0.],  // only partly inside
        ] {
            assert_eq!(detect(&[fish, adjacent]).len(), 2);
        }
    }

    #[test]
    fn desktop_coast_preserves_faint_lower_shadows_for_the_float() {
        let output = planes(&[
            [320., 342.0, 8., 6., 0.21, 0.],
            [340., 344.5, 8., 6., 0., 0.27],
            [360., 345.0, 8., 6., 0.97, 0.],
            [380., 300.0, 8., 6., 0.20, 0.],
            [400., 300.0, 8., 6., 0., 0.25],
        ]);
        assert!(fish(&output).is_empty());
        let kept = coastal_shadows(&output, 1., 1.);
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].center(), [640., 660.]);
        assert_eq!(kept[1].center(), [680., 665.]);
        assert!(kept[1].gold);
    }

    #[test]
    fn penalizing_dark_shadows_can_make_gold_the_lower_cutoff() {
        let output = planes(&[
            [230., 200., 16., 16., 0.21, 0.],
            [230., 200., 16., 16., 0., 0.205],
            [330., 200., 16., 16., 0., 0.205],
            [430., 200., 16., 16., 0.165, 0.],
        ]);
        let raised = coastal_shadows(&output, 1.35, 0.78);
        // The first dark candidate suppresses the overlapping gold one
        // before missing its own elevated confidence requirement.
        assert_eq!(raised.len(), 1);
        assert_eq!(raised[0].center(), [660., 376.]);
        assert!(raised[0].gold);
        assert_eq!(coastal_shadows(&output, 0.78, 1.).len(), 2);
    }

    #[test]
    fn score_precision_and_clipping() {
        let boxes = detect(&[
            [1., 222., 5., 6., 0.28_f32.next_up(), 0.],
            [40., 222., 5., 6., 0.28, 0.],
            [80., 222., 5., 6., 0., 0.35],
            [640., 222., 5., 6., 0., 0.35_f32.next_up()],
            [160., 222., 5., 6., f32::NAN, 0.9],
            [200., 222., -1., 6., 0.8, 0.],
        ]);
        assert_eq!(boxes.len(), 2);
        assert_eq!(boxes[0].bounds, [0., 414., 7., 12.]);
        assert!(!boxes[0].gold);
        assert_eq!(boxes[1].bounds, [1275., 414., 5., 12.]);
        assert!(boxes[1].gold);
    }

    #[test]
    fn suppression_precedes_gold_and_viewport_filters() {
        let boxes = detect(&[
            [100., 222., 10., 10., 0.30, 0.],
            [100., 222., 10., 10., 0., 0.34],
            [200., 44., 10., 10., 0.90, 0.],
            [200., 45., 10., 10., 0., 0.80],
        ]);
        assert!(boxes.is_empty());
    }

    #[test]
    fn exact_iou_cutoff_is_kept() {
        assert!(!overlaps([0., 0., 20., 1.], [0., 0., 9., 1.]));
        assert!(overlaps([0., 0., 20., 1.], [0., 0., 9.01, 1.]));
    }

    #[test]
    fn rounded_centers_preserve_viewport_edges_and_stable_ties() {
        let boxes = detect(&[
            [340., 222., 5., 5., 0.5, 0.5],
            [300., 222., 5., 5., 0.5, 0.],
            [320., 202., 5., 5., 0.6, 0.],
            [320., 222., 5., 5., 0.3, 0.],
            [320., 44.25, 5., 5., 0.8, 0.],
            [320., 309.75, 5., 5., 0.7, 0.],
        ]);
        let centers: Vec<_> = boxes.iter().map(|b| b.center()).collect();
        assert_eq!(
            centers,
            [
                [640., 420.],
                [640., 380.],
                [680., 420.],
                [600., 420.],
                [640., 595.],
                [640., 65.]
            ]
        );
        assert!(!boxes[2].gold);
    }

    #[test]
    fn reticle_cutoffs_are_inclusive() {
        use State::{Hit, Miss, Red, Unknown};
        for (state, label, threshold, accepted, below) in [
            (Red, Label::Red, 0.70_f64, Some(Red), None),
            (Unknown, Label::Miss, 0.85, Some(Miss), None),
            (Unknown, Label::Solid, 0.85, Some(Hit), None),
            (Hit, Label::None, 0.80, None, Some(Hit)),
            (Hit, Label::Miss, 0.50, Some(Miss), Some(Hit)),
            (Miss, Label::Solid, 0.72, Some(Hit), Some(Miss)),
            (Hit, Label::Red, 0.78, Some(Red), Some(Hit)),
        ] {
            assert_eq!(reticle(state, label, threshold), accepted);
            assert_eq!(reticle(state, label, threshold.next_down()), below);
        }
        assert_eq!(reticle(Red, Label::Solid, 1.), None);
        assert_eq!(reticle(Unknown, Label::Red, 1.), None);
    }
}

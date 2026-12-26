//! Exercise calibration, serialization and inference together on the smallest
//! bundled CNN. These inputs check numerical drift, not game-level accuracy.
#![cfg(feature = "compiler")]

use anyhow::Result;
use petit_infer::{Calibrator, Model, Session};

#[test]
fn reticle_logits_survive_calibration_and_round_trip() -> Result<()> {
    let blob = include_bytes!("../../../../resource/model/coastal/reticle_cls.onnx");
    let mut calibrator = Calibrator::new(blob)?;
    let elements = calibrator.model().input_shape().iter().product();
    let image = |offset: usize| -> Vec<_> {
        (0..elements)
            .map(|i| ((i * 17 + i / 96 * 13 + offset) % 256) as f32 / 255.)
            .collect()
    };
    let mut references = Vec::new();
    for input in [
        vec![0.; elements],
        vec![1.; elements],
        image(31),
        image(179),
    ] {
        let output = calibrator.observe(&input)?.to_owned();
        references.push((input, output));
    }

    let bytes = calibrator.finish()?.encode()?;
    let mut session = Session::new(Model::load(&bytes)?);
    // Reuse the same arena in reverse order, including an all-zero input
    // after a nonzero frame. A stale view or a missing bias is visible here.
    for (input, expected) in references.into_iter().rev() {
        session.input_mut().copy_from_slice(&input);
        let actual = session.run();
        assert_eq!(actual.len(), expected.len());
        let error: f32 = actual
            .iter()
            .zip(&expected)
            .map(|(a, e)| (a - e).powi(2))
            .sum();
        let signal: f32 = expected.iter().map(|e| e * e).sum();
        // The patterned frames have ten times the logit range of a flat
        // crop. Bound the relative L2 error independently on each input.
        assert!(
            error < 0.05_f32.powi(2) * signal,
            "actual={actual:?}, reference={expected:?}"
        );
    }
    Ok(())
}

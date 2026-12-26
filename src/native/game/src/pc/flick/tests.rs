use super::*;
use FlickDirection::{X, Y};

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-12,
        "got {actual}, expected {expected}"
    );
}

fn sample(u: i64, response: f64, z: f64) -> FlickSample {
    let d = u as f64 * response;
    FlickSample {
        u,
        d,
        z,
        expected: d,
        sigma: 2.,
        direct: true,
        frame_span: 720.,
        perspective: 0.,
        quality_override: None,
    }
}

#[test]
fn coupled_fit_retains_height_shape_and_downweights_a_single_outlier() {
    let mut model = FlickModel::default();
    let cold = model.snapshot();
    assert_eq!(cold.gain(X, 0.), 3.2);
    assert_eq!(cold.perspective(1000., 1100., -311, 1.2, 1280., 0.12), 0.);
    for i in 0..24 {
        let u = [620, -430, 710, -900][i % 4];
        let p = [52., 39., -45., -28.][i % 4];
        let z = [0.25, -0.32, 0., 0.12][i % 4];
        let mut x = sample(u, 0.23, z);
        x.perspective = p;
        x.d += 1.35 * p + if i == 18 { 200. } else { 0. };
        let mut y = sample(u, 0.31, z);
        y.d *= 1. - 0.61 * z;
        let mut trial = model.snapshot();
        trial.best = [Some(x), Some(y)];
        let reports = model.commit(&trial, true);
        if i == 18 {
            let report = reports[0].unwrap();
            assert_eq!(report.change, FlickChange::Suspect);
            assert!(report.updated && (0.0665..0.0667).contains(&report.weight));
        }
    }
    // Reference values from the Python implementation, including the prior
    // on slope, uncertainty outside the mean and the X ridge.
    let [x, y] = model.axes;
    assert!(x.valid(X) && y.valid(Y));
    close(x.effective(), 23.1025430028383);
    close(x.coupling(), 1.3067547221705182);
    close(x.predict(0.).0, 0.23061593054386817);
    close(y.predict(-0.32).0, 0.367116046926069);
    close(y.predict(-0.32).1, 0.00240803711702161);
    let trial = model.snapshot();
    close(
        trial.perspective(1000., 1100., -311, 1.2, 1280., 0.12),
        -34.37306760258773,
    );
    assert_eq!(trial.confidence(Y, -0.32), 2);
    assert_eq!(cold.confidence(Y, -0.32), 0);
    let scaled = x.rescaled(2.);
    close(scaled.coupling(), x.coupling());
    close(scaled.predict(0.).0, 2. * x.predict(0.).0);
    close(scaled.effective(), x.effective());
    assert_eq!(scaled.confidence(0.), 1);
    assert!(!FlickAxis { bz: 10., ..x }.valid(X));
    assert!(!FlickAxis { weight_sq: 0., ..y }.valid(Y));
}

fn cast(model: &mut FlickModel, u: i64, response: f64, z: f64, success: bool) -> FlickChange {
    let mut trial = model.snapshot();
    trial.best[0] = Some(sample(u, response, z));
    model.commit(&trial, success)[0].unwrap().change
}

#[test]
fn local_bias_cannot_promote_and_a_global_candidate_needs_a_later_success() {
    use FlickChange::*;
    let mut model = FlickModel::default();
    for _ in 0..12 {
        cast(&mut model, 800, 0.25, 0., true);
    }
    let confirmed = model.axes[0];
    for u in [800, -800].into_iter().cycle().take(10) {
        assert_eq!(cast(&mut model, u, 0.5, 0., false), Suspect);
    }
    assert_eq!(model.detectors[0].evidence().len(), 6);
    assert_eq!(cast(&mut model, 800, 0.5, 0.09999, false), Suspect);
    assert_eq!(cast(&mut model, 800, 0.5, 0.1, false), Candidate);
    let trial = model.snapshot();
    close(trial.gain(X, 0.), 2.);
    assert_eq!(trial.confidence(X, 0.), 0);
    assert_eq!(cast(&mut model, -800, 0.5, 0., false), Candidate);
    assert_eq!(model.axes[0], confirmed);
    let mut reverted = model.clone();
    assert_eq!(cast(&mut reverted, 800, 0.25, 0., false), Stable);
    assert!(!reverted.snapshot().uncertain[0]);
    close(reverted.snapshot().gain(X, 0.), 4.);
    assert_eq!(cast(&mut model, 800, 0.5, 0., true), Confirmed);
    assert!(!model.snapshot().uncertain[0]);
    close(model.snapshot().gain(X, 0.), 2.);
    assert_eq!(model.axes[0].accepted_casts, 13);
}

#[test]
fn settle_cancels_camera_shift_and_ranks_directness_before_quality() {
    let before = FlickObservation {
        frame_id: 1,
        captured_at: 1.,
        track_epoch: 3,
        reticle_xy: [500., 460.],
        fish_xy: [700., 220.],
        red: false,
        association_valid: true,
    };
    let after = FlickObservation {
        frame_id: 2,
        captured_at: 1.25,
        reticle_xy: [660., 110.],
        fish_xy: [660., 140.],
        ..before
    };
    let mut motion = FlickMotion {
        before,
        sent: [800, -720],
        aim_y: 260.,
        frame_h: 720.,
        vertical_scale: 1.5,
        expected: [200., -270.],
        direct: false,
        probing: false,
        retry: false,
        speed: [0.; 2],
        perspective: 50.,
    };
    let mut trial = FlickTrial::default();
    let measurements = trial.settle(&motion, &after).unwrap();
    assert_eq!(measurements[0].unwrap().predicted, 275.);
    let [Some(x), Some(y)] = trial.best else {
        panic!()
    };
    assert_eq!((x.d, y.d, y.frame_span, y.z), (200., -180., 480., 0.));
    motion.direct = true;
    motion.speed = [80., 0.];
    trial.settle(&motion, &after).unwrap();
    let direct = trial.best[0].unwrap();
    assert!(direct.direct && direct.quality() < x.quality());
    assert_eq!(direct.d, x.d);
    motion.perspective = 410.;
    motion.speed = [0.; 2];
    let result = trial.settle(&motion, &after).unwrap();
    assert!(!result[0].unwrap().valid); // positive D is entirely passive
    assert!(!result[1].unwrap().selected); // equal quality retains the earlier sample
    assert_eq!(trial.best[0], Some(direct));
    let stale = FlickObservation {
        track_epoch: 4,
        ..after
    };
    assert_eq!(trial.settle(&motion, &stale), Err(FlickSkip::Discontinuous));
    motion.retry = true;
    assert_eq!(trial.settle(&motion, &after), Err(FlickSkip::RedOrProbe));
    motion.retry = false;
    motion.sent[1] = 0;
    trial.settle(&motion, &after).unwrap();
    assert_eq!(trial.best[0].unwrap().perspective, 0.);
    let mut model = FlickModel::default();
    model.commit(&trial, true);
    assert_eq!(model.axes.map(|a| a.accepted_casts), [1, 1]);
}

#[test]
fn invalid_updates_and_nonpositive_intercepts_leave_the_fit_untouched() {
    let mut model = FlickModel::default();
    let mut trial = model.snapshot();
    let mut x = sample(600, 0.1, 0.);
    x.perspective = 200.;
    trial.best[0] = Some(x);
    let r = model.commit(&trial, true)[0].unwrap();
    assert!(!r.updated && r.weight == 0.);
    assert_eq!(model.axes[0], FlickAxis::default());
    x.expected = 0.;
    trial.best[0] = Some(x);
    let r = model.commit(&trial, true)[0].unwrap();
    assert_eq!(r.error, Some(FlickFitError::ZeroDivision));
    assert_eq!(model.axes[0], FlickAxis::default());
}

#[test]
fn confidence_requires_mass_and_uses_distinct_error_boundaries() {
    let mut axis = FlickAxis {
        weight: 4.,
        weight_sq: 4.,
        accepted_casts: 4,
        b: 4.,
        residual_scale: 0.2,
        ..Default::default()
    };
    // At z=0 uncertainty is residual_scale / 2.
    assert_eq!(axis.confidence(0.), 1);
    axis.residual_scale = 0.2_f64.next_down();
    assert_eq!(axis.confidence(0.), 2);
    axis.residual_scale = 0.5;
    assert_eq!(axis.confidence(0.), 1);
    axis.residual_scale = 0.5_f64.next_up();
    assert_eq!(axis.confidence(0.), 0);

    let mut light = sample(800, 0.25, 0.);
    light.quality_override = Some(0.1 * light.quality());
    let mut axis = FlickAxis::default();
    for _ in 0..10 {
        axis.update(&light, 0., Y).unwrap();
    }
    close(axis.effective(), 10.);
    assert_eq!(axis.confidence(0.), 0);
    axis.update(&light, 0., Y).unwrap();
    assert_eq!(axis.confidence(0.), 1);
}

#[cfg(target_env = "msvc")]
#[test]
fn windows_power_rounding_keeps_a_near_two_effective_count_cold() {
    // UCRT pow(w,2) rounds below w*w for this pair of equal weights.
    let axis = FlickAxis {
        weight: 1.4401617127955282,
        weight_sq: 1.0370328795010748,
        accepted_casts: 2,
        b: 0.36,
        residual_scale: 0.01,
        ..Default::default()
    };
    assert_eq!(axis.effective(), 1.9999999999999996);
    assert_eq!(axis.confidence(0.), 0);
}

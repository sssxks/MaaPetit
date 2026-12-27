use super::super::cv::Cv;
use super::model::{expand, Model};
use std::{env, fs, path::PathBuf, time::Instant};

#[test]
#[ignore = "requires local Python BEACH_ORACLE frames and bundled Maa DLLs"]
fn replay_vision() {
    let dir = PathBuf::from(env::var_os("BEACH_ORACLE").unwrap());
    let sdk = PathBuf::from(env::var_os("MAAFW_BINARY_PATH").unwrap());
    ort::init_from(sdk.join("onnxruntime_maa.dll"))
        .unwrap()
        .commit();
    let cv = Cv::load().unwrap();
    let root = crate::test_support::resources().join("model");
    let mut det = Model::load(&root.join("beachcombing/beachcombing_det.onnx"), 0).unwrap();
    let mut seg = Model::load(&root.join("beachcombing/beach_seg.onnx"), 0).unwrap();
    let mut coast = Model::load(&root.join("coastal/coastal_seg.onnx"), 0).unwrap();
    let rows: Vec<[Vec<[f64; 6]>; 2]> =
        serde_json::from_slice(&fs::read(dir.join("boxes.json")).unwrap()).unwrap();
    for (i, row) in rows.iter().enumerate() {
        let read = |suffix: &str| fs::read(dir.join(format!("{i}.{suffix}"))).unwrap();
        let frame = read("bgr");
        let start = Instant::now();
        for (focus, expected) in [None, Some((64.5, 469.5))].into_iter().zip(row) {
            let hits = det.detect(&cv, &frame, focus, 0.01).unwrap();
            assert_eq!(hits.len(), expected.len(), "frame {i}");
            for (d, r) in hits.iter().zip(expected) {
                assert_eq!(d.id, r[0] as u8);
                assert!((d.score - r[1]).abs() < 1e-5);
                for (v, w) in d.rect.into_iter().zip(&r[2..]) {
                    assert!((v - w).abs() < 0.001, "frame {i} {v} {w}");
                }
            }
        }
        let detection = start.elapsed();
        let mask = seg.segment(&cv, &frame, false).unwrap();
        let labels = coast.segment(&cv, &frame, true).unwrap();
        let segmentation = start.elapsed() - detection;
        let sea = expand(&cv, &labels, 1);
        let pier = expand(&cv, &labels, 2);
        eprintln!(
            "frame {i} detection {detection:?} segmentation {segmentation:?} expansion {:?}",
            start.elapsed() - detection - segmentation
        );
        for (suffix, m) in [("mask", mask), ("ocean", sea), ("pier", pier)] {
            let reference = read(suffix);
            assert_eq!(m.len(), reference.len());
            assert_eq!(
                m.iter().zip(reference).filter(|(a, b)| **a != *b).count(),
                0,
                "frame {i} {suffix}"
            );
        }
    }
}

#[test]
#[ignore = "requires local Python BEACH_ORACLE chase trace"]
fn replay_chase() {
    use super::{
        motion::Walk,
        species::{Chase, Decision, Observation},
        tracking::{priority, project},
        Detection,
    };
    use serde_json::Value;
    let dir = PathBuf::from(env::var_os("BEACH_ORACLE").unwrap());
    let trace: Vec<Value> =
        serde_json::from_slice(&fs::read(dir.join("plan.json")).unwrap()).unwrap();
    let hit = |v: &Value| {
        v.as_array().map(|a| Detection {
            id: a[0].as_u64().unwrap() as u8,
            score: a[1].as_f64().unwrap(),
            rect: std::array::from_fn(|i| a[i + 2].as_f64().unwrap()),
            warning: None,
        })
    };
    let walk = |v: &Value| {
        let has = |key: &str| v.as_array().unwrap().iter().any(|s| s == key) as i8;
        Walk {
            side: has("right") - has("left"),
            forward: has("forward") - has("backward"),
        }
    };
    let mut chase = None;
    for (i, row) in trace.iter().enumerate() {
        let num = |k: &str| row[k].as_f64().unwrap();
        let d = hit(&row["target"]).unwrap();
        if row["start"] == true {
            chase = Some(Chase::new(d));
        }
        let c = chase.as_mut().unwrap();
        c.target = d;
        c.misses = num("misses") as u32;
        c.occluded = row["occluded"] == true;
        let (yaw, dy, scale) = (num("yaw"), num("dy") as i32, num("scale"));
        let shift = project(yaw, dy, scale);
        let hits: Vec<_> = row["hits"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(hit)
            .collect();
        assert_eq!(d.associate(&hits, shift), hit(&row["match"]), "match {i}");
        assert_eq!(priority(hits.iter().copied()), hit(&row["best"]));
        assert_eq!(d.preempt(&hits, 0.25), hit(&row["preempt"]));
        c.motion.predict(num("dt"), shift);
        if c.misses == 0 {
            c.motion.update(d.center(), false, yaw, dy);
        }
        let plan = c.plan(Observation {
            now: num("now"),
            prompt: row["prompt"] == true,
            held: row["held"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v == "primary_action"),
            walk: walk(&row["held"]),
            feet: num("feet"),
            scale,
            pitch: num("pitch") as i32,
            confidence: 0.25,
        });
        let expected = match plan.action {
            Decision::Tap => "catch_tap",
            Decision::Release => "catch_release",
            Decision::Wait => "wait_pose",
            Decision::Hold => "start_sneak",
            Decision::Approach => "approach",
        };
        assert_eq!(row["act"], expected, "frame {i}");
        assert_eq!(row["confirmed"], c.lock.confirmed);
        assert_eq!(row["waiting"], c.lock.waiting);
        let s = plan.steer;
        assert_eq!(Walk::bearing(s.bearing), walk(&row["walk"]));
        let (x, y) = c.motion.pos;
        let (u, v) = c.motion.vel;
        let (a, b) = c.motion.lead(0.25);
        for (j, value) in [x, y, u, v, a, b, s.angle, s.ahead, s.radial, s.bearing]
            .into_iter()
            .enumerate()
        {
            let oracle = row["values"][j].as_f64().unwrap();
            assert!(
                (value - oracle).abs() < 1e-8,
                "frame {i} value {j} {value} vs {oracle}"
            );
        }
    }
}

#[test]
#[ignore = "requires local Python BEACH_ORACLE coastal masks"]
fn replay_shore() {
    use super::{options::Direction, shore};
    let dir = PathBuf::from(env::var_os("BEACH_ORACLE").unwrap());
    let cv = Cv::load().unwrap();
    let rows: Vec<([Option<f64>; 8], [bool; 8])> =
        serde_json::from_slice(&fs::read(dir.join("coast.json")).unwrap()).unwrap();
    let mut surf = 0.;
    let mut plan = 0.;
    for (i, (expected, _checks)) in rows.iter().enumerate() {
        let read = |suffix: &str| fs::read(dir.join(format!("{i}.{suffix}"))).unwrap();
        let (f, o, p) = (read("bgr"), read("ocean"), read("pier"));
        let m = read("mask");
        let view = super::horizon::View {
            cv: &cv,
            frame: &f,
            ocean: &o,
            pier: &p,
            ground: &m,
        };
        assert_eq!(
            [
                super::horizon::sand(&m),
                view.level(),
                view.from_sand(),
                view.exit(1),
                view.distant(),
                view.sunset(),
                super::horizon::safe(&m, false),
                super::horizon::safe(&m, true)
            ],
            *_checks,
            "shore {i}"
        );
        let t = Instant::now();
        let water = shore::surf(&cv, &f, &o, &p).unwrap();
        surf += t.elapsed().as_secs_f64();
        assert_eq!(
            water
                .iter()
                .zip(read("water"))
                .filter(|(a, b)| **a != *b)
                .count(),
            0,
            "surf {i}"
        );
        for (j, angle) in expected.iter().enumerate() {
            let t = Instant::now();
            let actual = shore::plan(
                &cv,
                &water,
                if j < 4 { Direction::Cw } else { Direction::Ccw },
                (j & 2 != 0).then_some(&p),
                j & 1 != 0,
            );
            plan += t.elapsed().as_secs_f64();
            assert!(
                actual == *angle
                    || actual
                        .zip(*angle)
                        .is_some_and(|(a, b)| (a - b).abs() < 1e-8),
                "plan {i}/{j}: {actual:?} {angle:?}"
            );
        }
    }
    eprintln!(
        "surf {:.3}ms plan {:.3}ms",
        surf * 1000. / rows.len() as f64,
        plan * 125. / rows.len() as f64
    );
}

#[test]
#[ignore = "requires local Python BEACH_ORACLE oblique route masks"]
fn replay_sand() {
    use super::{
        lane, returning,
        route::{self, Mode},
        sand,
    };
    use serde_json::{json, Value};
    let cv = Cv::load().unwrap();
    let dir = PathBuf::from(env::var_os("BEACH_ORACLE").unwrap());
    let rows: Vec<Vec<Value>> =
        serde_json::from_slice(&fs::read(dir.join("routes.json")).unwrap()).unwrap();
    for (i, row) in rows.iter().enumerate() {
        let read = |suffix: &str| fs::read(dir.join(format!("{i}.{suffix}"))).unwrap();
        let (m, p, o) = (read("mask"), read("pier"), read("ocean"));
        let f = fs::read(dir.join(format!("{}.bgr", i % 9))).unwrap();
        let mut h = m.clone();
        sand::heal(&cv, &mut h, &f, Some(&p), Some(&o));
        assert_eq!(
            h.iter()
                .zip(read("healed"))
                .filter(|(a, b)| **a != *b)
                .count(),
            0,
            "heal {i}"
        );
        let sea = lane::ocean(&cv, &h, Some(&o));
        assert_eq!(
            sand::infer(&h, &sea, false),
            row[0].as_i64().unwrap() as i8,
            "direction {i}"
        );
        assert_eq!(
            sand::infer(&h, &sea, true),
            row[1].as_i64().unwrap() as i8,
            "strict {i}"
        );
        let ocean = sand::shrink(&cv, Some(&o));
        let pier = sand::shrink(&cv, Some(&p));
        let hint = returning::hint(
            &cv,
            &m,
            &f,
            &lane::ocean(&cv, &m, Some(&o)),
            &ocean,
            &pier,
            false,
        );
        assert_eq!(hint.is_none(), row[2].is_null(), "hint {i}");
        if let Some(v) = hint {
            assert!(
                (v.score - row[2][0].as_f64().unwrap()).abs() < 1e-7
                    && (v.yaw - row[2][1].as_f64().unwrap()).abs() < 1e-7,
                "hint {i} {v:?} {:?}",
                row[2]
            )
        }
        for (j, side) in [0, -1, 1].into_iter().enumerate() {
            let keys = returning::step(&cv, &m, Some(&f), &ocean, &pier, &[], side);
            assert_eq!(
                json!([keys.forward, keys.side]),
                row[4 + 2 * j],
                "return {i} {side}"
            );
            let plan = route::plan(&cv, &h, side, &[], Some(&p), &sea, false);
            let expected = &row[3 + 2 * j];
            assert_eq!(plan.is_none(), expected.is_null(), "route {i} {side}");
            if let Some(v) = plan {
                assert_eq!(
                    match v.mode {
                        Mode::Sand => "sand_edge",
                        Mode::Dry => "dry_sand",
                        Mode::Deep => "deep_edge",
                        Mode::Drift => "shoal_drift",
                    },
                    expected[0],
                    "mode {i} {side}"
                );
                assert!(
                    (v.bearing - expected[1].as_f64().unwrap()).abs() < 1e-7,
                    "bearing {i} {side} {v:?} {expected}"
                );
                assert_eq!(
                    json!([v.clear, v.shallow, v.wall]),
                    json!([expected[2], expected[3], expected[4]])
                );
                assert_eq!(
                    v.camera.map(|a| (a * 1e6).round()),
                    expected[5].as_f64().map(|a| (a * 1e6).round())
                );
                assert_eq!(
                    v.strafe,
                    match expected[6].as_str() {
                        Some("left") => -1,
                        Some("right") => 1,
                        _ => 0,
                    }
                );
            }
        }
    }
}

#[test]
#[ignore = "requires local Python BEACH_ORACLE shore motion traces"]
fn replay_progress() {
    use super::{
        landmarks::Landmarks,
        progress::{motion, scenery},
    };
    let dir = PathBuf::from(env::var_os("BEACH_ORACLE").unwrap());
    let cv = Cv::load().unwrap();
    let rows: Vec<(usize, String, usize, f64, [f64; 3], f64)> =
        serde_json::from_slice(&fs::read(dir.join("features.json")).unwrap()).unwrap();
    let verdict = |n, dy| (n >= 14 && dy >= 14., n >= 16 && dy < 14.);
    let mut different = 0;
    for (i, key, n, dy, scores, scene) in rows {
        let read = |name: String| fs::read(dir.join(name)).unwrap();
        let a = read(format!("{i}.bgr"));
        let sea = read(format!("{i}.ocean"));
        let b = read(format!("{key}.bgr"));
        let mask = read(format!("{key}.sea"));
        let old = Landmarks::extract(&cv, &a, &sea);
        let start = Instant::now();
        let current = Landmarks::extract(&cv, &b, &mask);
        let extract = start.elapsed();
        let start = Instant::now();
        let (count, distance) = old.displacement(&current).unwrap_or_default();
        let matched = start.elapsed();
        // The native descriptor can recover matches absent from ORB. Require
        // agreement whenever the original estimator established a motion.
        if n >= 14 {
            assert_eq!(verdict(n, dy), verdict(count, distance), "{key}");
        }
        if verdict(n, dy) != verdict(count, distance) {
            eprintln!("diff {key} {n} {dy:.2} vs {count} {distance:.2}");
            different += 1;
        }
        let start = Instant::now();
        for (s, expected) in [-1, 0, 1].into_iter().zip(scores) {
            let got = motion(&cv, &a, &b, s, &mask);
            assert!((got - expected).abs() < 1e-6, "{key} {s} {got} {expected}");
        }
        eprintln!(
            "features {key} {extract:?} {matched:?} {:?}",
            start.elapsed()
        );
        assert!((scenery(&a, &b, Some(&mask)) - scene).abs() < 1e-6);
    }
    eprintln!("shore verdict differences {different}");
}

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

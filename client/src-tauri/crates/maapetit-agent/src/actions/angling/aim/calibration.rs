//! Read and atomically update the same per-viewport fit as FlickCalibration.
//! A trial's candidate axes, detector evidence and session latency never reach disk.
use super::Area;
use petit_game::{FlickAxis, FlickDirection, FlickModel};
use serde_json::{json, Value};
use std::{
    fs, io,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

const VERSION: u64 = 5;
const OBSERVER: &str = "fish_relative_v1";
const MODEL: &str = "response_affine_xy_v1";

pub(super) struct Calibration {
    path: PathBuf,
    mode: &'static str,
    content: [i32; 2],
}

impl Calibration {
    pub(super) fn open(root: &Path, area: Area, [w, h]: [i32; 2]) -> Option<Self> {
        let mode = match area {
            Area::Coast => "coastal",
            Area::Lake => "pond",
            Area::Bridge => return None,
        };
        let path = root
            .join("config/flick_calibration")
            .join(format!("{mode}-{w}x{h}.json"));
        Some(Self {
            path,
            mode,
            content: [w, h],
        })
    }

    pub(super) fn load(&self) -> Option<FlickModel> {
        let mut data: Value = serde_json::from_slice(&fs::read(&self.path).ok()?).ok()?;
        if data.get("version")?.as_u64() != Some(VERSION)
            || data["observer"] != OBSERVER
            || data["model"] != MODEL
            || data["mode"] != self.mode
            || data["content_size"] != json!(self.content)
        {
            return None;
        }
        let mut axis = |key: &str, direction| {
            let value = data.get_mut(key)?.take();
            if value.is_null() {
                return Some(FlickAxis::default());
            }
            let fit: FlickAxis = serde_json::from_value(value).ok()?;
            fit.valid(direction).then_some(fit)
        };
        let axes = [axis("x", FlickDirection::X)?, axis("y", FlickDirection::Y)?];
        axes.iter().any(|a| a.weight > 0.).then_some(FlickModel {
            axes,
            ..Default::default()
        })
    }

    pub(super) fn save(&self, model: &FlickModel) -> io::Result<()> {
        let [x, y] = model.axes.map(|axis| (axis.weight > 0.).then_some(axis));
        let doc = json!({
            "version": VERSION,
            "observer": OBSERVER,
            "model": MODEL,
            "mode": self.mode,
            "content_size": self.content,
            "x": x,
            "y": y,
        });
        write(&self.path, &doc)
    }
}

fn write(path: &Path, doc: &Value) -> io::Result<()> {
    let dir = path
        .parent()
        .expect("calibration file is inside the config directory");
    fs::create_dir_all(dir)?;
    let mut tmp = NamedTempFile::new_in(dir)?;
    serde_json::to_writer(&mut tmp, doc)?;
    tmp.persist(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use petit_game::FlickSample;
    #[test]
    fn read_the_python_x_only_fit_and_continue_on_a_second_axis() {
        let root = tempfile::tempdir().unwrap();
        let cache = Calibration::open(root.path(), Area::Coast, [1920, 1080]).unwrap();
        // FlickCalibration.save after Sample(500,175,0,150,2,True).
        write(
            &cache.path,
            &json!({
                "version":5,"observer":"fish_relative_v1","model":"response_affine_xy_v1",
                "mode":"coastal","content_size":[1920,1080],"x":{
                    "weight":0.9396825693811494,"weight_sq":0.8830033311987586,"az":0.0,"azz":0.0,
                    "b":0.32888889928340226,"bz":0.0,"residual_scale":0.004,"accepted_casts":1,
                    "x_second":0.11511111474919078
                },"y":null
            }),
        )
        .unwrap();
        let mut session = super::super::Adaptation::load(cache);
        let mut trial = session.start(true).unwrap();
        assert!((trial.gain(FlickDirection::X, 0.) - 500. / 175.).abs() < 1e-12);
        assert_eq!(trial.gain(FlickDirection::Y, 0.), 3.2);
        trial.best[1] = Some(FlickSample {
            u: 540,
            d: 60.,
            z: 0.,
            expected: 160.,
            sigma: 2.,
            direct: true,
            frame_span: 720.,
            perspective: 0.,
            quality_override: None,
        });
        let cache = Calibration::open(root.path(), Area::Coast, [1920, 1080]).unwrap();
        session.finish(&trial, false);
        assert_eq!(cache.load().unwrap().axes[1].weight, 0.);
        session.finish(&trial, true);
        let saved = cache.load().unwrap();
        assert_eq!(saved.axes[0], trial.frozen[0]);
        assert_eq!(saved.axes[1].accepted_casts, 1);
    }

    #[test]
    fn restart_restores_only_the_confirmed_axes_for_the_same_water_and_content() {
        let root = tempfile::tempdir().unwrap();
        let cache = Calibration::open(root.path(), Area::Lake, [1920, 1200]).unwrap();
        let mut model = FlickModel::default();
        let mut trial = model.snapshot();
        trial.best[1] = Some(FlickSample {
            u: 540,
            d: 60.,
            z: 0.,
            expected: 160.,
            sigma: 2.,
            direct: true,
            frame_span: 720.,
            perspective: 0.,
            quality_override: None,
        });
        model.commit(&trial, true);
        model.detectors[1].candidate = Some(model.axes[1].rescaled(2.));
        cache.save(&model).unwrap();
        let stored = cache.load().unwrap();
        assert_eq!(stored.axes, model.axes);
        assert!(stored.detectors[1].candidate.is_none());
        assert_ne!(
            stored.snapshot().gain(FlickDirection::Y, 0.),
            model.snapshot().gain(FlickDirection::Y, 0.)
        );
        assert!(Calibration::open(root.path(), Area::Coast, [1920, 1200])
            .unwrap()
            .load()
            .is_none());
        assert!(Calibration::open(root.path(), Area::Lake, [1920, 1080])
            .unwrap()
            .load()
            .is_none());

        let original: Value = serde_json::from_slice(&fs::read(&cache.path).unwrap()).unwrap();
        assert!(original["x"].is_null());
        for (key, value) in [
            ("mode", json!("coastal")),
            ("version", json!(4)),
            ("content_size", json!([1920, 1080])),
            ("observer", json!("screen")),
            ("y", Value::Null),
        ] {
            let mut bad = original.clone();
            bad[key] = value;
            write(&cache.path, &bad).unwrap();
            assert!(cache.load().is_none());
        }
        for (key, value) in [
            ("accepted_casts", json!(0)),
            ("weight", json!(false)),
            ("weight_sq", json!(0.)),
            ("unknown", json!(1.)),
            ("x_second", json!(64.)),
        ] {
            let mut bad = original.clone();
            bad["y"][key] = value;
            write(&cache.path, &bad).unwrap();
            assert!(cache.load().is_none(), "{key}");
        }
        fs::write(&cache.path, b"{").unwrap();
        assert!(cache.load().is_none());
    }
}

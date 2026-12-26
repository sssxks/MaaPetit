//! Desktop fishing inputs and outputs are 1280×720 reference pixels.
//! A terrain cell is 4×3.75 pixels. Shore distances are fractions of height.
mod inland;
mod model;
#[cfg(test)]
mod replay;
mod water;

use crate::actions::{template::hsv, vision::Frame};
use model::Model;
use petit_hud::{self as hud, Fish, ReticleCandidate, ReticleDetector};
use std::{
    env,
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, &'static str>;
pub(super) fn canal(bgr: &[u8]) -> Vec<u8> {
    water::bazaar::<3>(bgr)
}
const FRAME_ERROR: &str = "钓鱼识别需要 1280×720 的画面。";
const TEMPLATE_ERROR: &str = "无法读取抛竿准星模板。";

pub(in crate::actions::angling) struct Scan {
    pub(in crate::actions::angling) fish: Vec<Fish>,
    /// 0 land, 1 water, 2 pier or bridge. Row-major, 320×192.
    mask: Vec<u8>,
}

pub(in crate::actions::angling) fn point(fish: &Fish) -> [f32; 3] {
    let [x, y] = fish.center().map(|v| v as f32);
    [x, y, (x - 640.).hypot(y - 420.)]
}

impl Scan {
    pub(in crate::actions::angling) fn points(&self) -> Vec<[f32; 3]> {
        self.fish.iter().map(point).collect()
    }
    pub(super) fn ocean_left(&self) -> Option<bool> {
        water::ocean_left(&self.mask)
    }

    pub(super) fn boundaries(&self) -> (Option<petit_task::Shore>, Option<petit_task::PierEdge>) {
        let (coast, edge) = hud::boundaries(&self.mask);
        let shore = coast.map(|c| petit_task::Shore {
            normal: c.normal,
            distance: c.distance,
            pier_offset: c.pier_offset,
        });
        (
            shore,
            edge.map(|e| petit_task::PierEdge {
                normal: e.normal,
                distance: e.distance,
            }),
        )
    }
}

#[derive(Clone, Copy)]
enum Scene {
    Coast,
    Confirm,
    Inland,
    Bazaar,
}

fn unobstructed(bgra: &[u8], fish: &Fish) -> bool {
    let [x, y, _] = point(fish);
    if !(0.0..1280.).contains(&x) || !(0.0..720.).contains(&y) {
        return false;
    }
    let x = x.round_ties_even() as usize;
    let y = y.round_ties_even() as usize;
    if y < 90 || (x >= 1150 && y >= 515) || (x < 192 && y >= 633) {
        return false;
    }
    if x >= 420 || y >= 318 {
        return true;
    }
    // Only hide the quest tracker's warm glyphs plus a 7×5 outline, not
    // every shadow swimming under the transparent quest area.
    for row in (y - 2).max(90)..=(y + 2).min(317) {
        for col in x.saturating_sub(3)..=(x + 3).min(419) {
            if row >= 272 && col >= 245 {
                continue;
            }
            let [b, g, r, _] = bgra.as_chunks::<4>().0[row * 1280 + col].map(i32::from);
            let [h, s, v] = hsv(r, g, b);
            if (13..=45).contains(&h) && s >= 30 && v >= 155 {
                return false;
            }
        }
    }
    true
}

fn scan(mut fish: Vec<Fish>, mask: Vec<u8>, scene: Scene) -> Scan {
    if matches!(scene, Scene::Coast | Scene::Confirm) && !fish.is_empty() && !water::open_sea(&mask)
    {
        fish.clear();
    }
    fish.retain(|fish| {
        let [x, y, d] = point(fish);
        if !(0.0..1280.).contains(&x) || !(0.0..720.).contains(&y) {
            return false;
        }
        if ((x - 640.) / 78.).powi(2) + ((y - 420.) / 54.).powi(2) <= 1. {
            return false;
        }
        match scene {
            // The desktop camera can see a wider strip of shallow water
            // than the touch controller. Round once at the reference
            // resolution before looking up the segmented pier.
            Scene::Coast | Scene::Confirm => {
                // The verification pass applies the wider limit for its
                // current angle, always following the original fish.
                (matches!(scene, Scene::Confirm)
                    || petit_game::CoastalReach::Patrol.contains(y.into(), d.into()))
                    && water::at(&mask, x.round_ties_even().min(1279.), y.round_ties_even()) != 2
                    && water::near_sea(&mask, fish.center())
            }
            Scene::Inland => {
                y >= 115.
                    && d <= 560.
                    && !((292.0..332.).contains(&y) && (x - 640.).abs() < 72.)
                    && water::at(&mask, x, y) == 1
                    && water::same_pond(&mask, x, y)
            }
            Scene::Bazaar => {
                y >= 92.
                    && !(x < 384. && y < 270.)
                    && ((x - 640.) / 345.).powi(2) + ((y - 445.) / 248.).powi(2) <= 1.
                    && water::at(&mask, x, y) == 1
            }
        }
    });
    Scan { fish, mask }
}

pub(in crate::actions::angling) struct Vision {
    root: PathBuf,
    view: Vec<u8>,
    detector: Model,
    sea: Model,
    pond: Option<Model>,
    version: inland::Version,
    classifier: Model,
    rings: ReticleDetector,
}

impl Vision {
    pub(in crate::actions::angling) fn load() -> Result<Self> {
        Self::open(Path::new("resource"))
    }

    fn open(root: &Path) -> Result<Self> {
        let sdk = env::var_os("MAAFW_BINARY_PATH")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                env::current_exe()
                    .ok()
                    .map(|exe| exe.with_file_name("maafw"))
            })
            .ok_or("未找到 MaaFramework 目录。")?;
        ort::init_from(sdk.join("onnxruntime_maa.dll"))
            .map_err(|_| "无法加载钓鱼推理库。")?
            .commit();
        let pattern = |file: &str| -> Result<Vec<u8>> {
            let image = image::open(root.join("image/fishing").join(file))
                .map_err(|_| TEMPLATE_ERROR)?
                .into_luma8();
            if image.dimensions() != (30, 36) {
                return Err(TEMPLATE_ERROR);
            }
            Ok(image.into_raw())
        };
        let rings = ReticleDetector::new(
            &pattern("cast_bobber_miss.png")?,
            &pattern("cast_bobber_hit.png")?,
        )
        .ok_or(TEMPLATE_ERROR)?;
        Ok(Self {
            root: root.into(),
            view: vec![0; hud::VIEW_BYTES],
            rings,
            detector: Model::open(&root.join("model/fish/fish_det.onnx"), 640, 384, 3)?,
            sea: Model::open(&root.join("model/coastal/coastal_seg.onnx"), 320, 192, 2)?,
            classifier: Model::open(&root.join("model/coastal/reticle_cls.onnx"), 96, 96, 1)?,
            pond: None,
            version: inland::Version::V7,
        })
    }

    pub(in crate::actions::angling) fn set_line_model(&mut self, name: &str) {
        let version = match name.trim().to_ascii_lowercase().as_str() {
            "v4" => inland::Version::Classic,
            "v6" => inland::Version::V6,
            _ => inland::Version::V7,
        };
        if version != self.version {
            self.version = version;
            self.pond = None;
        }
    }

    fn prepare(&mut self, frame: &Frame<'_>) -> Result<()> {
        if (frame.width(), frame.height()) != (1280, 720) {
            return Err(FRAME_ERROR);
        }
        self.prepare_bgr(frame.bgr())
    }

    fn prepare_bgr(&mut self, pixels: &[u8]) -> Result<()> {
        if pixels.len() != 1280 * 720 * 3 {
            return Err(FRAME_ERROR);
        }
        for (out, &[b, g, r]) in self
            .view
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(pixels.as_chunks::<3>().0)
        {
            *out = [b, g, r, 255];
        }
        Ok(())
    }

    fn shadows(&mut self, decode: fn(&hud::FishOutput) -> Vec<Fish>) -> Result<Vec<Fish>> {
        let mut fish = self.detector.fish(&self.view, decode)?;
        fish.retain(|f| unobstructed(&self.view, f));
        Ok(fish)
    }

    /// A shadow can still reach the float after leaving the patrol's
    /// casting zone. Do not apply walking, pier or player-distance gates.
    pub(super) fn near_float(&mut self, bgr: &[u8], drop: [i32; 2]) -> Result<bool> {
        self.prepare_bgr(bgr)?;
        let mut shadows = self.shadows(hud::coastal_shadows)?;
        shadows.retain(|fish| {
            let [x, y] = fish.center();
            (x - f64::from(drop[0])).powi(2) + (y - f64::from(drop[1])).powi(2) <= 185.0 * 185.0
        });
        if shadows.is_empty() {
            return Ok(false);
        }
        let mask = self.sea.segment(&self.view, water::coast)?;
        Ok(water::open_sea(&mask)
            && shadows
                .iter()
                .any(|fish| water::near_sea(&mask, fish.center())))
    }

    /// Both detectors must see the same capture. Convert BGR to the
    /// model view once, even during a held cast with a visible ring.
    pub(super) fn aim(
        &mut self,
        frame: &Frame<'_>,
        held: bool,
    ) -> Result<(Vec<Fish>, Option<ReticleCandidate>)> {
        self.prepare(frame)?;
        let fish = self.shadows(hud::detect_fish)?;
        let ring = if held { self.locate()? } else { None };
        Ok((fish, ring))
    }

    pub(in crate::actions::angling) fn scan(&mut self, frame: &Frame<'_>) -> Result<Scan> {
        self.prepare(frame)?;
        self.observe(Scene::Coast)
    }

    pub(super) fn confirm(&mut self, frame: &Frame<'_>) -> Result<Scan> {
        self.prepare(frame)?;
        self.observe(Scene::Confirm)
    }

    pub(in crate::actions::angling) fn inland(&mut self, frame: &Frame<'_>) -> Result<Scan> {
        self.prepare(frame)?;
        self.observe(Scene::Inland)
    }
    pub(in crate::actions::angling) fn bazaar(&mut self, frame: &Frame<'_>) -> Result<Scan> {
        self.prepare(frame)?;
        self.observe(Scene::Bazaar)
    }

    fn observe(&mut self, scene: Scene) -> Result<Scan> {
        let mask = match scene {
            Scene::Coast | Scene::Confirm => self.sea.segment(&self.view, water::coast)?,
            Scene::Inland => {
                let model = match &mut self.pond {
                    Some(model) => model,
                    None => self.pond.insert(self.version.load(&self.root)?),
                };
                model.inland(&self.view)?
            }
            Scene::Bazaar => water::bazaar::<4>(&self.view),
        };
        let fish = self.shadows(match scene {
            Scene::Coast | Scene::Confirm => hud::coastal_shadows,
            Scene::Inland | Scene::Bazaar => hud::detect_fish,
        })?;
        Ok(scan(fish, mask, scene))
    }

    /// Candidate centers include the template's vertical correction.
    pub(in crate::actions::angling) fn reticle(
        &mut self,
        frame: &Frame<'_>,
    ) -> Result<Option<ReticleCandidate>> {
        self.prepare(frame)?;
        self.locate()
    }
    fn locate(&mut self) -> Result<Option<ReticleCandidate>> {
        for proposal in self.rings.candidates(&self.view) {
            if let Some(hit) = self.classifier.classify(&self.view, proposal)? {
                return Ok(Some(hit));
            }
        }
        Ok(None)
    }
}

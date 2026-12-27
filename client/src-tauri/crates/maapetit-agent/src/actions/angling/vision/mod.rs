//! Desktop fishing inputs and outputs are 1280×720 reference pixels.
//! A terrain cell is 4×3.75 pixels. Shore distances are fractions of height.
mod inland;
#[cfg(test)]
mod replay;
mod water;

use crate::actions::{template::hsv, vision::Frame};
use petit_hud::{self as hud, Fish, ReticleCandidate};
use petit_onnx::{FishDetector, Reticle, Segmenter};
use std::{
    env,
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, &'static str>;
pub(super) fn canal(bgr: &[u8]) -> Vec<u8> {
    water::bazaar::<3>(bgr)
}
const FRAME_ERROR: &str = "钓鱼识别需要 1280×720 的画面。";

pub(in crate::actions::angling) struct Scan {
    pub(in crate::actions::angling) fish: Vec<Fish>,
    /// 0 land, 1 water, 2 pier or bridge. Row-major, 320×192.
    mask: Vec<u8>,
    // A real open-water shadow still breaks a dry spell outside casting range.
    saw_shadow: bool,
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
    let mut saw_shadow = false;
    fish.retain(|fish| {
        let [x, y, d] = point(fish);
        if !(0.0..1280.).contains(&x) || !(0.0..720.).contains(&y) {
            return false;
        }
        if matches!(scene, Scene::Coast | Scene::Confirm) {
            if water::at(&mask, x.round_ties_even().min(1279.), y.round_ties_even()) == 2
                || !hud::near_sea(&mask, fish.center())
            {
                return false;
            }
            saw_shadow = true;
        }
        if ((x - 640.) / 78.).powi(2) + ((y - 420.) / 54.).powi(2) <= 1. {
            return false;
        }
        match scene {
            Scene::Coast => petit_game::CoastalReach::Patrol.contains(y.into(), d.into()),
            // The second angle has its own wider reach envelope.
            Scene::Confirm => true,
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
    Scan {
        fish,
        mask,
        saw_shadow,
    }
}

/// The held camera starts at a different angle from the patrol camera.
pub(super) enum AimView {
    Ready,
    Inland,
    Coast { refresh: bool, tracking: bool },
}

fn glare(ring: Option<ReticleCandidate>, tracking: bool) -> Option<[i32; 2]> {
    // The first association after zoom and the solid hit verification
    // must be able to see the target underneath the ring.
    ring.filter(|r| tracking && r.state == hud::ReticleState::Miss)
        .map(|r| [r.cx, r.cy])
}

fn inside_glare(fish: &Fish, [cx, cy]: [i32; 2]) -> bool {
    let [x, y] = fish.center();
    ((x - f64::from(cx)) / 78.).powi(2) + ((y - f64::from(cy)) / 54.).powi(2) <= 1.
}

pub(in crate::actions::angling) struct Vision {
    root: PathBuf,
    view: Vec<u8>,
    detector: FishDetector,
    tuning: petit_game::ShadowSensitivity,
    sea: Segmenter,
    held_sea: Option<Vec<u8>>,
    pond: Option<Segmenter>,
    version: inland::Version,
    classifier: Reticle,
}

fn branch(gold: bool) -> &'static str {
    if gold {
        "ai_gold"
    } else {
        "ai_fish"
    }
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
        Ok(Self {
            root: root.into(),
            view: vec![0; hud::VIEW_BYTES],
            detector: FishDetector::load(root)?,
            tuning: Default::default(),
            sea: Segmenter::three_classes(&root.join("model/coastal/coastal_seg.onnx"))?,
            classifier: Reticle::load(root)?,
            held_sea: None,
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

    fn coastal_shadows(&mut self) -> Result<Vec<Fish>> {
        let normal = self.tuning.scale(branch(false));
        let gold = self.tuning.scale(branch(true));
        self.shadows(|output| hud::coastal_shadows(output, normal, gold))
    }

    fn shadows(&mut self, decode: impl FnOnce(&hud::FishOutput) -> Vec<Fish>) -> Result<Vec<Fish>> {
        let mut fish = self.detector.detect(&self.view, decode)?;
        let pixels = self.view.as_chunks::<4>().0;
        fish.retain(|f| {
            let [_, _, w, h] = f.bounds;
            let compact = w.round_ties_even().max(h.round_ties_even()) <= 45.;
            unobstructed(&self.view, f)
                && !(f.gold && compact && hud::near_beacon(pixels, 1280, f.center()))
        });
        Ok(fish)
    }

    /// A shadow can still reach the float after leaving the patrol's
    /// casting zone. Do not apply walking, pier or player-distance gates.
    pub(super) fn near_float(&mut self, bgr: &[u8], drop: [i32; 2]) -> Result<bool> {
        self.prepare_bgr(bgr)?;
        let mut shadows = self.coastal_shadows()?;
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
                .any(|fish| hud::near_sea(&mask, fish.center())))
    }

    fn held_shadows(&mut self, refresh: bool, exclude: Option<[i32; 2]>) -> Result<Vec<Fish>> {
        if refresh {
            self.held_sea = None;
        }
        let mut fish = self.coastal_shadows()?;
        if let Some(center) = exclude {
            fish.retain(|f| !inside_glare(f, center));
        }
        if fish.is_empty() {
            return Ok(fish);
        }

        // A pier or player exclusion at this new camera angle would lose
        // shallow fish. Only check distance to open sea, as for the float.
        let sea = match &mut self.held_sea {
            Some(mask) => mask,
            None => self
                .held_sea
                .insert(self.sea.segment(&self.view, water::coast)?),
        };
        if water::open_sea(sea) {
            fish.retain(|f| hud::near_sea(sea, f.center()));
        } else {
            fish.clear();
        }
        Ok(fish)
    }

    /// Both detectors must see the same capture. Convert BGR to the
    /// model view once, even during a held cast with a visible ring.
    pub(super) fn aim(
        &mut self,
        frame: &Frame<'_>,
        view: AimView,
    ) -> Result<(Vec<Fish>, Option<ReticleCandidate>)> {
        self.prepare(frame)?;
        let ring = if matches!(view, AimView::Ready) {
            None
        } else {
            self.locate()?
        };
        let fish = match view {
            AimView::Ready | AimView::Inland => self.shadows(hud::detect_fish)?,
            AimView::Coast { refresh, tracking } => {
                self.held_shadows(refresh, glare(ring, tracking))?
            }
        };
        Ok((fish, ring))
    }

    pub(super) fn relocated(&mut self) {
        self.held_sea = None;
    }

    pub(super) fn scan(&mut self, frame: &Frame<'_>, now: f64) -> Result<Scan> {
        self.prepare(frame)?;
        let scan = self.observe(Scene::Coast)?;
        self.tuning
            .patrol(now, water::ocean_ratio(&scan.mask), scan.saw_shadow);
        Ok(scan)
    }

    pub(super) fn verified(&mut self, now: f64, gold: bool, accepted: bool) {
        self.tuning.verify(now, branch(gold), accepted);
    }

    pub(super) fn missed_probe(&mut self, gold: bool) {
        self.tuning.missed_probe(branch(gold));
    }

    pub(super) fn hit(&mut self, now: f64, gold: bool) {
        self.tuning.hit(now, branch(gold));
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
        let fish = match scene {
            Scene::Coast | Scene::Confirm => self.coastal_shadows()?,
            Scene::Inland | Scene::Bazaar => self.shadows(hud::detect_fish)?,
        };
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
        self.classifier.locate(&self.view)
    }
}

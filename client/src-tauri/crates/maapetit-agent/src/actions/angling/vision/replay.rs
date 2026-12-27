use super::*;

fn fish(x: f32, y: f32) -> Fish {
    Fish {
        bounds: [x - 10., y - 5., 20., 10.],
        score: 0.85,
        gold: false,
    }
}

#[test]
fn reject_hud_player_pier_and_out_of_reach() {
    let mut mask = vec![1; hud::AREA];
    mask[64 * 320 + 125] = 2;
    let mut bgra = vec![0; hud::VIEW_BYTES];
    let i = (200 * 1280 + 349) * 4;
    bgra[i..i + 4].copy_from_slice(&[25, 198, 236, 255]);
    assert!(!unobstructed(&bgra, &fish(350., 200.)));
    assert!(unobstructed(&bgra, &fish(380., 200.)));
    assert!(unobstructed(&bgra, &fish(192., 659.)));
    assert!(!unobstructed(&bgra, &fish(191., 659.)));
    assert!(!unobstructed(&bgra, &fish(1150., 515.)));
    let scene = scan(
        vec![
            fish(500., 300.),
            fish(500., 300. - 60.),
            fish(650., 399.),
            fish(1200., 300.),
            fish(800., 460.),
            fish(156., 355.),
            fish(500., 129.5),
        ],
        mask,
        Scene::Coast,
    );
    assert_eq!(
        scene.points(),
        [
            [500., 300., 140.0f32.hypot(120.)],
            [800., 460., 160.0f32.hypot(40.)],
            [156., 355., 484.0f32.hypot(65.)],
        ]
    );
}

#[test]
fn unreachable_fish_break_a_dry_spell_but_reflections_over_a_pier_do_not() {
    let mut mask = vec![1; hud::AREA];
    let scene = scan(vec![fish(300., 120.)], mask.clone(), Scene::Coast);
    assert!(scene.saw_shadow);
    assert!(scene.fish.is_empty());
    mask[80 * 320 + 125] = 2;
    let pier = scan(vec![fish(500., 300.)], mask, Scene::Coast);
    assert!(!pier.saw_shadow);
    assert!(pier.fish.is_empty());
}

#[test]
fn shore_buffer_keeps_shallow_fish_but_never_the_pier_or_a_small_pool() {
    let mut mask = vec![0; hud::AREA];
    for row in mask.as_chunks_mut::<320>().0 {
        row[..120].fill(1);
    }
    mask[80 * 320 + 125] = 2;
    let wet = scan(
        vec![
            Fish {
                bounds: [489., 295., 21., 10.],
                ..fish(500., 300.)
            },
            fish(500., 270.),
            fish(504., 270.),
        ],
        mask,
        Scene::Coast,
    );
    assert_eq!(wet.fish.len(), 1);
    assert_eq!(wet.fish[0].center(), [500., 270.]);

    let mut pool = vec![0; hud::AREA];
    pool[80 * 320 + 125] = 1;
    assert!(scan(vec![fish(500., 300.)], pool, Scene::Coast)
        .fish
        .is_empty());
}

#[test]
fn hold_excludes_a_halo_only_after_reacquiring_the_target() {
    use hud::ReticleState::{Hit, Miss, Red};
    let ring = |state| {
        Some(ReticleCandidate {
            cx: 420,
            cy: 300,
            state,
            score: 0.98,
        })
    };
    assert!(glare(ring(Miss), false).is_none());
    for state in [Red, Hit] {
        assert!(glare(ring(state), true).is_none());
    }
    let mask = glare(ring(Miss), true).unwrap();
    assert!(inside_glare(&fish(498., 300.), mask));
    assert!(inside_glare(&fish(420., 246.), mask));
    assert!(!inside_glare(&fish(420., 245.), mask));
    assert!(!inside_glare(&fish(482., 340.), mask));
}

#[test]
#[ignore = "requires MAAFW_BINARY_PATH containing the packaged MaaFramework and ONNX runtimes"]
fn packaged_fishing_models() {
    crate::test_support::load_runtime().unwrap();
    let mut v = Vision::open(&crate::test_support::resources()).unwrap();
    let sea = v.observe(Scene::Coast).unwrap();
    assert!(sea.points().is_empty());
    assert_eq!(sea.mask.len(), hud::AREA);
    for version in ["v4", "v6", "v7"] {
        v.set_line_model(version);
        assert!(v.observe(Scene::Inland).unwrap().fish.is_empty());
    }
    assert!(v.locate().unwrap().is_none());
    let ring = ReticleCandidate {
        cx: 650,
        cy: 260,
        state: hud::ReticleState::Unknown,
        score: 0.8,
    };
    assert!(v.classifier.classify(&v.view, ring).unwrap().is_none());
    assert!(v.observe(Scene::Bazaar).unwrap().fish.is_empty());
    if let Some(root) = env::var_os("MAAPETIT_ANGLING_REPLAY") {
        coastal_replay(&mut v, Path::new(&root));
        recorded_fish(&mut v, Path::new(&root));
    }
}
fn coastal_replay(vision: &mut Vision, root: &Path) {
    for name in ["eval12.png", "eval22.png"] {
        let mut image = image::open(root.join(name)).unwrap().into_rgba8();
        assert_eq!(image.dimensions(), (1280, 576));
        for p in image.pixels_mut() {
            p.0.swap(0, 2);
        }
        hud::desktop_view(image.as_raw(), &mut vision.view).unwrap();
        let sea = vision.observe(Scene::Coast).unwrap();
        let (shore, edge) = sea.boundaries();
        let shore = shore.unwrap();
        if name == "eval12.png" {
            assert!(edge.is_some());
        }
        assert_eq!(shore.pier_offset.is_some(), name == "eval12.png");
        assert!(shore.normal[1] < -0.7);
        assert!(vision.locate().unwrap().is_none());
    }
}

fn recorded_fish(vision: &mut Vision, root: &Path) {
    use maa_framework::buffer::MaaImageBuffer;
    use std::{fs::File, io::Read};
    let mut archive =
        zip::ZipArchive::new(File::open(root.join("datasets/fish_det_v7.zip")).unwrap()).unwrap();

    crate::test_support::with_tasker(|_| {
        for key in [
            "rv_RN0053",
            "rv_RN0056",
            "rv_RN0061",
            "rv_RN0101",
            "rv_RN0248",
            "rv_RN0249",
            "rv_RN0308",
            "bz_IN0128",
            "bz_IN0168",
            "v2_gold_0.2.0_da_0064",
        ] {
            let name = archive
                .file_names()
                .find(|s| s.starts_with(&format!("fish_det_v7/images/val/{key}")))
                .unwrap()
                .to_owned();
            let mut bytes = Vec::new();
            archive.by_name(&name)?.read_to_end(&mut bytes)?;
            let mut image = MaaImageBuffer::new()?;
            image.set_encoded(&bytes)?;
            if (image.width(), image.height()) != (1280, 720) {
                image.resize(1280, 720)?;
            }
            vision.prepare_bgr(image.raw_data().unwrap())?;
            let raw = vision.shadows(hud::detect_fish)?;
            let scan = vision.observe(if key.starts_with("bz") {
                Scene::Bazaar
            } else if key.starts_with("rv") {
                Scene::Inland
            } else {
                Scene::Coast
            })?;
            let ring = vision.locate()?;
            assert!(!raw.is_empty(), "{key}");
            assert_eq!(
                scan.fish.is_empty(),
                matches!(key, "rv_RN0061" | "rv_RN0308" | "bz_IN0128"),
                "{key}"
            );
            if key.starts_with("v2_gold") {
                let center = scan.fish[0].center().map(|v| v.round_ties_even() as i32);
                assert!(vision.near_float(image.raw_data().unwrap(), center)?);
            }
            match key {
                "rv_RN0053" | "rv_RN0248" => {
                    assert_eq!(ring.unwrap().state, hud::ReticleState::Hit)
                }
                "rv_RN0056" | "rv_RN0061" => {
                    assert_eq!(ring.unwrap().state, hud::ReticleState::Miss)
                }
                "bz_IN0168" | "rv_RN0101" => assert!(ring.is_none()),
                "v2_gold_0.2.0_da_0064" => assert!(scan.fish[0].gold),
                _ => {}
            }
        }
        Ok(())
    })
    .unwrap();
}

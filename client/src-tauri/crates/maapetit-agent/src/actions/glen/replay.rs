use super::{super::color_template::Template, grid};
use std::path::Path;
const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../../");
fn warning() -> Template {
    Template::load(&Path::new(ROOT).join("resource/image/glenn_sell_undonated_warn.png")).unwrap()
}
pub(super) fn fixture(i: usize) -> Vec<u8> {
    let name = [
        "0_main",
        "1_blackband_3star",
        "2_undonated_1star",
        "3_qty14_1star",
    ][i];
    let mut data = image::open(
        Path::new(ROOT).join(format!("tests/fixtures/glenn_sell/glenn_sell_{name}.png")),
    )
    .unwrap()
    .into_rgb8()
    .into_raw();
    for p in data.as_chunks_mut::<3>().0 {
        p.swap(0, 2);
    }
    data
}

#[test]
fn identify_grid_and_preserve_existing_selection() {
    let warning = warning();
    for (i, selected) in [vec![], vec![11], vec![6, 11], vec![6, 11, 21]]
        .into_iter()
        .enumerate()
    {
        let data = fixture(i);
        let pixels = data.as_chunks::<3>().0;
        let rows = grid::rows(pixels);
        assert_eq!(rows.len(), 8, "{rows:?}");
        assert!(rows.iter().all(|r| r.len() == 4), "{rows:?}");
        let tiles = rows.into_iter().flatten().collect::<Vec<_>>();
        let actual = tiles
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.selected(pixels).then_some(i))
            .collect::<Vec<_>>();
        assert_eq!(actual, selected);
        assert_eq!(grid::bubble(pixels), i > 0);
        let warnings = tiles
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.warning(pixels, &warning).then_some(i))
            .collect::<Vec<_>>();
        match i {
            0 => assert_eq!(warnings, [5, 6, 12, 18]),
            2 => assert_eq!(warnings, [0, 6]),
            _ => {}
        }
    }
}

use super::{
    detail::Screen,
    plan::{Config, Plan},
    workflow::{self, Control, Result, Ui},
    Pixels, Region, Slot,
};
use serde_json::json;
use std::cell::Cell;

struct Panel<'a> {
    data: &'a [u8],
    count: Option<u32>,
    target: Slot,
    wrong_page: bool,
}

impl Screen for Panel<'_> {
    fn pixels(&self) -> &Pixels {
        self.data.as_chunks::<3>().0
    }
    fn text(&self, region: Region) -> Option<String> {
        Some(
            match region {
                [20, 0, 220, 65] => "格连商店",
                [105, 648, 115, 62] if self.wrong_page => "卖东西",
                [105, 648, 115, 62] => "买东西",
                [620, 625, 250, 90] => "出售物品",
                [880, 0, 160, 55] => "生物",
                [620, 185, 235, 58] => "花鮨",
                [620, 240, 235, 46] => "水生生物·海鱼",
                _ => "",
            }
            .into(),
        )
    }
    fn stock(&self, slot: Slot) -> Option<u32> {
        Some(if slot == self.target { 14 } else { 1 })
    }
    fn counter(&self, slot: Slot) -> Option<u32> {
        assert_eq!(slot, self.target);
        self.count
    }
}

struct Replay {
    target: Slot,
    before: Vec<u8>,
    selected: Vec<u8>,
    steps: Vec<(Control, Option<u32>)>,
    index: Cell<usize>,
    wrong_page: bool,
}
impl Replay {
    fn new(steps: impl FnOnce(Slot) -> Vec<(Control, Option<u32>)>) -> Self {
        let before = fixture(2);
        let target = grid::rows(before.as_chunks::<3>().0)[5][1];
        Self {
            target,
            before,
            selected: fixture(3),
            steps: steps(target),
            index: Cell::new(0),
            wrong_page: false,
        }
    }
    fn run(&self, limit: u32) -> (Result, Plan) {
        let mut plan = Plan::new(Config::default(), &json!({"fish":{"花鮨":limit}}));
        let status = workflow::select(self, &warning(), &mut plan);
        assert_eq!(self.index.get(), self.steps.len(), "{status:?}");
        (status, plan)
    }
}
impl Ui for Replay {
    type Frame<'a>
        = Panel<'a>
    where
        Self: 'a;
    fn capture(&self) -> Result<Panel<'_>> {
        let count = self
            .index
            .get()
            .checked_sub(1)
            .and_then(|i| self.steps[i].1);
        Ok(Panel {
            data: if count.is_some() {
                &self.selected
            } else {
                &self.before
            },
            count: count.filter(|&n| n > 0),
            target: self.target,
            wrong_page: self.wrong_page,
        })
    }
    fn perform(&self, control: Control) -> Result {
        let i = self.index.get();
        assert_eq!(self.steps.get(i).map(|s| s.0), Some(control), "step {i}");
        self.index.set(i + 1);
        Ok(())
    }
    fn log(&self, _: &str) {}
}

#[test]
fn adjust_to_quota_and_stop_without_selling() {
    use Control::*;
    for (quota, steps) in [
        (2, vec![(Minimum, Some(1)), (Increase, Some(2))]),
        (13, vec![(Decrease, Some(13))]),
    ] {
        let replay = Replay::new(|s| {
            let mut first = vec![(Inspect(s), Some(14))];
            first.extend(steps);
            first
        });
        let (status, plan) = replay.run(quota);
        status.unwrap();
        assert_eq!((plan.total, plan.slots), (quota, 1));
    }
}
#[test]
fn unreadable_counter_rolls_back_and_stuck_cancel_aborts() {
    use Control::*;
    let replay = Replay::new(|s| {
        vec![
            (Inspect(s), Some(14)),
            (Decrease, Some(0)),
            (Cancel(s), None),
            (Scroll, None),
            (Scroll, None),
        ]
    });
    let (status, plan) = replay.run(13);
    status.unwrap();
    assert_eq!(plan.total, 0);
    let replay = Replay::new(|s| {
        vec![
            (Inspect(s), Some(12)),
            (Cancel(s), Some(12)),
            (Cancel(s), Some(12)),
            (Cancel(s), Some(12)),
        ]
    });
    let (status, plan) = replay.run(13);
    assert!(status.unwrap_err().contains("撤销"));
    assert_eq!(plan.total, 0);
}
#[test]
fn buy_page_blocks_every_control_even_when_sell_text_is_visible() {
    let mut replay = Replay::new(|_| vec![]);
    replay.wrong_page = true;
    assert!(replay.run(13).0.is_err());
}

#[test]
#[ignore = "run the test executable from the resource root with MAAFW_BINARY_PATH"]
fn bundled_ocr_recognizes_shop_and_selected_fish(
) -> std::result::Result<(), Box<dyn std::error::Error>> {
    use maa_framework::{
        buffer::MaaImageBuffer, controller::Controller,
        custom_controller::CustomControllerCallback, resource::Resource, tasker::Tasker,
    };
    struct Offline;
    impl CustomControllerCallback for Offline {
        fn connect(&self) -> bool {
            true
        }
        fn request_uuid(&self) -> Option<String> {
            Some("test".into())
        }
    }
    struct ShopImage<'a> {
        tasker: &'a Tasker,
        reader: &'a std::cell::RefCell<super::Reader>,
        image: MaaImageBuffer,
        bytes: Vec<u8>,
    }
    impl Screen for ShopImage<'_> {
        fn pixels(&self) -> &Pixels {
            self.bytes.as_chunks::<3>().0
        }
        fn text(&self, region: Region) -> Option<String> {
            let query = json!({"roi":region,"expected":[".*"]}).to_string();
            let job = self
                .tasker
                .post_recognition("OCR", &query, &self.image)
                .ok()?;
            job.wait();
            let task = self.tasker.get_task_detail(job.id).ok()??;
            let detail = task.nodes.into_iter().last()??.recognition?.detail;
            let items = if detail["filtered"].as_array()?.is_empty() {
                &detail["all"]
            } else {
                &detail["filtered"]
            };
            Some(super::read_hits(
                serde_json::from_value(items.clone()).ok()?,
                region,
            ))
        }
        fn counter(&self, slot: Slot) -> Option<u32> {
            super::selected_count(self, slot, &mut self.reader.borrow_mut())
        }
    }

    crate::load_library("MaaFramework")?;
    let temp = tempfile::tempdir()?;
    maa_framework::configure_logging(&temp.path().to_string_lossy())?;
    let resource = Resource::new()?;
    resource.use_cpu()?;
    assert!(resource
        .post_ocr_model(&Path::new(ROOT).join("resource/model/ocr").to_string_lossy())?
        .wait()
        .succeeded());
    let controller = Controller::new_custom(Offline)?;
    assert!(controller.wait(controller.post_connection()?).succeeded());
    let tasker = Tasker::new()?;
    tasker.bind(&resource, &controller)?;
    let reader = std::cell::RefCell::new(super::Reader::load().unwrap());
    for (i, index) in [(0, 0), (1, 11), (2, 6), (3, 21)] {
        let bytes = fixture(i);
        let mut image = MaaImageBuffer::new()?;
        image.set(&bytes, 1280, 720)?;
        let screen = ShopImage {
            reader: &reader,
            tasker: &tasker,
            image,
            bytes,
        };
        assert!(screen.shop() && screen.creatures());
        if i == 0 {
            continue;
        }
        let slot = grid::rows(screen.pixels())[index / 4][index % 4];
        let detail = screen.detail(slot).expect("selected fish");
        assert_eq!(detail.name, ["", "黑带软棘鱼", "彩虹鱥", "花鮨"][i]);
        assert!(detail.category.contains("水生生物"));
        assert_eq!(detail.undonated, i == 2);
        assert_eq!(detail.quantity, if i == 3 { 14 } else { 1 });
    }
    Ok(())
}

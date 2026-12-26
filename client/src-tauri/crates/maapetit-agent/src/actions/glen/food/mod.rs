//! Windows workbench adapter. No checkout action is exposed.
mod backpack;
mod picker;
mod stack;

use super::{
    detail::{self, Screen},
    grid::{self, colors, patch, Region, Slot},
    input, message,
    workflow::{Result, Ui},
    ActionArgs, Context, Pixels, Reader, RefCell, Shop, View, INTERRUPTED,
};
use chrono::Utc;
use petit_game::Dish;
use petit_hud::RecipeNames;
use petit_task::{dish_checks, scan_inventory, DishStock};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    time::{Duration, Instant},
};

#[derive(Deserialize)]
struct Request {
    scan: String,
    request: String,
    names: BTreeMap<String, Vec<Option<String>>>,
    #[serde(default)]
    reserve: u64,
}
#[derive(Deserialize)]
struct Inventory {
    scan: String,
    uid: String,
    dishes: Vec<Dish>,
}
#[derive(Default)]
struct ScanCursor<'a> {
    previous: Option<Slot>,
    ready: Option<View<'a>>,
}

// glenn_food.read_numbers: make boundaries visible even between
// identical digits, then demand the exact number of decimal fields.
fn read_numbers(
    reader: &mut Reader,
    patches: &[image::GrayImage],
    badge: bool,
) -> Option<Vec<u32>> {
    use image::{GrayImage, Luma};
    let first = patches.first()?;
    let (gap, baseline, ink) = if badge { (10, 21, 0) } else { (12, 16, 66) };
    let width = patches.iter().map(|p| p.width()).sum::<u32>() + gap * (patches.len() as u32 - 1);
    let mut line = GrayImage::from_pixel(width, first.height(), *first.get_pixel(0, 0));
    let mut x = 0;
    for (i, p) in patches.iter().enumerate() {
        if i != 0 {
            let r: u32 = if badge { 2 } else { 1 };
            for dy in 0..=2 * r {
                for dx in 0..=2 * r {
                    if dx.abs_diff(r) + dy.abs_diff(r) <= r + 1 {
                        line.put_pixel(x + gap / 2 + dx - r, baseline + dy - r, Luma([ink]));
                    }
                }
            }
            x += gap;
        }
        image::imageops::replace(&mut line, p, i64::from(x), 0);
        x += p.width();
    }
    let text = reader.line_above(&line, 0.98)?;
    let parts = text
        .split('.')
        .map(|s| {
            let digits = s.trim();
            if digits.starts_with('0') || !digits.bytes().all(|v| v.is_ascii_digit()) {
                return None;
            }
            digits.parse().ok()
        })
        .collect::<Option<Vec<u32>>>()?;
    (parts.len() == patches.len()).then_some(parts)
}

struct Target {
    dish: Dish,
    keep: BTreeSet<usize>,
}

fn targets(
    old: Inventory,
    request: &Request,
    uid: &str,
    sell: Value,
) -> Result<BTreeMap<usize, Target>> {
    if old.scan != request.scan || old.uid != uid {
        return Err("扫描记录或账号已变化，请重新扫描");
    }
    let stock = old.dishes.iter().map(|d| DishStock {
        slot: d.slot,
        stamina: d.stamina,
        count: d.prices.len(),
    });
    let sell = serde_json::from_value(sell).map_err(|_| "逐份选择无效")?;
    let mut checks = dish_checks(stock, &sell, request.reserve)?;
    let mut targets = BTreeMap::new();
    for dish in old.dishes {
        if let Some(keep) = checks.remove(&dish.slot) {
            if dish.name.is_empty() || dish.prices.contains(&0) {
                return Err("料理记录无效");
            }
            targets.insert(dish.slot, Target { dish, keep });
        }
    }
    Ok(targets)
}

fn save(file: &str, data: Value) -> Result {
    let dir = crate::data_dir().join("config");
    let write = || -> std::io::Result<()> {
        fs::create_dir_all(&dir)?;
        let mut temp = tempfile::NamedTempFile::new_in(&dir)?;
        serde_json::to_writer(&mut temp, &data)?;
        temp.persist(dir.join(file))?;
        Ok(())
    };
    write().map_err(|_| "无法保存格连料理记录")
}

pub(super) struct Frames {
    reader: maapetit_hdr::FrameReader,
    pixels: Vec<u8>,
    count: usize,
    quiet: usize,
}

impl Drop for Frames {
    fn drop(&mut self) {
        eprintln!("Glenn WGC frames={} quiet={}", self.count, self.quiet);
    }
}

impl Shop<'_> {
    fn subscribe(&self) {
        let connect = || {
            let controller = self.session.tasker.controller()?;
            let info = controller.info().ok()?;
            let name = info.get("frame_stream")?.as_str()?;
            let source = controller.resolution().ok()?;
            let reader = maapetit_hdr::FrameReader::subscribe(name, source, (1280, 720))
                .map_err(|e| eprintln!("Glenn WGC subscribe: {e}"))
                .ok()?;
            Some(Frames {
                reader,
                pixels: vec![],
                count: 0,
                quiet: 0,
            })
        };
        *self.stream.borrow_mut() = connect();
        if self.stream.borrow().is_none() {
            eprintln!("Glenn WGC unavailable, using controller snapshots");
        }
    }
    pub(super) fn stream_frame(&self) -> Result<Option<super::Frame<'_>>> {
        let mut stream = self.stream.borrow_mut();
        let Some(frames) = stream.as_mut() else {
            return Ok(None);
        };
        match frames.reader.snapshot(&mut frames.pixels) {
            Ok(true) => {
                frames.count += 1;
                self.session
                    .frame_bgr(&frames.pixels, 1280, 720)
                    .map(Some)
                    .ok_or(INTERRUPTED)
            }
            Ok(false) => {
                frames.quiet += 1;
                Ok(None)
            }
            Err(e) => {
                eprintln!("Glenn WGC disconnected: {e}");
                *stream = None;
                Ok(None)
            }
        }
    }

    fn pause(&self, ms: u64) -> Result {
        (self.session.wait(Duration::from_millis(ms)) && self.session.foreground().is_some())
            .then_some(())
            .ok_or(INTERRUPTED)
    }
    fn click(&self, x: usize, y: usize) -> Result {
        // The filter is the only permitted control in the footer.
        if !(300..=1245).contains(&x) || !(48..625).contains(&y) && (x, y) != (948, 680) {
            return Err("点击超出料理操作区域");
        }
        self.pointer(x as i32, y as i32, Some(0))
    }
    fn hover(&self, x: i32, y: i32) -> Result {
        self.pointer(x, y, None)
    }
    fn wheel(&self, x: i32, y: i32, ticks: i32) -> Result {
        self.pointer(x, y, Some(ticks))
    }

    // Foreground-only, feedback-driven controls. Match the desktop scan's
    // atomic down/up pair instead of holding each Maa click for 50 ms.
    fn pointer(&self, x: i32, y: i32, wheel: Option<i32>) -> Result {
        use windows::Win32::{
            Foundation::{POINT, RECT},
            Graphics::Gdi::ClientToScreen,
            UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
        };
        let (_, window) = self.session.foreground().ok_or(INTERRUPTED)?;
        if let Some(stream) = self.stream.borrow_mut().as_mut() {
            stream.reader.after_input().map_err(|_| INTERRUPTED)?;
        }
        let mut rect = RECT::default();
        let mut actual = POINT::default();
        // SAFETY: the handle was checked against the active game. All
        // output pointers refer to live stack variables for these calls.
        unsafe {
            GetClientRect(window.0, &mut rect).map_err(|_| INTERRUPTED)?;
            if rect.right <= 0
                || rect.bottom <= 0
                || (rect.right * 9 - rect.bottom * 16).abs() > 16
                || GetAsyncKeyState(1) < 0
                || GetAsyncKeyState(2) < 0
            {
                return Err(INTERRUPTED);
            }
            let mut p = POINT {
                x: (x * rect.right + 640) / 1280,
                y: (y * rect.bottom + 360) / 720,
            };
            if !ClientToScreen(window.0, &mut p).as_bool()
                || SetCursorPos(p.x, p.y).is_err()
                || GetCursorPos(&mut actual).is_err()
                || actual.x != p.x
                || actual.y != p.y
                || WindowFromPoint(actual) != window.0
                || !window.active()
            {
                return Err(INTERRUPTED);
            }
        }
        let Some(ticks) = wheel else { return Ok(()) };
        let event = |flags, data| INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dwFlags: flags,
                    mouseData: data,
                    ..Default::default()
                },
            },
        };
        let size = std::mem::size_of::<INPUT>() as i32;
        if self.session.stopping() || !window.active() {
            return Err(INTERRUPTED);
        }
        // SAFETY: each event is tagged INPUT_MOUSE. Balance a partial pair
        // even if foreground ownership changed after the press.
        unsafe {
            if ticks != 0 {
                return (SendInput(&[event(MOUSEEVENTF_WHEEL, (ticks * 120) as u32)], size) == 1)
                    .then_some(())
                    .ok_or("滚动失败");
            }
            let up = event(MOUSEEVENTF_LEFTUP, 0);
            match SendInput(&[event(MOUSEEVENTF_LEFTDOWN, 0), up], size) {
                2 => Ok(()),
                1 => {
                    SendInput(&[up], size);
                    Err(INTERRUPTED)
                }
                _ => Err(INTERRUPTED),
            }
        }
    }
    fn until(
        &self,
        mut ready: impl FnMut(&View<'_>) -> bool,
        why: &'static str,
    ) -> Result<View<'_>> {
        let start = Instant::now();
        loop {
            self.session.foreground().ok_or(INTERRUPTED)?;
            let frame = self.capture()?;
            if ready(&frame) {
                return Ok(frame);
            }
            if start.elapsed() > Duration::from_millis(1500) {
                return Err(why);
            }
        }
    }
    fn uid(&self) -> Result<String> {
        let mut previous = None;
        for _ in 0..4 {
            let frame = self.capture_game()?;
            let id = self.reader.borrow_mut().account(frame.bgr());
            if id.is_some() && id == previous {
                return id.ok_or("账号无法确认");
            }
            previous = id;
        }
        Err("无法识别右下角账号")
    }
    fn food(&self, request: Request, sell: Option<Value>) -> Result {
        if request.scan.is_empty() || request.request.is_empty() {
            return Err("缺少扫描编号");
        }
        let recipes: Vec<Value> = serde_json::from_str(include_str!(
            "../../../../../../../../resource/data/cuisine_recipes.json"
        ))
        .map_err(|_| "无法读取菜谱")?;
        let mut tsv = String::new();
        for row in recipes {
            let id = row["id"].as_str().ok_or("菜谱无效")?;
            tsv.push_str(id);
            for name in row["name"].as_str().into_iter().chain(
                request
                    .names
                    .get(id)
                    .into_iter()
                    .flatten()
                    .filter_map(Option::as_deref),
            ) {
                if !name.contains(['\t', '\r', '\n']) {
                    tsv.push('\t');
                    tsv.push_str(name);
                }
            }
            tsv.push('\n');
        }
        let names = RecipeNames::parse(&tsv).ok_or("无法加载菜谱")?;
        // The initiating click belongs to the workbench. Activate only
        // once and let later focus changes interrupt the scan.
        let controller = self.session.tasker.controller().ok_or(INTERRUPTED)?;
        let window = input::GameWindow::connected(&controller).ok_or(INTERRUPTED)?;
        crate::start_game::focus(window.0)?;
        let start = self.capture()?;
        if !start.shop() {
            return Err("请先打开格连商店的出售页面");
        }
        if !start.empty() {
            return Err("请先清空待售列表");
        }
        self.subscribe();
        let uid = self.uid()?;
        let plan = if let Some(sell) = sell {
            let data = fs::read(crate::data_dir().join("config/glenn-food.json"))
                .map_err(|_| "请先扫描料理")?;
            let old = serde_json::from_slice(&data).map_err(|_| "请重新扫描料理")?;
            Some(targets(old, &request, &uid, sell)?)
        } else {
            None
        };
        let required = plan.as_ref().map(|p| p.keys().copied().collect());
        let mut view = backpack::Backpack::open(self, &request.request, &names, plan.as_ref())?;
        let result = scan_inventory(&mut view, required)?;
        if self.session.stopping() {
            return Err(INTERRUPTED);
        }
        if plan.is_none() {
            save(
                "glenn-food.json",
                json!({"scan":request.scan,"uid":uid,"time":Utc::now().to_rfc3339(),"dishes":result.dishes,"skipped":result.skipped}),
            )?;
        }
        Ok(())
    }
}

pub(in crate::actions) fn run(context: &Context, args: &ActionArgs<'_>) -> bool {
    input::run(context, |session| {
        let Ok(mut raw) = serde_json::from_str::<Value>(args.param) else {
            return false;
        };
        let sell = raw.get_mut("sell").map(Value::take);
        let request = raw["request"].clone();
        let result = (|| {
            let params = serde_json::from_value(raw).map_err(|_| "料理任务参数无效")?;
            let shop = Shop {
                stream: RefCell::default(),
                session,
                node: args.node_name,
                reader: RefCell::new(Reader::load().ok_or("无法加载料理识别模型")?),
            };
            shop.food(params, sell)
        })();
        if let Err(reason) = result {
            let text = format!("料理任务已停止，{reason}。请检查待售列表。");
            let _ = save(
                "glenn-food-error.json",
                json!({"request":request,"error":text}),
            );
            message::notify(context, args.node_name, &text);
            false
        } else {
            true
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_stale_accounts_scans_and_out_of_bounds_servings() {
        let old = || Inventory {
            scan: "s".into(),
            uid: "a".into(),
            dishes: vec![Dish {
                slot: 7,
                name: "soup".into(),
                stamina: 80,
                buff: false,
                perfect: false,
                prices: vec![32, 30],
            }],
        };
        let mut request = Request {
            scan: "s".into(),
            request: "r".into(),
            names: BTreeMap::new(),
            reserve: 80,
        };
        let sell = json!({"7":[0]});
        assert_eq!(
            targets(old(), &request, "a", sell.clone()).unwrap()[&7].keep,
            BTreeSet::from([1])
        );
        assert!(targets(old(), &request, "a", json!({"7":[2]})).is_err());
        assert!(targets(old(), &request, "b", sell.clone()).is_err());
        request.scan = "new".into();
        assert!(targets(old(), &request, "a", sell).is_err());
    }
}

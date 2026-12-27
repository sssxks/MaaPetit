use super::super::{
    super::{assist::LandingDialogue, input::HeldKeys, vision::Frame},
    desktop::{contains, Desktop},
    Prompt,
};
use super::{
    camera::{visibility, Scene},
    harvest::{Book, Catalog, Receipts},
    ledger::Ledger,
    motion::Pulse,
    navigation::{self, Route, Travel, Visit},
    *,
};
use std::{
    cell::{Cell, RefCell},
    time::Duration,
};

const STOP: &str = "任务已停止或游戏窗口失去焦点";
const BLOCKED: &str = "两侧仍有遮挡，请调整镜头后继续，未挥斧";
const DEPLETED: &str = "体力不足且无法继续补给";
struct Controller<'a, 's> {
    h: &'a Desktop<'s>,
    dialogue: RefCell<LandingDialogue>,
    checked: Cell<bool>,
    dir: PathBuf,
    hints: Vec<Point>,
    heading: i32,
    eat: bool,
}
fn uid(f: &Frame<'_>) -> Option<String> {
    fn strip(f: &Frame<'_>, roi: [i32; 4]) -> Option<String> {
        let mut hits = f.ocr_results(roi, true)?;
        let y = hits
            .iter()
            .filter(|h| h.score >= 0.65)
            .map(|h| h.rect.y + h.rect.height / 2)
            .max()?;
        hits.sort_by_key(|h| h.rect.x);
        let mut text = String::new();
        let mut edge = None;
        for h in hits {
            let r = h.rect;
            if !(r.y..r.y + r.height).contains(&y) {
                continue;
            }
            if h.score >= 0.65 {
                text.push_str(&h.text);
                edge = Some(r.x + r.width + r.height);
            } else if edge.is_some_and(|x| r.x <= x) && h.text.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
        }
        Some(text.split_whitespace().collect())
    }
    let text = strip(f, [1040, 680, 240, 40])?;
    let number = text.bytes().all(|c| c.is_ascii_digit());
    let label = if number {
        strip(f, [1120, 695, 160, 25])?
    } else {
        text.clone()
    };
    static PATTERN: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let m = PATTERN
        .get_or_init(|| {
            regex::Regex::new("^[UuJjVv]?[IiLl1][Dd][:：;.\\-]?([0-9]{6,15})$").unwrap()
        })
        .captures(&label)?;
    (!number || text == m[1]).then(|| m[1].into())
}
impl<'s> Controller<'_, 's> {
    fn wait(&self, s: f64) -> Result {
        self.h.wait(s).map_err(|_| STOP)
    }
    fn guard(&self) -> Result {
        self.h.check().map_err(|_| STOP)
    }
    fn capture(&self) -> Result<Frame<'s>> {
        self.guard()?;
        self.h
            .capture()
            .ok_or("无法获取游戏画面，请确认使用 16:9 或 16:10 窗口")
    }
    fn idle(&self, f: &Frame<'_>) -> bool {
        self.h.idle(f) && !self.dialogue.borrow_mut().visible(f)
    }
    fn hud(&self) -> Result<Frame<'s>> {
        let f = self.capture()?;
        self.idle(&f).then_some(f).ok_or("当前不在可操作的游戏画面")
    }
    fn account(&self) -> Result<Option<String>> {
        let mut prev = None;
        for i in 0..3 {
            if i > 0 {
                self.wait(0.08)?;
            }
            let id = uid(&self.capture()?);
            if prev.is_some() && id.is_some() {
                return Ok(if id == prev { id } else { None });
            }
            prev = id;
        }
        Ok(None)
    }
    fn pulse(&self, p: Pulse) -> Result {
        self.guard()?;
        if !(1..=200).contains(&p.ms)
            || p.x.abs().max(p.y.abs()) > p.ms
            || p.dx.abs() > 260
            || p.dy.abs() > 180
        {
            return Err("动作超出微调范围");
        }
        let n = if p.dx != 0 || p.dy != 0 {
            (p.ms / 16).max(1)
        } else {
            1
        };
        let mut edges: Vec<_> = (1..=n)
            .map(|i| ((i * p.ms) as f64 / n as f64).round_ties_even() as i32)
            .collect();
        let mut held = Vec::new();
        for (ms, key) in [
            (p.x, if p.x > 0 { "right" } else { "left" }),
            (p.y, if p.y > 0 { "forward" } else { "backward" }),
        ] {
            if ms == 0 {
                continue;
            }
            let binding = self.h.binding(key).map_err(|_| "移动按键配置无效")?;
            held.push((ms.abs(), HeldKeys::begin(self.h.session, &[binding])?));
            edges.push(ms.abs());
        }
        edges.sort_unstable();
        edges.dedup();
        let mut prev = 0;
        for end in edges {
            self.guard()?;
            let delta = |v: i32| {
                ((v * end) as f64 / p.ms as f64).round_ties_even() as i32
                    - ((v * prev) as f64 / p.ms as f64).round_ties_even() as i32
            };
            let (x, y) = (delta(p.dx), delta(p.dy));
            if x != 0 || y != 0 {
                self.h.turn(x, y).map_err(|_| "镜头输入未生效")?;
            }
            self.wait((end - prev) as f64 / 1000.)?;
            for (ms, k) in &mut held {
                if *ms == end {
                    k.release()?;
                }
            }
            prev = end;
        }
        Ok(())
    }
    fn play(&self, pulses: &[Pulse]) -> Result {
        for (i, &p) in pulses.iter().enumerate() {
            if i > 0 {
                self.wait(0.016)?;
            }
            self.pulse(p)?;
        }
        if !pulses.is_empty() {
            self.wait(0.2)?;
        }
        Ok(())
    }
    fn open(&self, bgr: &[u8]) -> bool {
        map::open(bgr, self.h.view.get())
    }
    fn panel(&self, f: Frame<'s>) -> Result<Frame<'s>> {
        let v = self.h.view.get().panel();
        if v == super::super::view::View::STANDARD {
            return Ok(f);
        }
        let bytes = v.normalize(f.bgr(), 1280).ok_or(DATA)?;
        self.h.session.frame_bgr(&bytes, 1280, 720).ok_or(DATA)
    }
    fn wait_map(&self, opening: bool) -> Result<Frame<'s>> {
        let (mut stable, mut previous) = (0, None);
        for _ in 0..32 {
            let f = self.capture()?;
            let open = self.open(f.bgr());
            let ready = if opening {
                open
            } else {
                !open && self.h.idle(&f)
            };
            stable = if ready { stable + 1 } else { 0 };
            let panel = if opening
                && ready
                && self.h.view.get().panel() != super::super::view::View::STANDARD
            {
                let bytes = self
                    .h
                    .view
                    .get()
                    .panel()
                    .normalize(f.bgr(), 1280)
                    .ok_or(DATA)?;
                Some(self.h.session.frame_bgr(&bytes, 1280, 720).ok_or(DATA)?)
            } else {
                None
            };
            if opening && ready {
                let f = panel.as_ref().unwrap_or(&f);
                let mark = map::player(f.bgr(), None).ok();
                if previous.is_some() != mark.is_some()
                    || mark.zip(previous).is_some_and(|(p, q)| p.dist(q) > 1.5)
                {
                    stable = 1;
                }
                previous = mark;
            }
            if stable >= 2 {
                if opening && !self.checked.get() {
                    if !contains(&f, [900, 12, 260, 72], &["区域负荷", "负荷显示"])
                        && !contains(&f, [50, 500, 440, 88], &["友邻", "设施"])
                    {
                        return Err(
                            "未确认简体中文地图，请检查游戏语言或遮挡。仅支持简体中文游戏界面",
                        );
                    }
                    self.checked.set(true);
                }
                return Ok(panel.unwrap_or(f));
            }
            self.wait(0.085)?;
        }
        Err("地图切换超时，停止输入")
    }
    fn drag(&self, from: (i32, i32), to: (i32, i32), spiral: bool) -> Result {
        if !self.open(self.capture()?.bgr()) {
            return Err("地图已关闭，停止拖动");
        }
        if !self.h.session.swipe(
            self.h.view.get().raw(self.h.view.get().map(from)),
            self.h.view.get().raw(self.h.view.get().map(to)),
            Duration::from_millis(if spiral { 320 } else { 275 }),
        ) {
            return Err("地图拖动失败");
        }
        self.wait(if spiral { 0.28 } else { 0.655 })
    }
    fn find(&self) -> Result<Frame<'s>> {
        let mut f = self.wait_map(true)?;
        if map::player(f.bgr(), None).is_ok() {
            return Ok(f);
        }
        self.wait(0.23)?;
        f = self.wait_map(true)?;
        if map::player(f.bgr(), None).is_ok() {
            return Ok(f);
        }
        if let Some(p) = self
            .hints
            .iter()
            .find(|p| p.1 >= 540. && map::bottom(f.bgr(), **p))
        {
            let d = (((p.0 - 640.) / 5.).round_ties_even() as i32)
                .clamp(-88, 88)
                .div_euclid(2);
            for _ in 0..2 {
                self.drag((640 + d, 400), (640 - d, 235), false)?;
                let next = self.wait_map(true)?;
                if map::player(next.bgr(), None).is_ok() {
                    return Ok(next);
                }
                let mut diff = 0u64;
                for y in 100..470 {
                    let roi = 3 * (y * 1280 + 155)..3 * (y * 1280 + 1125);
                    diff += f.bgr()[roi.clone()]
                        .iter()
                        .zip(&next.bgr()[roi])
                        .map(|(&a, &b)| a.abs_diff(b) as u64)
                        .sum::<u64>();
                }
                if diff >= 4 * 3 * 370 * 970 {
                    break;
                }
                f = next;
            }
        }
        let directions = [
            ((640, 480), (640, 140)),
            ((280, 320), (960, 320)),
            ((640, 180), (640, 490)),
            ((960, 320), (280, 320)),
        ];
        for i in [0, 1, 2, 2, 3, 3, 0, 0] {
            let (a, b) = directions[i];
            self.drag(a, b, true)?;
            f = self.capture()?;
            if !self.open(f.bgr()) {
                return Err("拖动后地图不可见");
            }
            f = self.panel(f)?;
            if map::player(f.bgr(), None).is_ok() {
                return Ok(f);
            }
        }
        Err("当前视野找不到角色，请打开地图重新定位")
    }
    fn map(&self, scan: bool) -> Result<Frame<'s>> {
        if !self.open(self.capture()?.bgr()) {
            self.hud()?;
            self.h.hold("map", 0.14).map_err(|_| STOP)?;
            self.wait(0.12)?;
        }
        let result = self.find().and_then(|f| {
            if scan {
                self.scan(f.bgr())?;
            }
            Ok(f)
        });
        if self.guard().is_ok() && self.open(self.capture()?.bgr()) {
            self.h.hold("map", 0.14).map_err(|_| STOP)?;
            self.wait(0.10)?;
            self.wait_map(false)?;
            self.hud()?;
        }
        let frame = result?;
        self.hud()?;
        Ok(frame)
    }
    fn scan(&self, f: &[u8]) -> Result {
        let start = map::player(f, None)?;
        let mut atlas = map::Atlas::new(f);
        let mut n = 0;
        for i in 0..9 {
            let (dx, dy) = [(380, 0), (0, 220), (-380, 0), (0, -220)][i % 4];
            for _ in 0..(i / 2 + 1).min(4) {
                self.drag(
                    (640 - dx / 2, 320 - dy / 2),
                    (640 + dx / 2, 320 + dy / 2),
                    false,
                )?;
                let frame = self.capture()?;
                if !self.open(frame.bgr()) {
                    return Err("拖动后地图不可见");
                }
                atlas.add(self.panel(frame)?.bgr());
                n += 1;
                if n % 4 == 0 {
                    self.h.log(&format!(
                        "地图扫描 {n}/24，已拼接 {} 个视野",
                        atlas.views.len()
                    ));
                }
            }
        }
        let (token, count) = atlas.publish(&self.dir, start)?;
        if let Some(uid) = self.account()? {
            Ledger::new(crate::data_dir(), self.dir.clone(), &uid, &token)?.refresh()?;
        } else {
            self.h.log("未确认账号，本次选树页不显示当日进度");
        }
        self.h.log(&format!("扫描完成，{} 个视野，{count} 个候选。请打开林区目录的 picker.html，选树后将选树码粘贴回本任务。",atlas.views.len()));
        Ok(())
    }
}

struct Harvest<'a, 's> {
    io: Controller<'a, 's>,
    catalog: Catalog,
    ledger: Ledger,
    book: Book,
    base: Vec<u8>,
    atlas: &'a [u8],
}
impl Travel for Harvest<'_, '_> {
    fn prepare(&mut self, p: &mut [Pulse]) -> Result {
        if p.len() >= 3
            && visibility(self.io.hud()?.bgr()) < 0.25
            && p.iter().map(|p| p.ms).sum::<i32>() >= 360
            && !p.iter().any(|p| p.dx != 0 || p.dy != 0)
        {
            let i = p.len() - 1;
            let tilt = 48.min(p[0].ms / 2).min(p[i].ms / 2);
            p[0].dy = tilt;
            p[i].dy = -tilt;
        }
        Ok(())
    }
    fn go(&mut self, p: &[Pulse], goal: Point) -> Result<Point> {
        self.io.play(p)?;
        self.position(Some(goal))
    }
}
impl<'s> Harvest<'_, 's> {
    fn position(&self, goal: Option<Point>) -> Result<Point> {
        map::position(
            &self.base,
            self.atlas,
            self.io.map(false)?.bgr(),
            goal,
            &self.io.hints,
        )
    }
    fn save(&self) -> Result {
        self.ledger.sync(&self.book)?;
        self.io.h.count(self.book.count(), "confirmed");
        Ok(())
    }
    fn prompt(&self, f: &Frame<'s>) -> bool {
        self.io.h.prompt(f) == Prompt::Pick
    }
    fn energy(&self, f: &Frame<'s>) -> Option<i32> {
        let food = &self.io.h.food;
        let pixels = f.bgr().as_chunks::<3>().0;
        let key = food.key(pixels)?;
        let readings: Vec<i32> = f
            .ocr([1005, 555, 40, 36])?
            .into_iter()
            .filter(|h| h.score >= 0.8 && h.text.bytes().all(|c| c.is_ascii_digit()))
            .filter_map(|h| h.text.parse::<i32>().ok())
            .filter(|n| *n <= 100)
            .collect();
        if food.hungry(pixels, key) {
            return matches!(readings.as_slice(), [] | [0]).then_some(0);
        }
        if let [level] = readings.as_slice() {
            Some(*level)
        } else {
            None
        }
    }
    fn stamina(&self) -> Result {
        let h = self.io.h;
        let mut low = self
            .book
            .attempts
            .last()
            .and_then(|a| a.levels.last())
            .is_some_and(|&v| v < 3);
        let (mut last, mut missing) = (None, false);
        for i in 0..4 {
            if i > 0 {
                self.io.wait(0.12)?;
            }
            let f = self.io.hud()?;
            if h.food.key(f.bgr().as_chunks::<3>().0).is_none() {
                last = None;
                if !low && !missing {
                    return Ok(());
                }
                continue;
            }
            if !h.food.low(&f, true) {
                let Some(n) = self.energy(&f) else {
                    missing = true;
                    last = None;
                    continue;
                };
                if n >= 3 {
                    return Ok(());
                }
                low = true;
                if n == 0 || last != Some(n) {
                    last = Some(n);
                    continue;
                }
            }
            match h.stamina(f, self.io.eat, Some(0)) {
                Err(Stop::NoStamina) => return Err(DEPLETED),
                Err(_) => return Err("体力不足，无法补给"),
                Ok(_) => {}
            }
            for _ in 0..6 {
                self.io.wait(0.15)?;
                if self.energy(&self.io.hud()?).is_some_and(|v| v >= 3) {
                    return Ok(());
                }
            }
            return Err("补给后未确认体力恢复，未挥斧");
        }
        if low || missing {
            return Err("无法确认体力已恢复，未挥斧");
        }
        Ok(())
    }
    fn collect(&mut self, f: &Frame<'s>, attempt: Option<usize>, recovery: bool) -> Result<u32> {
        if !self.prompt(f) {
            return Ok(0);
        }
        let mut receipts = Receipts::new(self.catalog.read(f));
        let mut total = 0;
        let h = self.io.h;
        self.io.guard()?;
        let start = h.now();
        h.hold("interact", 1.05).map_err(|_| STOP)?;
        for _ in 0..32 {
            self.io.wait(0.11)?;
            let f = self.io.hud()?;
            let items = receipts.observe(self.catalog.read(&f));
            if !items.is_empty() {
                self.book.receive(&items, attempt, recovery)?;
                self.save()?;
                total += items.values().sum::<u32>();
            }
            let elapsed = h.now() - start;
            if elapsed >= 6.2 || receipts.settled(elapsed) && !self.prompt(&f) {
                break;
            }
        }
        Ok(total)
    }
    fn probe(&mut self, frame: &Frame<'s>, i: usize) -> Result {
        let mut undo = Vec::new();
        let mut anchor = Scene::new(frame.bgr());
        let mut dy = 60;
        let result = (|| {
            for _ in 0..2 {
                self.io.pulse(Pulse {
                    dy,
                    ms: 100,
                    ..Pulse::default()
                })?;
                undo.push(Pulse {
                    dy: -dy,
                    ms: 100,
                    ..Pulse::default()
                });
                self.io.wait(0.14)?;
                let mut view = self.io.hud()?;
                let mut scene = Scene::new(view.bgr());
                let mut response = anchor.response(&scene);
                if response.is_some_and(|v| v.abs() < 0.8) {
                    self.io.wait(0.12)?;
                    view = self.io.hud()?;
                    scene = Scene::new(view.bgr());
                    response = anchor.response(&scene);
                }
                let limited = response.is_some_and(|v| v.abs() < 0.8) && anchor.unchanged(&scene);
                if limited {
                    undo.pop();
                }
                if self.prompt(&view) {
                    self.collect(&view, Some(i), true)?;
                    break;
                }
                if limited {
                    break;
                }
                let Some(r) = response else { break };
                dy = (12. * dy as f64 / r.abs().max(1.))
                    .clamp(30., 90.)
                    .round_ties_even() as i32;
                anchor = scene;
            }
            Ok(())
        })();
        undo.reverse();
        if self.io.guard().is_ok() {
            self.io.play(&undo)?;
        }
        result
    }
    fn swing(&mut self, v: &Visit, mut f: Frame<'s>) -> Result<(usize, Frame<'s>)> {
        let h = self.io.h;
        let i = self.book.begin(v.tree, v.at)?;
        let mut id = None;
        for n in 0..3 {
            if n > 0 {
                self.io.wait(0.08)?;
                f = self.io.hud()?;
            }
            if !h.axe(&f) {
                return Err("未识别到镐斧");
            }
            id = uid(&f);
            if id.is_some() {
                break;
            }
        }
        self.io.guard()?;
        let n = self.ledger.reserve(
            v.tree,
            id.as_deref()
                .ok_or("无法确认当前账号，请检查右下角 UID 是否可见，未挥斧")?,
        )?;
        self.book.attempts[i].reserved = n;
        self.save()?;
        let mut samples = vec![f];
        let duration = [0.16, 1.34, 2.60][n as usize - 1];
        h.pressed("primary_action", || {
            let start = h.now();
            for deadline in [0.65, 0.92, 1.12, 1.28, 1.80, 1.94, 2.22, duration] {
                if deadline > duration {
                    continue;
                }
                h.wait((start + deadline - h.now()).max(0.))?;
                h.check()?;
                if deadline == duration || h.now() - start >= duration {
                    break;
                }
                let sample = h.capture().ok_or(Stop::MissingFrame)?;
                let pixels = sample.bgr().as_chunks::<3>().0;
                let exhausted = h.food.key(pixels).is_some() && h.food.low(&sample, true);
                if matches!(deadline, 0.65 | 1.28 | 1.94) || exhausted {
                    samples.push(sample);
                }
                if exhausted {
                    break;
                }
            }
            Ok(())
        })
        .map_err(|_| "挥斧期间任务中断，保留预留记录")?;
        self.io.wait(0.28)?;
        for _ in 0..16 {
            let current = self.io.capture()?;
            if self.io.idle(&current) {
                let levels: Vec<_> = samples
                    .iter()
                    .chain([&current])
                    .filter_map(|f| self.energy(f))
                    .collect();
                h.log(&format!("{} 挥斧期间体力读数 {levels:?}", v.tree.name()));
                self.book.attempts[i].levels = levels;
                self.save()?;
                return Ok((i, current));
            }
            if samples.len() < 6 {
                samples.push(current);
            }
            self.io.wait(0.095)?;
        }
        Err("挥斧结束后操作界面未恢复")
    }
    fn aim(&mut self, v: &Visit, f: Frame<'s>) -> Result<(usize, Frame<'s>)> {
        let initial = visibility(f.bgr());
        if initial >= 0.25 {
            return self.swing(v, f);
        }
        let anchor = Scene::new(f.bgr());
        let k = v.tree.side * self.io.heading;
        for dir in [k, -k] {
            let mut undo = Vec::new();
            let result = (|| {
                for _ in 0..2 {
                    self.io.pulse(Pulse {
                        dx: dir * 144,
                        ms: 110,
                        ..Pulse::default()
                    })?;
                    undo.push(Pulse {
                        dx: -dir * 144,
                        ms: 110,
                        ..Pulse::default()
                    });
                }
                self.io.wait(0.14)?;
                let threshold = 0.25f64.max(initial + 0.08);
                if visibility(self.io.hud()?.bgr()) >= threshold {
                    self.io.wait(0.08)?;
                    let view = self.io.hud()?;
                    if visibility(view.bgr()) >= threshold {
                        if self.prompt(&view) || !self.catalog.read(&view).rows.is_empty() {
                            return Err("侧看时发现旧掉落或通知，未挥斧");
                        }
                        return self.swing(v, view).map(|(i, _)| Some(i));
                    }
                }
                Ok(None)
            })();
            if self.io.guard().is_ok() {
                self.io.play(&undo)?;
            }
            if let Some(i) = result? {
                return Ok((i, self.io.hud()?));
            }
            let restored = || self.io.hud().map(|f| anchor.restored(&Scene::new(f.bgr())));
            if !restored()? {
                self.io.wait(0.12)?;
                if !restored()? {
                    return Err("未确认镜头回正，停止转向，未挥斧");
                }
            }
        }
        Err(BLOCKED)
    }

    fn back(
        &mut self,
        tree: Tree,
        at: Point,
        route: &mut Route<'_>,
        current: Option<usize>,
    ) -> Result<Point> {
        let rear = match route.approach(at, self, Some(tree)) {
            Ok(v) => v,
            Err(navigation::NO_STAND) => {
                self.ledger.deferred.insert(tree.index);
                self.io.h.log("背面暂无安全站位，下次只复查掉落。");
                return Ok(at);
            }
            Err(e) => {
                if navigation::blocked(e) {
                    let f = self.io.hud()?;
                    self.collect(&f, None, true)?;
                }
                return Err(e);
            }
        };
        let mut f = self.io.hud()?;
        if !self.prompt(&f) {
            self.io.wait(0.16)?;
            f = self.io.hud()?;
        }
        let mut pos = rear.at;
        for n in 0..2 {
            if self.prompt(&f) {
                let linked = current.filter(|_| route.near_target(rear.tree, pos));
                let items = self.collect(&f, linked, true)?;
                f = self.io.hud()?;
                if self.prompt(&f) {
                    self.ledger.deferred.insert(tree.index);
                    self.io.h.log("仍有拾取提示，保留待捡记录。");
                    return Ok(pos);
                }
                if items > 0 {
                    break;
                }
            }
            if n == 1 {
                break;
            }
            self.io.guard()?;
            let Some(p) = route.front(rear.tree, pos, self)? else {
                break;
            };
            pos = p;
            f = self.io.hud()?;
        }
        self.ledger.checked(tree)?;
        Ok(pos)
    }
    fn harvest(&mut self, mut v: Visit, route: &mut Route<'_>) -> Result<Option<Point>> {
        self.stamina()?;
        self.collect(&self.io.hud()?, None, false)?;
        let mut realigned = false;
        let tree = v.tree;
        let (i, mut f) = loop {
            self.io.play(&v.steps)?;
            let mut frame = self.io.hud()?;
            if self.prompt(&frame) {
                self.collect(&frame, None, false)?;
                frame = self.io.hud()?;
            }
            if self.prompt(&frame) || !self.catalog.read(&frame).rows.is_empty() {
                return Err("仍有旧掉落或通知，请先清理");
            }
            match self.aim(&v, frame) {
                Err(BLOCKED) if !realigned && self.ledger.count(tree)? == 0 => {
                    self.io.guard()?;
                    v = route.realign(&v, self)?;
                    realigned = true;
                }
                result => break result?,
            }
        };
        if !self.prompt(&f) {
            self.io.wait(0.36)?;
            f = self.io.hud()?;
        }
        let cost = self.book.attempts[i].cost();
        if cost.is_some() && !self.prompt(&f) && visibility(f.bgr()) < 0.25 {
            self.probe(&f, i)?;
            f = self.io.hud()?;
        }
        self.collect(&f, Some(i), false)?;
        let mut measured = None;
        if let Some(n) = cost {
            let mut current = self.io.hud()?;
            if self.prompt(&current) {
                self.collect(&current, Some(i), true)?;
                current = self.io.hud()?;
            }
            if !self.book.attempts[i].confirmed() {
                let pos = self.go(&[], tree.foot())?;
                measured = Some(self.back(tree, pos, route, Some(i))?);
            } else if self.book.attempts[i].wood() >= n as u32 && !self.prompt(&current) {
                self.ledger.checked(tree)?;
            }
        }
        self.save()?;
        let a = &self.book.attempts[i];
        if a.confirmed() {
            self.io.h.log(&format!(
                "{} 到账 {} 份，已确认 {} 棵，本场木材 {} 份",
                tree.name(),
                a.wood(),
                self.book.count(),
                self.book.total.values().sum::<u32>()
            ));
        } else {
            self.io.h.log(&format!(
                "{} {}，未计入完成，不重复挥斧。",
                tree.name(),
                if cost.is_none() {
                    "未确认体力下降"
                } else {
                    "未核实木材到账"
                }
            ));
            if i >= 2
                && self.book.attempts[i - 2..]
                    .iter()
                    .all(|a| a.cost().is_none())
            {
                return Err("连续三棵未确认命中，请检查朝向、地形与可用体力");
            }
        }
        Ok(measured)
    }
    fn execute(&mut self, s: &Selection) -> Result<bool> {
        let (left, credited) = self.ledger.selection(&s.trees)?;
        let mut route = Route::new(s, self.atlas, left, self.io.heading)?;
        let goal = route.left.len();
        let mut pending = self.ledger.pending(&s.trees, &route.left)?;
        let h = self.io.h;
        h.log(&format!(
            "已选 {} 棵，已有木材凭证 {credited} 棵，今日未尝试 {goal} 棵，待复查 {} 棵",
            s.trees.len(),
            pending.len()
        ));
        if goal == 0 && pending.is_empty() {
            return Ok(credited == s.trees.len());
        }
        let mut at = self.position(None)?;
        self.io.guard()?;
        if goal > 0 {
            h.equip(None).map_err(|_| "请先装备镐斧")?;
        }
        self.io.hud()?;
        h.walking().map_err(|_| STOP)?;
        self.save()?;
        for i in 0..goal {
            h.log(&format!("林区 · 前往第 {} 棵", i + 1));
            let visit = route.approach(at, self, None)?;
            let foot = visit.tree.foot();
            let measured = self.harvest(visit, &mut route)?;
            pending = self.ledger.pending(&s.trees, &route.left)?;
            if i + 1 < goal || !pending.is_empty() {
                at = if let Some(p) = measured {
                    p
                } else {
                    self.go(&[], foot)?
                };
            }
        }
        for &tree in &pending {
            self.io.guard()?;
            at = self.back(tree, at, &mut route, None)?;
        }
        if !pending.is_empty() {
            self.save()?;
        }
        Ok(self.ledger.deferred.is_empty()
            && credited + self.book.count() as usize == s.trees.len())
    }
}

pub(in crate::actions::tree) fn run(h: &Desktop<'_>, params: &Value) -> Result<bool> {
    let invalid = "请核对镜头朝向和自动进食设置";
    let heading = match params.get("orchard_heading").map(Value::as_str) {
        None | Some(Some("north")) => 1,
        Some(Some("south")) => -1,
        _ => return Err(invalid),
    };
    let eat = params
        .get("auto_eat")
        .unwrap_or(&Value::Bool(false))
        .as_bool()
        .ok_or(invalid)?;
    let code = params
        .get("orchard_code")
        .map_or(Some(""), Value::as_str)
        .ok_or("请复制完整的选树代码")?
        .trim();
    let selection = (!code.is_empty())
        .then(|| Selection::parse(code))
        .transpose()?;
    let hints = selection
        .iter()
        .flat_map(|s| s.trees.iter().map(|t| t.center))
        .filter(|p| {
            !(100.0..1160.).contains(&p.0)
                || !(90.0..540.).contains(&p.1)
                || p.0 < 470. && p.1 >= 475.
        })
        .collect();
    let io = Controller {
        h,
        dialogue: RefCell::new(LandingDialogue::new(h.session.context)?),
        dir: folder(),
        checked: Cell::new(false),
        hints,
        heading,
        eat,
    };
    io.guard()?;
    let Some(selection) = selection else {
        io.map(true)?;
        return Ok(true);
    };
    let catalog = Catalog::load()?;
    let uid = io
        .account()?
        .ok_or("未能连续确认当前账号，请检查右下角 UID 是否可见")?;
    let ledger = Ledger::new(crate::data_dir(), io.dir.clone(), &uid, &selection.token)?;
    let (base, atlas) = selection.load(&io.dir)?;
    let mut harvest = Harvest {
        io,
        catalog,
        ledger,
        book: Book::default(),
        base,
        atlas: &atlas,
    };
    let result = harvest.execute(&selection);
    let refresh = harvest.ledger.refresh();
    h.log(&format!(
        "林区本次确认 {} 棵，全部木材通知 {:?}。",
        harvest.book.count(),
        harvest.book.total
    ));
    if result.is_ok() {
        refresh?;
    }
    match result {
        Err(DEPLETED) => {
            h.log(DEPLETED);
            Ok(h.check().is_ok())
        }
        other => other,
    }
}

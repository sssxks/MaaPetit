//! Desktop adapter for the shared patrol, cast, bite and tension state machines.
mod aim;
mod alert;
mod bite;
mod check;
mod competition;
mod equip;
mod float;
mod footprints;
mod knock;
mod landing;
mod options;
mod photo;
mod progress;
mod vision;
mod walk;

use super::{
    assist::{
        self,
        fishing::{BiteDetector, Tackle},
        LandingDialogue,
    },
    input::{self, GameWindow, HeldMouse, Session},
    journal::Journal,
    key::{self, Binding, Button},
    message, recovery,
    viewport::Display,
};
use landing::Landing;
use maa_framework::{context::Context, custom::ActionArgs};
use maapetit_account::FishingEvent;
use options::Options;
use petit_game::{reticle_chunks, ReticleControl};
use petit_hud::DesktopFishing;
use petit_task::{CastAction, CastObservation, Command, End, Gear, Request, Run, Scan};
use progress::{Decision, Problem};
use std::io::{self, Write};
use std::time::{Duration, Instant};

type Result<T = ()> = std::result::Result<T, &'static str>;
const INTERRUPTED: &str = "任务已停止或游戏不在前台。";
const INVALID: &str = "钓鱼阶段与当前画面不符。";
const ROD: &str = "请站在水边，装备鱼竿并保持主界面可见。";
const NO_CATCH_MINUTES: u32 = match u32::from_str_radix(
    include_str!("../../../../../../../src/maapetit/agent/no_catch_minutes.json").trim_ascii(),
    10,
) {
    Ok(n) if n > 0 => n,
    _ => panic!("no_catch_minutes.json must contain positive minutes"),
};

fn notify_host(event: Option<String>) {
    if let Some(line) = event {
        let _ = writeln!(io::stdout().lock(), "{line}");
    }
}

pub(super) fn run(context: &Context, args: &ActionArgs<'_>) -> bool {
    input::run(context, |session| {
        let result = execute(session, args.node_name);
        if !session.stopping() {
            let note = match &result {
                Ok(reason) | Err(reason) => reason,
            };
            message::notify(context, args.node_name, note);
        }
        result.is_ok() && !session.stopping()
    })
}

#[derive(Clone, Copy)]
enum Area {
    Coast,
    Lake,
    Bridge,
}

struct Hud {
    display: Display,
    tools: Tackle,
    detector: Option<BiteDetector>,
}

impl Hud {
    fn open(session: &Session<'_>, patrol_only: bool) -> Result<Self> {
        session.foreground().ok_or(INTERRUPTED)?;
        let display = Display::measure(session).ok_or("无法识别游戏画面范围。")?;
        let tools = Tackle::load(display.view).ok_or("鱼竿和工具栏模板加载失败。")?;
        let detector = if patrol_only {
            None
        } else {
            let detector =
                BiteDetector::load(display.view.horizontal()).ok_or("鱼钩模板加载失败。")?;
            equip::ensure(session, &tools, &display)?;
            Some(detector)
        };
        Ok(Self {
            display,
            tools,
            detector,
        })
    }
}

fn execute(session: &Session<'_>, node: &str) -> std::result::Result<String, String> {
    let options = Options::read(session, node)?;
    let (area, mode) = match node {
        "MaaPetit_CoastalFishing" | "MaaPetit_CoastalPatrolTest" => (Area::Coast, "coastal"),
        "MaaPetit_InlandLakeFishing" => (Area::Lake, "inland_lake"),
        "MaaPetit_BazaarBridgeFishing" => (Area::Bridge, "bazaar_bridge"),
        _ => return Err("不支持的钓鱼路线。".into()),
    };
    let (_, window) = session.foreground().ok_or(INTERRUPTED)?;
    let mut models = vision::Vision::load()?;
    models.set_line_model(&options.line_model);
    let mut hud = Hud::open(session, options.patrol_only)?;
    let mut monitor = options
        .knock_silence
        .and_then(|silence| knock::Monitor::start(session, &window, node, silence));
    let mut exhausted = assist::exhaustion()?;
    let mut dialogue = LandingDialogue::new(session.context)?;
    let mut walker = walk::Walker::default();
    let mut rewards = options
        .footprints
        .map(|plan| plan.start(node))
        .transpose()?
        .unwrap_or(footprints::Breaks::Disabled);
    let mut aim = aim::Aim::for_display(options.direct_first_move, area, hud.display.view);
    let mut run = if options.patrol_only {
        Run::survey(0, 720).ok_or(INVALID)?
    } else if matches!(area, Area::Bridge) {
        Run::stationary(options.timing, options.auto_eat)
    } else {
        Run::continuous(options.timing, options.auto_eat)
    };
    Journal::scope(session, mode, options.record, |journal| {
        // Release any outstanding input before the ledger flushes on error.
        let mut mouse = Mouse::default();
        let mut next_alert = Instant::now();
        let start = Instant::now();
        let mut progress = options.limits.start(start, options.recovery.is_some());
        let mut alerts =
            petit_task::CatchWatch::new(session.context.task_id(), 0., NO_CATCH_MINUTES);
        let mut hook = start;
        let mut landing = Landing::default();
        let read = |landing: &mut Landing,
                    journal: &mut Journal,
                    frame: &super::vision::Frame<'_>|
         -> Result {
            if landing.observe(journal.observe(frame)?) {
                if let Some(photos) = &options.photos {
                    photos.save(node, frame)?;
                }
            }
            Ok(())
        };
        let mut timed_out = false;
        let mut since_release = start;
        let mut float = None;
        let mut bite = bite::Bite::default();
        let mut verifying = None::<check::Check>;
        loop {
            let phase = run.request();
            let observed = Instant::now();
            let lost = matches!(run.summary(), Some((End::LostCoast, _)));
            if phase == Request::Scan || lost {
                match progress.check(observed, journal.fish, lost) {
                    Decision::Continue => {}
                    Decision::Finish(goal) => return Ok(goal.to_string()),
                    Decision::Stop(Problem::LostCoast) => {
                        return outcome(&run).map_err(String::from)
                    }
                    Decision::Stop(idle) => return Err(idle.to_string()),
                    Decision::Visit(problem) => {
                        mouse.release()?;
                        mouse.check(session, &window)?;
                        let destination = options.recovery.as_ref().ok_or(INVALID)?;
                        message::write(node, &format!("{problem}，尝试自动复位。"));
                        let arrived = recovery::recover_position(
                            session,
                            node,
                            progress.deadline(),
                            destination.code.as_ref(),
                            &recovery::DEFAULT_ROUTE,
                            true,
                        );
                        if let Some(goal) = progress.goal(Instant::now(), journal.fish) {
                            return Ok(goal.to_string());
                        }
                        if !arrived {
                            return Err("码头自动脱离失败。".into());
                        }
                        if !run.relocated() {
                            return Err(INVALID.into());
                        }
                        walker = walk::Walker::default();
                        verifying = None;
                        models.relocated();
                        hud = Hud::open(session, options.patrol_only)?;
                        aim = aim::Aim::for_display(
                            options.direct_first_move,
                            area,
                            hud.display.view,
                        );
                        pitch(session, progress.deadline())?;
                        continue;
                    }
                }
            }
            mouse.check(session, &window)?;
            if phase == Request::Scan {
                if let Some(yaw) = verifying.take().and_then(check::Check::restore) {
                    if !session.turn(yaw, 0) {
                        return Err(INTERRUPTED.into());
                    }
                    wait(session, 80)?;
                    mouse.check(session, &window)?;
                }
            }
            let display = &hud.display;
            let tools = &hud.tools;
            let frame = display
                .capture(session)
                .ok_or("钓鱼截图失败或游戏画面尺寸发生变化。")?;
            let observed_at = start.elapsed().as_secs_f64();
            let pixels = frame.bgr();
            if matches!(phase, Request::Scan | Request::Evidence) && Instant::now() >= next_alert {
                alert::check(&frame)?;
                next_alert = Instant::now() + Duration::from_millis(1200);
            }
            let now = || start.elapsed().as_millis() as u64;
            let ready = || tools.ready(pixels);
            let mut movement = [0, 0];
            let mut release_time = None;
            let mut gold = false;
            let mut sample = CastObservation::default();
            let red_pauses = run.red_pauses().unwrap_or_default();
            let command = match phase {
                Request::Scan => {
                    journal.searching(&frame)?;
                    let gear = if !ready() {
                        Gear::Unavailable
                    } else if !options.patrol_only && exhausted(&frame) {
                        Gear::Exhausted
                    } else {
                        Gear::Ready
                    };
                    let mut scan = Scan {
                        gear,
                        target: None,
                        shore: None,
                        stalled: false,
                    };
                    let mut pier = None;
                    if gear == Gear::Ready {
                        let view = match area {
                            Area::Coast => models.scan(&frame, observed_at)?,
                            Area::Lake => models.inland(&frame)?,
                            Area::Bridge => models.bazaar(&frame)?,
                        };
                        (scan.shore, pier) = view.boundaries();
                        if pier.is_none()
                            && !progress.seeking()
                            && run.can_open_menu()
                            && rewards.check(session, node, &frame, journal)?
                        {
                            mouse.check(session, &window)?;
                            footprints::restore_pitch(session, area)?;
                            walker = walk::Walker::default();
                            models.relocated();
                            continue;
                        }
                        scan.stalled = walker.stalled(&frame);
                        if progress.seeking() && scan.shore.is_some() && pier.is_none() {
                            progress.arrived(Instant::now());
                            message::write(node, "复位后已重新识别海岸，继续巡逻。");
                        }
                        if !options.patrol_only && !progress.seeking() {
                            notify_host(
                                alerts.patrol(observed.duration_since(start).as_secs_f64()),
                            );
                            if let Some((point, grade)) =
                                target(&run, &view, options.gold_only, options.gold_priority)
                            {
                                scan.target = Some(point);
                                gold = grade;
                            }
                        }
                    }
                    run.scan_with_pier(now(), scan, pier)
                }
                Request::Aim if !mouse.held() && matches!(area, Area::Coast) => {
                    let check = verifying.as_mut().ok_or(INVALID)?;
                    sample.ready = ready();
                    if sample.ready {
                        let view = models.confirm(&frame)?;
                        let step = check.observe(&view.fish, || view.ocean_left())?;
                        match step {
                            check::Step::Next(yaw) => {
                                if let Some(yaw) = yaw {
                                    mouse.check(session, &window)?;
                                    if !session.turn(yaw, 0) {
                                        return Err(INTERRUPTED.into());
                                    }
                                }
                                wait(session, check.delay_ms()?)?;
                                continue;
                            }
                            check::Step::Lock(point, grade) => {
                                models.verified(observed_at, grade, true);
                                aim.lock(point, grade);
                                sample.fish = true;
                            }
                            check::Step::Skip => models.verified(observed_at, check.gold, false),
                        }
                    }
                    mouse.advance(&mut run, now(), sample)
                }
                Request::Aim => {
                    sample.ready = mouse.held() || ready();
                    let view = aim.capture(observed_at, area, mouse.held().then_some(pixels));
                    let (shadows, ring) = models.aim(&frame, view)?;
                    sample.fish = aim.follow(&shadows, options.gold_only);
                    if options.avoid_competition
                        && competition::occupied(
                            session,
                            display,
                            &frame,
                            mouse.held(),
                            ring.map(|r| [r.cx, r.cy]),
                        )?
                    {
                        if mouse.held() {
                            retreat(session, display, &window, &mut models, &mut mouse)?;
                        }
                        return Ok("此处已有其他玩家抛竿，已停止街市定点钓鱼。".into());
                    }
                    let at = now();
                    let step = if let Some(ring) = ring {
                        aim.guide(ring, sample.fish, at, pixels)
                    } else if mouse.held() && aim.opening(at) {
                        aim::Step::Observe(30)
                    } else {
                        aim::Step::Adjust([0; 2])
                    };
                    sample.hit = step == aim::Step::Release;
                    let step = if !sample.hit && run.aim_expired(at) {
                        aim::Step::Withdraw
                    } else {
                        step
                    };
                    match step {
                        aim::Step::Withdraw | aim::Step::Reject => {
                            if !run.cancel_aim(at) {
                                return Err(INVALID.into());
                            }
                            if matches!(area, Area::Coast) && step == aim::Step::Reject {
                                models.missed_probe(aim.gold());
                            }
                            aim.finish(false);
                            retreat(session, display, &window, &mut models, &mut mouse)?;
                            wait(session, 300)?;
                            continue;
                        }
                        aim::Step::Observe(ms) => {
                            wait(session, ms)?;
                            continue;
                        }
                        aim::Step::Adjust(delta) => movement = delta,
                        aim::Step::Release => {
                            release_time = Some(at);
                            let drop = ring.map(|r| [r.cx, r.cy]);
                            match area {
                                Area::Coast => {
                                    float = drop.map(|target| float::Float::new(at, target))
                                }
                                Area::Lake => {
                                    bite = bite::Bite::pond(drop.filter(|_| options.fast_bite))
                                }
                                Area::Bridge => {}
                            }
                        }
                    }
                    mouse.advance(&mut run, at, sample)
                }
                Request::Bite => {
                    journal.between_casts(&frame);
                    let idle = tools.tab(pixels);
                    sample.ready = idle && tools.equipped(pixels);
                    sample.line_out = !idle && tools.shifted(pixels);
                    sample.bite = sample.line_out
                        && bite.observe(observed_at, pixels, hud.detector.as_ref().ok_or(INVALID)?);
                    if sample.line_out && !sample.bite {
                        if let Some(released) = monitor.as_mut().and_then(knock::Monitor::missed) {
                            run.missed_release(released);
                        }
                    }
                    if let Some(watch) = &mut float {
                        if watch.departed(observed_at, &sample, |drop| {
                            models.near_float(pixels, drop)
                        })? {
                            run.missed_release(watch.released);
                            float = None;
                        }
                    }
                    mouse.advance(&mut run, now(), sample)
                }
                Request::Reel => {
                    let elapsed = hook.elapsed().as_millis();
                    sample.reel = elapsed < 800 || !tools.resting(pixels);
                    sample.red = elapsed >= 1100
                        && sample.reel
                        && DesktopFishing::new(pixels).ok_or(INVALID)?.red_line();
                    mouse.advance(&mut run, now(), sample)
                }
                Request::Evidence => {
                    read(&mut landing, journal, &frame)?;
                    if landing.name.is_some() && !ready() {
                        dialogue.tick(session, &frame, display)?;
                    }
                    if !landing.finished(ready()) {
                        wait(session, 120)?;
                        continue;
                    }
                    if let Some(name) = &landing.name {
                        let landed = Instant::now();
                        progress.caught(landed);
                        notify_host(landing.event(mode, journal.casts));
                        notify_host(alerts.caught(landed.duration_since(start).as_secs_f64()));
                        message::write(node, &format!("钓到 {name}，本次共 {} 条。", journal.fish));
                    } else {
                        journal.fishing(&frame, FishingEvent::Escape)?;
                    }
                    run.landed(now(), landing.name.take())
                }
                Request::Done => return outcome(&run).map_err(String::from),
            }
            .ok_or(INVALID)?;
            mouse.check(session, &window)?;
            match command {
                Command::Stop => {
                    mouse.release()?;
                    if matches!(run.summary(), Some((End::LostCoast, _))) {
                        // Drop the old island's frame before a possible visit.
                        continue;
                    }
                    if matches!(run.summary(), Some((End::Rod(CastAction::Timeout), _))) {
                        journal.fishing(&frame, FishingEvent::Timeout)?;
                    }
                    return outcome(&run).map_err(String::from);
                }
                Command::Walk(direction, short) => {
                    walker.walk(session, direction, short, options.sprint)?
                }
                Command::Turn(angle) => walker.turn(session, angle)?,
                Command::Face(point) if matches!(area, Area::Coast) => {
                    let check = check::Check::new(point, gold);
                    wait(session, check.delay_ms()?)?;
                    verifying = Some(check);
                }
                Command::Face(point) => {
                    aim.lock(point, gold);
                    wait(session, 100)?;
                }
                Command::Aim => {
                    landing = Landing::default();
                    timed_out = false;
                    float = None;
                    mouse.hold()?;
                    wait(session, aim.pressed(now()))?;
                }
                Command::Adjust => {
                    if movement == [0; 2] {
                        wait(session, 65)?;
                        continue;
                    }
                    for (i, [dx, dy]) in reticle_chunks(movement, ReticleControl::CHUNK).enumerate()
                    {
                        if i > 0 {
                            wait(session, 12)?;
                            mouse.check(session, &window)?;
                        }
                        if !session.turn(dx, dy) {
                            return Err("移动准星失败。".into());
                        }
                    }
                    wait(session, aim.sent(now()))?;
                }
                Command::Release => {
                    mouse.release()?;
                    if phase == Request::Aim {
                        if matches!(area, Area::Coast) {
                            models.hit(start.elapsed().as_secs_f64(), aim.gold());
                        }
                        if !session.stopping() {
                            aim.finish(true);
                        }
                        since_release = Instant::now();
                        if let (Some(monitor), Some(released)) = (&mut monitor, release_time) {
                            monitor.arm(released);
                        }
                        journal.fishing(&frame, FishingEvent::Cast)?;
                        wait(session, 220)?;
                    } else {
                        landing.start = Instant::now();
                        for _ in 0..red_pauses {
                            journal.fishing(&frame, FishingEvent::RedPause)?;
                        }
                    }
                }
                Command::Hold => {
                    mouse.hold()?;
                    if phase == Request::Bite {
                        hook = Instant::now();
                        bite.held(hook);
                    }
                    wait(session, 20)?;
                }
                Command::Rest => {
                    mouse.release()?;
                    wait(session, 22)?;
                }
                Command::Retract => {
                    if !session.press(Binding::Mouse(Button::Left), Duration::from_millis(70)) {
                        return Err("收回鱼竿失败。".into());
                    }
                    wait(session, 250)?;
                }
                Command::Eat => {
                    let food = key::resolve(session.context, "food")
                        .filter(|binding| *binding == Binding::Key(b'Z'))
                        .ok_or("自动吃食物需要 Z 快捷键。")?;
                    let fresh = display.capture(session).ok_or(INTERRUPTED)?;
                    if !exhausted(&fresh)
                        || !window.active()
                        || !session.press(food, Duration::from_millis(60))
                    {
                        return Err("无法确认进食条件。".into());
                    }
                    journal.fishing(&frame, FishingEvent::Eat)?;
                    wait(session, 1000)?;
                }
                Command::Settle => wait(session, 150)?,
                Command::Wait => wait(session, 60)?,
            }
            if matches!(phase, Request::Bite | Request::Reel)
                && !matches!(run.request(), Request::Bite | Request::Reel)
            {
                bite.finish(journal.casts);
            }
            if phase == Request::Bite && !timed_out && run.request() != Request::Reel {
                if since_release.elapsed() >= options.timing.bite {
                    journal.fishing(&frame, FishingEvent::Timeout)?;
                    timed_out = true;
                } else if run.request() == Request::Scan {
                    journal.fishing(&frame, FishingEvent::Escape)?;
                }
            }
            if phase == Request::Reel && hook.elapsed() >= Duration::from_millis(800) {
                read(&mut landing, journal, &frame)?;
            }
        }
    })
}

fn pitch(session: &Session<'_>, deadline: Option<Instant>) -> Result {
    tilt(session, deadline, 12, 240, 30, 120)
}

fn tilt(
    session: &Session<'_>,
    deadline: Option<Instant>,
    steps: u32,
    dy: i32,
    interval: u64,
    settle: u64,
) -> Result {
    for _ in 0..steps {
        if deadline.is_some_and(|end| Instant::now() >= end) {
            return Ok(());
        }
        if !session.turn(0, dy) {
            return Err(INTERRUPTED);
        }
        wait(session, interval)?;
    }
    wait(session, settle)
}

fn target(
    run: &Run,
    view: &vision::Scan,
    gold_only: bool,
    priority: bool,
) -> Option<([f32; 2], bool)> {
    let mut candidates: Vec<_> = view
        .fish
        .iter()
        .zip(view.points())
        .filter(|(fish, _)| !gold_only || fish.gold)
        .collect();
    candidates.sort_by(|(a, left), (b, right)| {
        (priority && b.gold)
            .cmp(&(priority && a.gold))
            .then_with(|| left[2].total_cmp(&right[2]))
    });
    run.sightings()?
        .select(candidates.into_iter().map(|(fish, [x, y, _])| {
            let point = [x / 1280., y / 720.];
            ((point, fish.gold), point)
        }))
}

/// Bring the ring back over dry land before letting go. An uncertain
/// release must never authorize the next walk or another cast.
fn retreat(
    session: &Session<'_>,
    display: &Display,
    window: &GameWindow,
    models: &mut vision::Vision,
    mouse: &mut Mouse,
) -> Result {
    for _ in 0..8 {
        mouse.check(session, window)?;
        let frame = display.capture(session).ok_or(INTERRUPTED)?;
        if let Some(ring) = models.reticle(&frame)? {
            if ring.state == petit_hud::ReticleState::Red {
                return mouse.release();
            }
            let dx = ((640 - ring.cx) * 3).clamp(-320, 320);
            let dy = ((480 - ring.cy) * 3).clamp(-210, 210);
            if !session.turn(dx, dy) {
                return Err(INTERRUPTED);
            }
        }
        wait(session, 90)?;
    }
    Err("无法确认取消抛竿，请检查鱼竿状态。")
}

fn wait(session: &Session<'_>, ms: u64) -> Result {
    session
        .wait(Duration::from_millis(ms))
        .then_some(())
        .ok_or(INTERRUPTED)
}

fn outcome(run: &Run) -> Result<String> {
    match run.summary().ok_or(INVALID)?.0 {
        End::Deadline | End::Complete => Ok("巡逻完成".into()),
        End::LostCoast => Err("未找到岸线，请靠近水边后重试。"),
        End::Blocked => Err("巡逻受阻，请调整站位。"),
        End::Exhausted => Err("力气不足，请检查快捷栏食物。"),
        End::Interrupted => Err(INTERRUPTED),
        End::Rod(CastAction::NotReady) => Err(ROD),
        End::Rod(CastAction::NoBite) => Err("等待咬钩超时，未确认鱼竿收回。"),
        End::Rod(CastAction::Timeout) => Err("收线超时。"),
        End::Rod(_) => Err("抛竿中断。"),
    }
}

#[derive(Default)]
struct Mouse {
    button: Option<HeldMouse>,
    changed: Option<Instant>,
}

impl Mouse {
    fn held(&self) -> bool {
        self.button.is_some()
    }
    fn check(&self, session: &Session<'_>, window: &GameWindow) -> Result {
        if session.stopping() || !window.active() {
            return Err(INTERRUPTED);
        }
        if !self.held() && assist::left_pressed() {
            return Err("鼠标左键已被占用。");
        }
        Ok(())
    }
    fn advance(&self, run: &mut Run, now: u64, sample: CastObservation) -> Option<Command> {
        run.frame(
            now,
            sample,
            self.held(),
            self.changed.map_or(0, |t| t.elapsed().as_millis() as u64),
        )
    }
    fn hold(&mut self) -> Result {
        if !self.held() {
            self.button = Some(HeldMouse::down(Button::Left).ok_or("按下鼠标失败。")?);
            self.changed = Some(Instant::now());
        }
        Ok(())
    }
    fn release(&mut self) -> Result {
        if let Some(button) = self.button.take() {
            if !button.release() {
                return Err("释放鼠标失败。");
            }
            self.changed = Some(Instant::now());
        }
        Ok(())
    }
}

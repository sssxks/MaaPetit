//! One guarded, opt-in cast. All timing decisions run through the same
//! Cast as the mobile host. The ADB transport timestamps completed events.
use anyhow::{Context, Result, bail, ensure};
use image::{ColorType, ImageEncoder, codecs::png::PngEncoder};
use petit_hud::{self as hud, Center, ROD_BUTTON, ReticleCandidate, ReticleState};
use petit_task::{Cast, CastAction as Action, CastObservation};
use std::{fs::File, path::Path, sync::Arc, time::Duration};
use tokio::time::{Instant, sleep};

pub type Frame = Arc<Vec<u8>>;

pub trait Device {
    async fn read(&mut self) -> Result<Frame>;
    async fn check(&mut self) -> Result<()>;
    async fn send(&mut self, action: &str, point: [i32; 2]) -> Result<()>;
}

pub trait Vision {
    fn prepare(&mut self, frame: &[u8]) -> Result<()>;
    fn shadows(&mut self) -> Result<Vec<Center>>;
    fn ring(&mut self) -> Result<Option<ReticleCandidate>>;
}

pub(super) fn observe(frame: &[u8]) -> Result<CastObservation> {
    let hud = hud::observe_fishing(frame).context("需要 1280×576 BGRA 画面")?;
    Ok(CastObservation {
        ready: hud.ready,
        line_out: hud.line_out,
        bite: hud.bite,
        reel: hud.reel,
        red: hud.red,
        ..Default::default()
    })
}

struct Finger<'a, D> {
    device: &'a mut D,
    point: Option<[i32; 2]>,
    changed: Instant,
}

impl<D: Device> Finger<'_, D> {
    async fn touch(&mut self, next: Option<[i32; 2]>) -> Result<()> {
        if self.point == next {
            return Ok(());
        }
        let (action, point) = match (self.point, next) {
            (Some(p), None) => ("UP", p),
            (old, Some(p)) => {
                self.device.check().await?;
                // A timeout can mean that Android got the command but ADB lost
                // the reply. Retain the point for a final unconditional UP.
                self.point = Some(p);
                (if old.is_some() { "MOVE" } else { "DOWN" }, p)
            }
            (None, None) => return Ok(()),
        };
        self.device.send(action, point).await?;
        self.point = next;
        self.changed = Instant::now();
        Ok(())
    }
}

#[derive(Default)]
struct Sheet(Vec<u8>);

impl Sheet {
    const BAND: usize = 240 * 90 * 3;

    fn append(&mut self, frame: &[u8]) -> Result<()> {
        ensure!(frame.len() == 1280 * 576 * 4, "获取提示画面大小错误");
        self.0.reserve(Self::BAND);
        for row in &frame.as_chunks::<{ 1280 * 4 }>().0[285..375] {
            for &[b, g, r, _] in &row.as_chunks::<4>().0[..240] {
                self.0.extend_from_slice(&[r, g, b]);
            }
        }
        Ok(())
    }

    async fn save(mut self, device: &mut impl Device, path: &Path) -> Result<()> {
        for _ in 0..10 {
            sleep(Duration::from_millis(250)).await;
            device.check().await?;
            self.append(&device.read().await?)?;
        }
        let height = (self.0.len() / (240 * 3)) as u32;
        PngEncoder::new(File::create_new(path)?).write_image(
            &self.0,
            240,
            height,
            ColorType::Rgb8.into(),
        )?;
        Ok(())
    }
}

async fn play(
    finger: &mut Finger<'_, impl Device>,
    vision: &mut impl Vision,
    mut cast: Cast,
    epoch: Instant,
    mut sheet: Option<&mut Sheet>,
) -> Result<Action> {
    let mut action = Action::Aim;
    let mut hooked = None;
    finger.touch(Some(ROD_BUTTON)).await?;
    sleep(Duration::from_millis(1150)).await;
    loop {
        let frame = finger.device.read().await?;
        let mut hud = observe(&frame)?;
        let mut target = None;
        if matches!(action, Action::Aim | Action::Adjust) {
            vision.prepare(&frame)?;
            if let Some(ring) = vision.ring()? {
                let center = [f64::from(ring.cx), f64::from(ring.cy)];
                let fish = vision.shadows()?;
                hud.hit = ring.state == ReticleState::Hit && hud::aligned(center, &fish);
                target = finger.point.and_then(|p| hud::drag(p, center, &fish));
            }
        }
        let now = Instant::now();
        if let (Some(start), Some(sheet)) = (hooked, sheet.as_deref_mut()) {
            let elapsed = now.duration_since(start).as_millis() as usize;
            if (sheet.0.len() / Sheet::BAND * 250..2000).contains(&elapsed) {
                sheet.append(&frame)?;
            }
        }
        let hit = hud.hit;
        action = cast.step(
            now.duration_since(epoch).as_millis() as u64,
            hud,
            finger.point.is_some(),
            now.duration_since(finger.changed).as_millis() as u64,
        );
        match action {
            Action::Adjust => {
                if target.is_some() {
                    finger.touch(target).await?;
                }
                sleep(Duration::from_millis(470)).await;
            }
            Action::Wait => {}
            Action::Hold => {
                finger.touch(Some(ROD_BUTTON)).await?;
                if hooked.is_none() {
                    hooked = Some(finger.changed);
                    println!("咬钩");
                }
            }
            Action::Release | Action::Rest => {
                finger.touch(None).await?;
                if action == Action::Release {
                    println!(
                        "{}",
                        if hit {
                            "准星命中"
                        } else {
                            "准星未确认，等待实际咬钩"
                        }
                    );
                }
            }
            terminal => return Ok(terminal),
        }
    }
}

pub async fn run(
    device: &mut impl Device,
    vision: &mut impl Vision,
    cast: bool,
    result: Option<&Path>,
) -> Result<Option<Action>> {
    if let Some(path) = result {
        ensure!(!path.try_exists()?, "结果文件已存在");
    }
    let frame = device.read().await?;
    let ready = observe(&frame)?.ready;
    vision.prepare(&frame)?;
    let fish = vision.shadows()?.len();
    println!("鱼影 {fish}，鱼竿就绪 {ready}");
    if !cast || !ready || fish == 0 {
        return Ok(None);
    }

    // Recheck readiness on a fresh frame after the first model run.
    let mut hud = observe(&device.read().await?)?;
    hud.fish = true;
    let epoch = Instant::now();
    let mut core = Cast::default();
    if core.step(0, hud, false, 0) != Action::Aim {
        return Ok(None);
    }

    let mut finger = Finger {
        device,
        point: None,
        changed: epoch,
    };
    let mut sheet = result.map(|_| Sheet::default());
    let outcome = tokio::select! {
        r = play(&mut finger, vision, core, epoch, sheet.as_mut()) => r,
        _ = tokio::signal::ctrl_c() => Err(anyhow::anyhow!("用户中断")),
    };
    finger
        .touch(None)
        .await
        .context("请检查手机是否已松开鱼竿")?;
    let terminal = outcome?;
    match terminal {
        Action::Cancelled => println!("鱼竿已收回，未等到咬钩"),
        Action::NoBite => println!("等待咬钩超时，请检查是否需要手动收竿"),
        Action::NoReel | Action::Finished | Action::Timeout => {
            let name = match terminal {
                Action::NoReel => "no_reel",
                Action::Finished => "finished",
                _ => "timeout",
            };
            println!("收线结束 {name}，请以游戏获得提示为准");
            if let (Some(sheet), Some(path)) = (sheet, result) {
                sheet.save(device, path).await?;
            }
        }
        _ => bail!("意外的抛竿状态 {terminal:?}"),
    }
    Ok(Some(terminal))
}

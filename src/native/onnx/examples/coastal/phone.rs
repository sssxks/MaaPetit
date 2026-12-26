//! Pin one device before starting the video stream. Keep decoding while the
//! controller is sleeping or running inference and deliver only the latest frame.
use crate::cast::{Device, Frame};
use anyhow::{Context, Result, ensure};
use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    sync::Arc,
    thread,
    time::Duration,
};
use tokio::{sync::watch, time::timeout};

const FRAME_LEN: usize = 1280 * 576 * 4;
const WINDOW: &str = "dumpsys window | grep -E 'mCurrentFocus|cur='";

fn foreground(window: &str) -> bool {
    window.split_whitespace().any(|v| v == "cur=2400x1080")
        && window
            .lines()
            .any(|line| line.contains("mCurrentFocus=") && line.contains(" com.HoYoverse.Planet/"))
}

async fn output(cmd: Command, seconds: u64) -> Result<Output> {
    let result = timeout(
        Duration::from_secs(seconds),
        tokio::process::Command::from(cmd)
            .kill_on_drop(true)
            .output(),
    )
    .await
    .context("ADB 超时")??;
    ensure!(
        result.status.success(),
        "ADB 失败 {} {}",
        result.status,
        String::from_utf8_lossy(&result.stderr).trim()
    );
    Ok(result)
}

struct Adb {
    path: PathBuf,
    serial: String,
}

impl Adb {
    fn command(&self) -> Command {
        let mut cmd = Command::new(&self.path);
        cmd.args(["-s", &self.serial]);
        cmd
    }

    async fn check(&self) -> Result<()> {
        let mut cmd = self.command();
        cmd.args(["shell", WINDOW]);
        let result = output(cmd, 4).await?;
        ensure!(
            foreground(&String::from_utf8_lossy(&result.stdout)),
            "需要在前台打开星布谷地，横屏分辨率 2400×1080"
        );
        Ok(())
    }
}

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

// The controller may retain one frame. Recycle the displaced one where possible.
fn stream(mut input: impl Read, tx: watch::Sender<Option<Frame>>) {
    let mut buffer = vec![0; FRAME_LEN];
    while !tx.is_closed() && input.read_exact(&mut buffer).is_ok() {
        buffer = tx
            .send_replace(Some(Arc::new(buffer)))
            .and_then(Arc::into_inner)
            .unwrap_or_else(|| vec![0; FRAME_LEN]);
    }
}

pub(super) struct Phone {
    adb: Adb,
    frames: watch::Receiver<Option<Frame>>,
    // Drop pipes before joining the reader so a stalled phone cannot
    // keep read_exact blocked after an interrupt.
    _decoder: Process,
    _source: Process,
    _reader: Reader,
}

impl Phone {
    pub async fn connect(path: &Path) -> Result<Self> {
        let mut cmd = Command::new(path);
        cmd.arg("get-serialno");
        let result = output(cmd, 5).await?;
        let serial = std::str::from_utf8(&result.stdout)?.trim().to_owned();
        ensure!(
            serial != "unknown" && serial.split_whitespace().count() == 1,
            "请连接一台已授权调试的手机，或设置 ANDROID_SERIAL"
        );
        let adb = Adb {
            path: path.to_owned(),
            serial,
        };
        adb.check().await?;
        let mut source = Process(
            adb.command()
                .args([
                    "exec-out",
                    "screenrecord",
                    "--output-format=h264",
                    "--size",
                    "1280x576",
                    "--bit-rate",
                    "6000000",
                    "--time-limit",
                    "90",
                    "-",
                ])
                .stdout(Stdio::piped())
                .spawn()
                .context("无法启动手机录屏")?,
        );
        let mut decoder = Process(
            Command::new("ffmpeg")
                .args([
                    "-loglevel",
                    "error",
                    "-probesize",
                    "32",
                    "-analyzeduration",
                    "0",
                    "-flags",
                    "low_delay",
                    "-threads",
                    "1",
                    "-f",
                    "h264",
                    "-i",
                    "pipe:0",
                    "-pix_fmt",
                    "bgra",
                    "-f",
                    "rawvideo",
                    "pipe:1",
                ])
                .stdin(source.0.stdout.take().context("录屏管道未连接")?)
                .stdout(Stdio::piped())
                .spawn()
                .context("无法启动 FFmpeg")?,
        );
        let input = decoder.0.stdout.take().context("解码管道未连接")?;
        let (tx, frames) = watch::channel(None);
        let reader = thread::Builder::new()
            .name("coastal-video".into())
            .spawn(move || stream(input, tx))?;
        Ok(Self {
            adb,
            frames,
            _decoder: decoder,
            _source: source,
            _reader: Reader(Some(reader)),
        })
    }
}

struct Reader(Option<thread::JoinHandle<()>>);

impl Drop for Reader {
    fn drop(&mut self) {
        if let Some(reader) = self.0.take() {
            let _ = reader.join();
        }
    }
}

impl Device for Phone {
    async fn read(&mut self) -> Result<Frame> {
        timeout(Duration::from_secs(2), self.frames.changed())
            .await
            .context("手机视频流超时")?
            .context("手机视频流中断")?;
        self.frames
            .borrow_and_update()
            .clone()
            .context("未读取到手机画面")
    }

    async fn check(&mut self) -> Result<()> {
        self.adb.check().await
    }

    async fn send(&mut self, action: &str, [x, y]: [i32; 2]) -> Result<()> {
        let mut cmd = self.adb.command();
        cmd.args(["shell", "input", "motionevent", action])
            .arg(x.to_string())
            .arg(y.to_string());
        output(cmd, 3).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_and_landscape_must_both_match() {
        let active =
            "cur=2400x1080 app=2400x1080\nmCurrentFocus=Window{123 u0 com.HoYoverse.Planet/Game}";
        assert!(foreground(active));
        assert!(!foreground(&active.replace("Planet/", "Planet.beta/")));
        assert!(!foreground(
            &active.replace("cur=2400x1080", "cur=1080x2400")
        ));
        assert!(!foreground(&active.replace("mCurrentFocus", "mLastFocus")));
    }

    #[tokio::test]
    async fn slow_consumers_get_only_the_last_complete_frame() {
        let (tx, mut rx) = watch::channel(None);
        let mut data = vec![0; 2 * FRAME_LEN + 17];
        data[FRAME_LEN..2 * FRAME_LEN].fill(39);
        stream(data.as_slice(), tx);
        rx.changed().await.unwrap();
        assert!(rx.borrow().as_ref().unwrap().iter().all(|x| *x == 39));
        assert!(rx.changed().await.is_err());
    }
}

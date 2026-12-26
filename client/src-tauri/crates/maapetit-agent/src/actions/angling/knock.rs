//! Process playback stays on the thread that owns the COM apartment. Only
//! the two latest timestamps cross into the fishing loop, never audio.
use super::{message, GameWindow, Session};
use petit_audio::{
    window_process_id, AudioApartment, Contact, KnockStream, KnockTimer, Loopback, Timeline,
};
use std::{
    num::NonZeroU32,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

const SPLASH: f64 = 0.9;

#[derive(Clone, Copy, Default)]
struct Signal {
    heard: Option<f64>,
    knock: Option<f64>,
}

impl Signal {
    fn record(&mut self, block: Contact<'_>, received: f64) {
        if block.audible {
            self.heard = Some(received);
        }
        if let Some(&time) = block.times.last() {
            self.knock = Some(time);
        }
    }

    fn expired(self, timer: &mut KnockTimer, now: f64, patience: f64) -> bool {
        let Some(last) = self.heard else {
            return false;
        };
        if !KnockTimer::signal_recent((now - last).max(0.), SPLASH, patience) {
            return false;
        }
        timer.touch(now, SPLASH, patience);
        timer.silent_seconds(now, self.knock) >= patience
    }
}

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    latest: Mutex<Signal>,
}

impl Shared {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn open(&self, pid: NonZeroU32) -> Result<(Loopback, &'static str), String> {
        let apartment = AudioApartment::join()?;
        match apartment.process(pid, Duration::from_secs(2), || self.stopped()) {
            Ok(stream) => Ok((stream, "游戏进程音频")),
            Err(e) if self.stopped() => Err(e),
            // Only the initial open may use the fallback advertised in
            // the option. Never change the source after a device failure.
            Err(_) => AudioApartment::join()?
                .system()
                .map(|s| (s, "系统回环音频，其他应用的声音可能干扰识别")),
        }
    }

    fn listen(
        &self,
        pid: NonZeroU32,
        origin: Instant,
        ready: mpsc::Sender<Result<&'static str, String>>,
    ) {
        let (mut stream, source) = match self.open(pid) {
            Ok(opened) => opened,
            Err(e) => {
                let _ = ready.send(Err(e));
                return;
            }
        };
        let mut clock = Timeline::new(stream.format().rate);
        let mut detector = KnockStream::default();
        if self.stopped() || ready.send(Ok(source)).is_err() {
            return;
        }
        while !self.stopped() {
            let result = stream.pump(&mut clock, |block, received| {
                // Map QPC to the same epoch as mouse release. Keep the
                // capture timestamp even for a late batch of packets.
                let now = origin.elapsed().as_secs_f64();
                let contact = detector.feed(block.samples, now + (block.t - received), now);
                if let Ok(mut latest) = self.latest.lock() {
                    latest.record(contact, now);
                }
            });
            if result.is_err() {
                break;
            }
        }
        // Invalidate stale evidence before a driver can block in Stop.
        if let Ok(mut latest) = self.latest.lock() {
            *latest = Signal::default();
        }
    }
}

pub(super) struct Monitor {
    shared: Arc<Shared>,
    origin: Instant,
    worker: thread::JoinHandle<()>,
    armed: Option<(u64, KnockTimer)>,
    patience: f64,
}

impl Monitor {
    pub(super) fn start(
        session: &Session<'_>,
        window: &GameWindow,
        node: &str,
        patience: Duration,
    ) -> Option<Self> {
        let pid = window_process_id(window.0 .0 as usize)?;
        let origin = Instant::now();
        let shared = Arc::new(Shared::default());
        let reader = Arc::clone(&shared);
        let (send, ready) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("maapetit-knock".into())
            .spawn(move || reader.listen(pid, origin, send))
            .ok()?;
        let monitor = Self {
            shared,
            origin,
            worker,
            armed: None,
            patience: patience.as_secs_f64(),
        };
        while origin.elapsed() < Duration::from_secs(4) && !session.stopping() && window.active() {
            match ready.recv_timeout(Duration::from_millis(40)) {
                Ok(Ok(source)) => {
                    message::write(node, &format!("已开启碰钩声检测（{source}）。"));
                    return Some(monitor);
                }
                Ok(Err(_)) | Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
        if !session.stopping() {
            message::write(node, "音频采集未能启动，本次使用画面判断咬钩。");
        }
        None
    }

    pub(super) fn arm(&mut self, released: u64) {
        self.armed = Some((
            released,
            KnockTimer::new(self.origin.elapsed().as_secs_f64(), SPLASH),
        ));
    }

    pub(super) fn missed(&mut self) -> Option<u64> {
        if self.worker.is_finished() {
            return None;
        }
        let (released, timer) = self.armed.as_mut()?;
        let signal = *self.shared.latest.lock().ok()?;
        if !signal.expired(timer, self.origin.elapsed().as_secs_f64(), self.patience) {
            return None;
        }
        let released = *released;
        self.armed = None;
        Some(released)
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        // Don't strand the task on a driver that hangs during Stop.
        let start = Instant::now();
        while !self.worker.is_finished() && start.elapsed() < Duration::from_secs(2) {
            thread::sleep(Duration::from_millis(5));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(when: f64, knock: Option<f64>) -> Signal {
        Signal {
            heard: Some(when),
            knock,
        }
    }

    #[test]
    fn silence_starts_after_splash_and_a_new_knock_restarts_the_timer() {
        let mut timer = KnockTimer::new(0.1, SPLASH);
        for now in 1..=8 {
            let now = now as f64;
            assert!(!heard(now, Some(0.8)).expired(&mut timer, now, 8.));
        }
        assert!(heard(9., Some(0.8)).expired(&mut timer, 9., 8.));
        for now in 9..=16 {
            let now = now as f64;
            assert!(!heard(now, Some(9.)).expired(&mut timer, now, 8.));
        }
        assert!(heard(17., Some(9.)).expired(&mut timer, 17., 8.));
    }

    #[test]
    fn muted_output_device_loss_and_game_pauses_are_not_evidence() {
        let mut timer = KnockTimer::new(0.1, SPLASH);
        assert!(!Signal::default().expired(&mut timer, 8., 4.));
        assert!(!heard(1., None).expired(&mut timer, 9., 4.));
        assert!(!heard(9., None).expired(&mut timer, 9., 4.));
        assert!(!heard(10., None).expired(&mut timer, 10., 4.));
        for t in 20..24 {
            assert!(!heard(t as f64, None).expired(&mut timer, t as f64, 4.));
        }
        assert!(heard(24., None).expired(&mut timer, 24., 4.));
        assert!(!Signal::default().expired(&mut timer, 24.1, 4.));
    }
}

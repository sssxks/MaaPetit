//! Scoped OCR pipeline. The UI owns the controller and releases each frame
//! after copying price crops. Only one worker ever borrows the recognizer.
use std::sync::mpsc::{Receiver, Sender, channel};

const INTERRUPTED: &str = "单价读取已中断";
type Prices<E> = Result<Vec<u32>, E>;

struct Page<C, E> {
    crops: Vec<C>,
    reply: Sender<Prices<E>>,
}

pub struct PriceQueue<C, E>(Sender<Page<C, E>>);
pub struct PriceRead<E>(Receiver<Prices<E>>);

impl<C, E: From<&'static str>> PriceQueue<C, E> {
    pub fn submit(&self, crops: Vec<C>) -> Result<PriceRead<E>, E> {
        let (reply, result) = channel();
        self.0
            .send(Page { crops, reply })
            .map_err(|_| E::from(INTERRUPTED))?;
        Ok(PriceRead(result))
    }
}

impl<E: From<&'static str>> PriceRead<E> {
    pub fn finish(self) -> Prices<E> {
        self.0.recv().map_err(|_| E::from(INTERRUPTED))?
    }
}

/// scan_servings queues at most 99 crops. A reply channel per page preserves
/// order and lets a failed UI operation abandon the results without blocking
/// the worker. Join before the controller can recover or reuse the reader.
pub fn with_price_queue<C: Send, E: Send, T>(
    mut read: impl FnMut(&[C]) -> Prices<E> + Send,
    scan: impl FnOnce(&PriceQueue<C, E>) -> T,
) -> T {
    std::thread::scope(|scope| {
        let (jobs, requests) = channel::<Page<C, E>>();
        scope.spawn(move || {
            for page in requests {
                let _ = page.reply.send(read(&page.crops));
            }
        });
        scan(&PriceQueue(jobs))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn work_starts_before_collect_and_drains_on_early_exit() {
        let (started, ready) = channel();
        let (advance, advanced) = channel();
        let mut seen = vec![];
        let written = &mut seen;
        with_price_queue(
            move |crops: &[u32]| -> Prices<&'static str> {
                written.extend_from_slice(crops);
                if crops == [1] {
                    started.send(()).unwrap();
                    advanced.recv_timeout(Duration::from_secs(3)).unwrap();
                }
                Ok(crops.to_vec())
            },
            |q| {
                let first = q.submit(vec![1]).unwrap();
                ready.recv_timeout(Duration::from_secs(3)).unwrap();
                drop(q.submit(vec![2, 3]).unwrap());
                advance.send(()).unwrap();
                assert_eq!(first.finish().unwrap(), [1]);
            },
        );
        assert_eq!(seen, [1, 2, 3]);
    }
}

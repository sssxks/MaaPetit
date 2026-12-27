mod blind;
mod swing;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Stop {
    Stopped,
    NoTree,
    NoStamina,
    Blocked,
    Vitality,
    AxeLost,
    MissingFrame,
    NoStartLine,
    LineLost,
    NeedsCamera,
    Budget,
}
type Result<T = ()> = std::result::Result<T, Stop>;

#[derive(PartialEq, Debug, Clone, Copy)]
enum Prompt {
    Pick,
    Other,
    Pending,
}

trait Host {
    type Frame;
    fn now(&self) -> f64;
    fn check(&self) -> Result;
    fn wait(&self, s: f64) -> Result;
    fn hold(&self, key: &str, s: f64) -> Result;
    fn pressed<T>(&self, key: &str, body: impl FnOnce() -> Result<T>) -> Result<T>;
    fn turn(&self, dx: i32, dy: i32) -> Result;
    fn pitch(&self, u: f64) -> Result;
    fn capture(&self) -> Option<Self::Frame>;
    fn log(&self, text: &str);
    fn count(&self, n: u32, unit: &str);
    fn axe(&self, f: &Self::Frame) -> bool;
    fn equip(&self, f: Option<&Self::Frame>) -> Result;
    fn walking(&self) -> Result;
    fn vitality(&self, f: &Self::Frame) -> bool;
    fn low(&self, f: &Self::Frame) -> bool;
    fn stamina(
        &self,
        f: Self::Frame,
        enabled: bool,
        attempt: Option<u32>,
    ) -> Result<(Self::Frame, u32)>;
    fn prompt(&self, f: &Self::Frame) -> Prompt;

    fn pickup_ready(&self) -> bool {
        true
    }
    fn pickup_walking(&self, f: &Self::Frame) -> Result {
        self.check()?;
        if self.pickup_ready() && self.prompt(f) == Prompt::Pick {
            self.check()?;
            self.hold("interact", 0.65)?;
            self.log("随手拾取：赶路时识别到「拾取」，已长按交互键。");
        }
        Ok(())
    }
}
mod axe;
mod pickup;
#[cfg(test)]
mod tests;

mod desktop;
mod food;
mod light;
mod line;
mod low;
mod mask;
mod model;
mod pitch;
mod ridge;
mod yaw;

use low::Progress;
mod orchard;
mod side;

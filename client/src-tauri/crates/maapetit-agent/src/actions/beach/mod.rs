mod model;
pub(super) use session::run;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Detection {
    id: u8,
    score: f64,
    rect: [f64; 4],
    warning: Option<u8>,
}
type Point = (f64, f64);
impl Detection {
    fn center(self) -> Point {
        let [a, b, c, d] = self.rect;
        ((a + c) * 0.5, (b + d) * 0.5)
    }
    fn iou(self, other: Self) -> f64 {
        let [a, b, c, d] = self.rect;
        let [e, f, g, h] = other.rect;
        let intersection = (c.min(g) - a.max(e)).max(0.) * (d.min(h) - b.max(f)).max(0.);
        intersection / ((c - a) * (d - b) + (g - e) * (h - f) - intersection).max(1e-9)
    }
}

mod approach;
mod associate;
mod clamp;
mod contour;
mod desktop;
mod detect;
mod edge;
mod equip;
mod frame;
mod guard;
mod horizon;
mod landmarks;
mod lane;
mod meal;
mod motion;
mod oblique;
mod options;
mod orbit;
mod overlay;
mod path;
mod pier;
mod progress;
mod pursuit;
mod recording;
mod recovery;
mod reef;
#[cfg(test)]
mod replay;
mod returning;
mod reward;
mod route;
mod runtime;
mod sand;
mod search;
mod session;
mod shore;
mod simulation;
mod species;
mod survey;
mod terrain;
mod tongs;
mod tracking;

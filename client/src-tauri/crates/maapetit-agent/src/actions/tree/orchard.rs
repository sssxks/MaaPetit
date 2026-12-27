//! Orchard map coordinates are relative to the first 1280 × 720 view.
use super::{Host, Stop};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

type Result<T = ()> = std::result::Result<T, &'static str>;
const OX: i32 = 1024;
const OY: i32 = 800;
const W: usize = 3328;
const H: usize = 2320;
const DATA: &str = "地图内容不完整，请重新扫描";
const IO: &str = "请检查配置目录读写权限或关闭占用地图文件的程序";
#[derive(Clone, Copy, Debug, PartialEq)]
struct Point(f64, f64);
impl Point {
    fn dist(self, p: Self) -> f64 {
        (self.0 - p.0).hypot(self.1 - p.1)
    }
    fn foot(self) -> Self {
        Self(self.0, self.1 + 15.)
    }
    fn coords(self) -> [f64; 2] {
        [self.0, self.1]
    }
    fn canvas(self) -> [i32; 2] {
        [
            self.0.round_ties_even() as i32 + OX,
            self.1.round_ties_even() as i32 + OY,
        ]
    }
}
#[derive(Debug, Clone, Copy, PartialEq)]
struct Tree {
    index: usize,
    center: Point,
    side: i32,
}
impl Tree {
    fn name(self) -> String {
        format!("T{:02}", self.index + 1)
    }
    fn foot(self) -> Point {
        self.center.foot()
    }
    fn stand(self) -> Point {
        Point(self.center.0 - 12. * self.side as f64, self.foot().1)
    }
}

struct Selection {
    token: String,
    trees: Vec<Tree>,
    blocked: Vec<Point>,
}
fn folder() -> PathBuf {
    std::env::var("MAAPETIT_ORCHARD_DIR")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(|s| PathBuf::from(s.trim()))
        .unwrap_or_else(|| crate::data_dir().join("config/orchard"))
}
fn write(path: &Path, data: &[u8]) -> Result {
    let dir = path.parent().ok_or(IO)?;
    fs::create_dir_all(dir).map_err(|_| IO)?;
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|_| IO)?;
    file.write_all(data).map_err(|_| IO)?;
    file.as_file().sync_all().map_err(|_| IO)?;
    file.persist(path).map_err(|_| IO)?;
    Ok(())
}
fn version(base: &[u8], atlas: &[u8]) -> String {
    let mut hash = Sha256::new();
    hash.update(base);
    hash.update(atlas);
    format!("{:x}", hash.finalize())[..12].into()
}
impl Selection {
    fn parse(code: &str) -> Result<Self> {
        let invalid = "请复制完整的选树代码";
        let mut parts = code.split('|');
        let token = parts.next().ok_or(invalid)?;
        if code.len() > 3000
            || token.len() != 12
            || !token
                .bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        {
            return Err(invalid);
        }
        let unpack = |s: &str| -> Result<Vec<Point>> {
            let err = "坐标格式错误";
            if s.is_empty() {
                return Ok(Vec::new());
            }
            let number = |s: &str| {
                let digits = s.strip_prefix('-').unwrap_or(s);
                if digits.len() > 4 || !digits.bytes().all(|c| c.is_ascii_digit()) {
                    return Err(err);
                }
                s.parse::<i32>().map_err(|_| err)
            };
            s.split(';')
                .map(|pair| {
                    let (a, b) = pair.split_once(',').ok_or(err)?;
                    let p = Point(number(a)? as f64, number(b)? as f64);
                    let [x, y] = p.canvas();
                    if x as usize >= W || y as usize >= H {
                        return Err("目标超出地图范围");
                    }
                    Ok(p)
                })
                .collect()
        };
        let points = unpack(parts.next().ok_or(invalid)?)?;
        let blocked = unpack(parts.next().ok_or(invalid)?)?;
        if parts.next().is_some() {
            return Err(invalid);
        }
        if !(1..=64).contains(&points.len()) || blocked.len() > 100 {
            return Err("请选择 1 至 64 棵树，禁行标记不超过 100 个");
        }
        if points
            .iter()
            .enumerate()
            .any(|(i, p)| points[..i].iter().any(|&q| p.dist(q) < 16.))
        {
            return Err("选中的树位重叠，请复核");
        }
        let trees = points
            .into_iter()
            .enumerate()
            .map(|(index, center)| Tree {
                index,
                center,
                side: 1,
            })
            .collect();
        Ok(Self {
            token: token.into(),
            trees,
            blocked,
        })
    }
    fn load(&self, dir: &Path) -> Result<(Vec<u8>, Vec<u8>)> {
        let read =
            |name: &str| fs::read(dir.join(name)).map_err(|_| "缺少地图，请先留空选树码并扫描");
        let base = read("base.png")?;
        let atlas = read("atlas.png")?;
        if version(&base, &atlas) != self.token {
            return Err("选树代码与地图版本不一致，请打开最新选树页");
        }
        let decode = |data: &[u8], size| {
            let image = image::load_from_memory(data).map_err(|_| DATA)?.into_rgb8();
            if image.dimensions() != size {
                return Err(DATA);
            }
            let mut bgr = image.into_raw();
            for p in bgr.chunks_exact_mut(3) {
                p.swap(0, 2);
            }
            Ok(bgr)
        };
        Ok((
            decode(&base, (1280, 720))?,
            decode(&atlas, (W as u32, H as u32))?,
        ))
    }
}

fn picker(dir: &Path, state: Value) -> Result {
    let page = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../src/maapetit/agent/orchard/orchard_picker.html"
    ));
    let safe = state.to_string().replace('<', "\\u003c");
    let html = page
        .replace("data:image/jpeg;base64,", "data:image/png;base64,")
        .replace("__MAP_DATA__", &safe);
    write(&dir.join("picker.html"), html.as_bytes())
}
mod harvest;
mod ledger;

mod camera;
mod controller;
mod map;
mod motion;
mod navigation;
mod register;
pub(super) use controller::run;

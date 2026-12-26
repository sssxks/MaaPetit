use super::Result;
use npyz::{NpyFile, Order};
use petit_flower::{Atlas, Digits};
use std::{fs::File, io::BufReader, path::Path};
use zip::ZipArchive;

struct Archive(ZipArchive<File>);

impl Archive {
    fn open(path: &Path) -> Result<Self> {
        let file =
            File::open(path).map_err(|e| format!("无法打开花卉资源 {}：{e}", path.display()))?;
        Ok(Self(
            ZipArchive::new(file).map_err(|e| format!("花卉资源损坏：{e}"))?,
        ))
    }

    fn read<T: npyz::Deserialize>(&mut self, name: &str, shape: &[u64]) -> Result<Vec<T>> {
        let entry = self
            .0
            .by_name(&format!("{name}.npy"))
            .map_err(|e| format!("缺少花卉资源 {name}：{e}"))?;
        let array =
            NpyFile::new(BufReader::new(entry)).map_err(|e| format!("无法读取 {name}：{e}"))?;
        // The first dimension of a collection grows as new samples are added.
        if array.order() != Order::C
            || array.shape().len() != shape.len()
            || array
                .shape()
                .iter()
                .zip(shape)
                .any(|(&got, &expected)| got == 0 || (expected != 0 && got != expected))
        {
            return Err(format!("花卉资源 {name} 尺寸不符。"));
        }
        array
            .into_vec()
            .map_err(|e| format!("花卉资源 {name} 数据无效：{e}"))
    }
}

pub(super) struct Icon {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

pub(super) struct Assets {
    pub names: Vec<String>,
    pub atlas: Atlas,
    pub digits: Digits,
    pub plant: Icon,
    pub flower: Icon,
    pub ten: Icon,
    pub selector: Icon,
    pub brush: Icon,
    pub moon: Icon,
    pub items: Icon,
}

impl Assets {
    pub fn load(dir: &Path) -> Result<Self> {
        let mut inventory = Archive::open(&dir.join("flower_inventory.npz"))?;
        let names = inventory.read::<String>("names", &[0])?;
        let icons = inventory.read("icons", &[2 * names.len() as u64, 32, 32, 3])?;
        let atlas = Atlas::new(&icons)?;
        let mut ui = Archive::open(&dir.join("flower_ui.npz"))?;
        let labels = ui
            .read::<i32>("labels", &[0])?
            .into_iter()
            .map(u8::try_from)
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|_| "花卡数量标签无效。")?;
        let digits = Digits::new(&ui.read("digits", &[labels.len() as u64, 12, 8])?, &labels)?;
        let mut icon = |name, shape: &[u64]| -> Result<Icon> {
            let pixels = ui.read(name, shape)?;
            Ok(Icon {
                width: shape[1] as usize,
                height: shape[0] as usize,
                pixels,
            })
        };
        Ok(Self {
            names,
            atlas,
            digits,
            plant: icon("plant", &[24, 45])?,
            flower: icon("flower", &[34, 30])?,
            ten: icon("ten", &[21, 44])?,
            selector: icon("selector", &[30, 19])?,
            brush: icon("brush", &[39, 37, 3])?,
            moon: icon("moon", &[39, 37, 3])?,
            items: icon("items", &[39, 37, 3])?,
        })
    }
}

#[cfg(test)]
pub(super) fn sample_card() -> image::RgbImage {
    use image::{
        imageops::{resize, FilterType},
        Rgb, RgbImage,
    };
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../resource/data");
    let mut inventory = Archive::open(&dir.join("flower_inventory.npz")).unwrap();
    let icons = inventory.read::<u8>("icons", &[0, 32, 32, 3]).unwrap();
    let artwork = RgbImage::from_raw(32, 32, icons[..32 * 32 * 3].to_vec()).unwrap();
    let mut ui = Archive::open(&dir.join("flower_ui.npz")).unwrap();
    let labels = ui.read::<i32>("labels", &[0]).unwrap();
    let i = labels.iter().position(|&d| d == 1).unwrap();
    let digits = ui.read::<u8>("digits", &[0, 12, 8]).unwrap();
    let bg = Rgb([75, 83, 90]);
    let mut card = RgbImage::from_pixel(80, 80, bg);
    image::imageops::replace(
        &mut card,
        &resize(&artwork, 69, 69, FilterType::Triangle),
        5,
        6,
    );
    for y in 56..75 {
        for x in 49..73 {
            card[(x, y)] = bg;
        }
    }
    for (n, &v) in digits[i * 96..][..96].iter().enumerate() {
        card[(59 + (n % 8) as u32, 58 + (n / 8) as u32)] = Rgb([v - 8, v, v + 7]);
    }
    card
}

#[cfg(test)]
pub(super) fn fixture() -> Assets {
    Assets::load(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../resource/data")
            .as_path(),
    )
    .unwrap()
}

#[test]
fn opens_packaged_flower_tables_without_python() {
    let assets = fixture();
    assert_eq!(assets.atlas.icon_count(), assets.names.len() * 2);
    assert!(assets
        .names
        .iter()
        .all(|s| !s.is_empty() && !s.contains('\0')));
}

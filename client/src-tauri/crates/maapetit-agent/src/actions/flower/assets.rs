use super::Result;
use petit_flower::{npz::Tables, Atlas, Digits};
use std::path::Path;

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
        let (tables, mut ui) = Tables::load(dir)?;
        let atlas = Atlas::new(&tables.icons)?;
        let digits = Digits::new(&tables.digits, &tables.labels)?;
        let mut icon = |name, shape: &[usize]| -> Result<Icon> {
            let pixels = ui.pixels(name, shape)?;
            Ok(Icon {
                width: shape[1],
                height: shape[0],
                pixels,
            })
        };
        Ok(Self {
            names: tables.names,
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
    let (tables, _) = Tables::load(&dir).unwrap();
    let artwork = RgbImage::from_raw(32, 32, tables.icons[..32 * 32 * 3].to_vec()).unwrap();
    let i = tables.labels.iter().position(|&d| d == 1).unwrap();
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
    for (n, &v) in tables.digits[i * 96..][..96].iter().enumerate() {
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

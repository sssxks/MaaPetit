use super::{Code, LineReader, Point, Roi, Screen};
use image::{
    imageops::{resize, FilterType},
    GrayImage, Luma, RgbaImage,
};
use std::sync::LazyLock;

const ROW: [i32; 8] = [-135, -98, -62, -25, 19, 55, 92, 128];

fn crop(frame: &impl Screen, [x, y, w, h]: Roi) -> GrayImage {
    let data = frame.pixels();
    GrayImage::from_fn(w as u32, h as u32, |dx, dy| {
        let i = ((y as usize + dy as usize) * 1280 + x as usize + dx as usize) * 3;
        let [b, g, r] = [data[i], data[i + 1], data[i + 2]].map(u32::from);
        Luma([((29 * b + 150 * g + 77 * r + 128) >> 8) as u8])
    })
}

fn load(bytes: &[u8]) -> RgbaImage {
    image::load_from_memory(bytes)
        .expect("embedded visit panel artwork")
        .into_rgba8()
}

macro_rules! icon {
    ($name:literal) => {
        load(include_bytes!(concat!(
            "../../../../../../../../resource/image/ui/",
            $name,
            ".png"
        )))
    };
}

static PASTE: LazyLock<Template> = LazyLock::new(|| Template::new(icon!("star_code_paste")));
static USE: LazyLock<Template> = LazyLock::new(|| Template::new(icon!("star_code_use")));
static VISIT: LazyLock<Template> = LazyLock::new(|| Template::new(icon!("star_code_visit")));
static DISABLED: LazyLock<(Vec<u8>, u8)> = LazyLock::new(|| {
    let values: Vec<_> = icon!("star_code_visit")
        .pixels()
        .map(|p| {
            let [r, g, b, _] = p.0.map(u32::from);
            ((29 * b + 150 * g + 77 * r + 128) >> 8) as u8
        })
        .collect();
    let median = *values.clone().select_nth_unstable(values.len() / 2).1;
    (values, median)
});
static MULTIPLAYER: LazyLock<Template> =
    LazyLock::new(|| Template::new(icon!("multiplayer_entry")));
static HOME: LazyLock<[Template; 2]> = LazyLock::new(|| {
    let original = icon!("return_home");
    [
        Template::new(resize(&original, 51, 52, FilterType::Triangle)),
        Template::new(original),
    ]
});

// Match locally so that a frame containing a star code never enters Maa recognition.
// Absolute correlation also detects a disabled button when its label is inverted.
struct Template {
    size: Point,
    samples: Vec<(usize, usize, i32)>,
    energy: f64,
}

#[derive(Clone, Copy)]
struct Hit {
    score: f64,
    at: Point,
    mean: f64,
}

impl Template {
    fn new(icon: RgbaImage) -> Self {
        let mut samples = Vec::new();
        for (x, y, p) in icon.enumerate_pixels() {
            let [r, g, b, a] = p.0.map(i32::from);
            if a == 0 {
                continue;
            }
            let v = (29 * b + 150 * g + 77 * r + 128) >> 8;
            if x % 2 == 0 && y % 2 == 0 {
                samples.push((x as usize, y as usize, v));
            }
        }
        let n = samples.len() as i32;
        let sum = samples.iter().map(|s| s.2).sum::<i32>();
        let energy = f64::from(n) * samples.iter().map(|s| f64::from(s.2).powi(2)).sum::<f64>()
            - f64::from(sum).powi(2);
        for (_, _, v) in &mut samples {
            *v = *v * n - sum;
        }
        Self {
            size: (icon.width() as i32, icon.height() as i32),
            samples,
            energy,
        }
    }

    fn find(&self, frame: &impl Screen, roi: Roi, invert: bool, threshold: f64) -> Option<Hit> {
        let [x, y, w, h] = roi;
        let image = crop(frame, roi);
        let n = self.samples.len() as f64;
        let mut best = None;
        let mut high = threshold;
        for dy in 0..=h - self.size.1 {
            for dx in 0..=w - self.size.0 {
                let mut sum = 0;
                let mut square = 0;
                let mut cross = 0i64;
                for &(sx, sy, weight) in &self.samples {
                    let i = (dy as usize + sy) * w as usize + dx as usize + sx;
                    let v = i32::from(image.as_raw()[i]);
                    sum += v;
                    square += v * v;
                    cross += i64::from(v) * i64::from(weight);
                }
                let energy = f64::from(square) * n - f64::from(sum).powi(2);
                if energy <= 0. {
                    continue;
                }
                let score = cross as f64 / (energy * self.energy).sqrt();
                let quality = if invert { score.abs() } else { score };
                if quality > high {
                    best = Some(Hit {
                        score: quality,
                        at: (x + dx + self.size.0 / 2, y + dy + self.size.1 / 2),
                        mean: f64::from(sum) / n,
                    });
                    high = quality;
                }
            }
        }
        best
    }
}

fn doors(frame: &impl Screen) -> impl Iterator<Item = Hit> + '_ {
    HOME.iter()
        .filter_map(move |icon| icon.find(frame, [710, 0, 220, 88], false, 0.82))
        .filter(|hit| hit.mean >= 125.)
}

pub(super) fn home(frame: &impl Screen) -> bool {
    doors(frame).next().is_some()
}

pub(in crate::actions) fn home_point(frame: &impl Screen) -> Option<Point> {
    doors(frame)
        .max_by(|a, b| a.score.total_cmp(&b.score))
        .map(|hit| hit.at)
}

pub(super) fn multiplayer(frame: &impl Screen) -> Option<Point> {
    MULTIPLAYER
        .find(frame, [0, 0, 300, 155], false, 0.76)
        .map(|hit| hit.at)
}

fn label(frame: &impl Screen, reader: &mut impl LineReader, roi: Roi) -> Option<String> {
    let text = reader.read(&crop(frame, roi))?;
    Some(
        text.split_whitespace()
            .collect::<String>()
            .to_ascii_uppercase(),
    )
}

fn english_tab(frame: &impl Screen, reader: &mut impl LineReader) -> bool {
    label(frame, reader, [511, 151, 80, 21]).as_deref() == Some("USESTAR")
        && label(frame, reader, [515, 168, 74, 24]).as_deref() == Some("CODE")
}

pub(super) fn use_tab(frame: &impl Screen, reader: &mut impl LineReader) -> Option<Point> {
    USE.find(frame, [424, 115, 227, 126], true, 0.76)
        .map(|hit| hit.at)
        .or_else(|| english_tab(frame, reader).then_some((552, 170)))
}

#[derive(Copy, Clone)]
pub(super) struct Panel {
    paste: Point,
    pub(super) submit: Point,
    enabled: bool,
}

impl Panel {
    pub(super) fn detect(frame: &impl Screen, reader: &mut impl LineReader) -> Option<Self> {
        let paste = PASTE.find(frame, [818, 308, 84, 62], false, 0.76)?.at;
        let submit = if let Some(hit) = VISIT.find(frame, [595, 462, 122, 50], true, 0.76) {
            USE.find(frame, [486, 147, 132, 47], false, 0.76)?;
            (640, hit.at.1)
        } else {
            if !english_tab(frame, reader)
                || label(frame, reader, [620, 467, 77, 39]).as_deref() != Some("VISIT")
            {
                return None;
            }
            (640, 487)
        };
        let mut button = crop(frame, [submit.0 - 32, submit.1 - 15, 96, 30]).into_raw();
        // English and Chinese share a disabled background but have different glyphs.
        let (disabled, background) = &*DISABLED;
        let change = button
            .iter()
            .zip(disabled)
            .map(|(v, old)| usize::from(v.abs_diff(*old)))
            .sum::<usize>();
        let median = *button.select_nth_unstable(1440).1;
        Some(Self {
            paste,
            submit,
            enabled: median.abs_diff(*background) > 6 && change > 18 * button.len(),
        })
    }
    pub(super) fn same(self, other: Self) -> bool {
        self.paste.0.abs_diff(other.paste.0) <= 4
            && self.paste.1.abs_diff(other.paste.1) <= 4
            && self.submit.1.abs_diff(other.submit.1) <= 4
    }
    pub(super) fn region(
        self,
        frame: &impl Screen,
        reader: &mut impl LineReader,
        code: &Code,
    ) -> bool {
        code.region.as_ref().is_none_or(|expected| {
            label(frame, reader, [385, self.paste.1 - 18, 91, 36]).as_ref() == Some(expected)
        })
    }
    pub(super) fn focus(self) -> Point {
        (self.submit.0 + ROW[0], self.paste.1)
    }
    pub(super) fn row(self, frame: &impl Screen) -> Row {
        Row(ROW.map(|delta| {
            crop(
                frame,
                [self.submit.0 + delta - 14, self.paste.1 - 17, 28, 34],
            )
        }))
    }
    pub(super) fn ready(self, row: &Row, reader: &mut impl LineReader, code: &Code) -> bool {
        self.enabled && row.occupied() == u8::MAX && row.matches(reader, code)
    }
}

pub(super) struct Row([GrayImage; 8]);

fn bounds(cell: &GrayImage) -> Option<[u32; 4]> {
    let (mut x0, mut y0, mut x1, mut y1) = (28, 34, 0, 0);
    let mut ink = 0;
    for (x, y, p) in cell.enumerate_pixels() {
        if p[0] < 145 {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
            ink += 1;
        }
    }
    if ink <= 12 {
        return None;
    }
    let (w, h) = (x1 - x0, y1 - y0);
    // Ignore the blinking caret.
    (!(w <= 4 && h >= 18)).then_some([x0, y0, w, h])
}

impl Row {
    pub(super) fn occupied(&self) -> u8 {
        self.0.iter().enumerate().fold(0, |bits, (i, cell)| {
            bits | (u8::from(bounds(cell).is_some()) << i)
        })
    }
    fn matches(&self, reader: &mut impl LineReader, code: &Code) -> bool {
        let mut line = GrayImage::from_pixel(8 * 30, 28, Luma([205]));
        let mut offset = 0;
        for cell in &self.0 {
            let Some([x, y, w, h]) = bounds(cell) else {
                return false;
            };
            let glyph = image::imageops::crop_imm(cell, x, y, w, h).to_image();
            let glyph = resize(&glyph, w, 18, FilterType::Triangle);
            image::imageops::replace(&mut line, &glyph, i64::from(offset + 1), 5);
            offset += w + 2;
        }
        let line = image::imageops::crop_imm(&line, 0, 0, offset, 28).to_image();
        reader
            .read(&line)
            .is_some_and(|text| text.trim().as_bytes().eq_ignore_ascii_case(&code.body))
    }
}

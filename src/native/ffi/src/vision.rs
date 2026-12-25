use petit_flower::{
    grid::Grid,
    vision::{self, Frame, Occlusion},
};
use std::{panic::catch_unwind, slice};

#[derive(Clone, Copy)]
#[repr(C)]
pub struct Image {
    data: *const u8,
    len: u32,
    width: u32,
    height: u32,
    stride: u32,
    format: u32,
}

#[derive(Clone, Copy)]
#[repr(C)]
pub struct Probe {
    x: i32,
    y: i32,
    grid_x: i32,
    grid_y: i32,
    pitch_x: f64,
    pitch_y: f64,
    flags: u32,
}

#[repr(C)]
pub struct Point {
    x: i32,
    y: i32,
}

struct View<'a> {
    pixels: &'a [u8],
    size: (usize, usize),
    stride: usize,
    channels: usize,
    rgb: bool,
}

impl Image {
    // SAFETY: the caller must keep data readable and immutable for 'self.
    unsafe fn view(&self) -> Option<View<'_>> {
        let (channels, rgb) = match self.format {
            0 => (3, false),
            1 => (4, true),
            2 => (4, false),
            _ => return None,
        };
        let (width, height, stride) = (
            self.width as usize,
            self.height as usize,
            self.stride as usize,
        );
        if self.data.is_null() || width == 0 || height == 0 {
            return None;
        }
        let row = width.checked_mul(channels)?;
        let needed = stride.checked_mul(height - 1)?.checked_add(row)?;
        if stride < row || needed > self.len as usize || needed > isize::MAX as usize {
            return None;
        }
        // SAFETY: the checked row extent is within the caller-owned buffer.
        let pixels = unsafe { slice::from_raw_parts(self.data, needed) };
        Some(View {
            pixels,
            size: (width, height),
            stride,
            channels,
            rgb,
        })
    }
}

impl Frame for View<'_> {
    fn size(&self) -> (usize, usize) {
        self.size
    }
    fn bgr(&self, x: usize, y: usize) -> [u8; 3] {
        let start = y * self.stride + x * self.channels;
        let px = &self.pixels[start..start + 3];
        if self.rgb {
            [px[2], px[1], px[0]]
        } else {
            [px[0], px[1], px[2]]
        }
    }
}

fn preview(image: &View<'_>, p: Probe) -> Option<Point> {
    let grid = Grid {
        center: (p.grid_x, p.grid_y),
        right: (p.pitch_x, 0.),
        down: (0., p.pitch_y),
        perspective: 0.,
    };
    let hud = Occlusion {
        shaded: p.flags & 2 != 0,
        meter: p.flags & 4 != 0,
        name: p.flags & 8 != 0,
        near_header: p.flags & 16 != 0,
    };
    let (x, y) = vision::preview_center(image, (p.x, p.y), grid, p.flags & 1 != 0, hud)?;
    Some(Point { x, y })
}

/// # Safety
/// The three descriptors must be valid and aligned. Image data must remain
/// readable and immutable for the call; output must be separate writable memory.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_flower_preview_v1(
    frame: *const Image,
    probe: *const Probe,
    out: *mut Point,
) -> i32 {
    if frame.is_null() || probe.is_null() || out.is_null() {
        return -1;
    }
    // SAFETY: descriptors are valid for the duration of this call.
    let (Some(image), p) = (unsafe { (*frame).view() }, unsafe { *probe }) else {
        return -1;
    };
    if p.flags & !31 != 0
        || !(1.0..=512.0).contains(&p.pitch_x)
        || !(1.0..=512.0).contains(&p.pitch_y)
    {
        return -1;
    }
    match catch_unwind(|| preview(&image, p)) {
        Ok(Some(point)) => {
            // SAFETY: out is a separate writable Point supplied by the caller.
            unsafe { out.write(point) };
            1
        }
        Ok(None) => 0,
        Err(_) => -1,
    }
}

/// # Safety
/// Both image descriptors must be valid and aligned, and their pixel buffers
/// must be readable and immutable for the duration of the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_flower_changed_v1(
    before: *const Image,
    after: *const Image,
    x: i32,
    y: i32,
) -> i32 {
    if before.is_null() || after.is_null() {
        return -1;
    }
    // SAFETY: both buffers satisfy the contract above.
    let (Some(a), Some(b)) = (unsafe { (*before).view() }, unsafe { (*after).view() }) else {
        return -1;
    };
    if a.size() != b.size() {
        return -1;
    }
    catch_unwind(|| i32::from(vision::drop_visible(&a, &b, (x, y)))).unwrap_or(-1)
}

#[repr(C)]
pub struct FlowerAtlas {
    icons: *const u8,
    digits: *const u8,
    labels: *const u8,
    icons_len: u32,
    samples: u32,
}

#[repr(C)]
pub struct Stack {
    icon: i32,
    count: u32,
}

struct Reader {
    icons: petit_flower::cards::Atlas,
    digits: petit_flower::digits::Digits,
}

impl Reader {
    // SAFETY: all three input arrays must be present for their declared lengths.
    unsafe fn open(data: &FlowerAtlas) -> Option<Self> {
        let len = data.icons_len as usize;
        let samples = data.samples as usize;
        if data.icons.is_null()
            || data.digits.is_null()
            || data.labels.is_null()
            || len > isize::MAX as usize
            || samples > isize::MAX as usize / 96
        {
            return None;
        }
        // SAFETY: the ranges fit isize and are valid by the caller contract.
        let (icons, digits, labels) = unsafe {
            (
                slice::from_raw_parts(data.icons, len),
                slice::from_raw_parts(data.digits, samples * 96),
                slice::from_raw_parts(data.labels, samples),
            )
        };
        Some(Self {
            icons: petit_flower::cards::Atlas::new(icons).ok()?,
            digits: petit_flower::digits::Digits::new(digits, labels).ok()?,
        })
    }

    fn read(&self, tile: &impl Frame) -> Stack {
        Stack {
            icon: self.icons.identify(tile).map_or(-1, |index| index as i32),
            count: self.digits.count(tile).unwrap_or(0),
        }
    }
}

/// Scan the visible inventory in a 1280×720 construction frame.
/// Return the required number of stacks, or -1 for invalid arguments.
/// No writes occur if the output array is too short.
///
/// # Safety
/// Same atlas contract as [maapetit_flower_read_v1]. The input frame must
/// remain live and immutable. Provide capacity separate writable stacks.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_flower_scan_v1(
    atlas: *const FlowerAtlas,
    frame: *const Image,
    sx: f64,
    sy: f64,
    out: *mut Stack,
    capacity: u32,
) -> i32 {
    use petit_hud::inventory;
    if atlas.is_null()
        || frame.is_null()
        || (out.is_null() && capacity != 0)
        || !(0.5..=1.5).contains(&sx)
        || !(0.5..=1.5).contains(&sy)
    {
        return -1;
    }
    let result = catch_unwind(|| {
        // SAFETY: both descriptors and all backing arrays live through this call.
        let (reader, image) = unsafe { (Reader::open(&*atlas)?, (*frame).view()?) };
        if image.size() != (1280, 720) {
            return None;
        }
        let boxes = inventory::boxes(&image, sx, sy, false);
        let n = i32::try_from(boxes.len()).ok()?;
        if n > 0 && boxes.len() <= capacity as usize {
            let stacks = boxes
                .into_iter()
                .map(|b| Some(reader.read(&inventory::card(&image, b)?)))
                .collect::<Option<Vec<_>>>()?;
            // SAFETY: the separate caller output fits all n initialized stacks.
            unsafe { out.copy_from_nonoverlapping(stacks.as_ptr(), stacks.len()) }
        }
        Some(n)
    });
    result.ok().flatten().unwrap_or(-1)
}

/// Read icon and quantity together. Invalid inputs leave the output untouched.
///
/// # Safety
/// Provide an aligned atlas with icons_len icon bytes, samples * 96 glyph bytes
/// and samples label bytes. Provide count aligned Image descriptors with live
/// immutable pixels and a separate writable array of count Stacks. All input
/// storage must remain immutable for the call. No pointers are retained.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_flower_read_v1(
    atlas: *const FlowerAtlas,
    cards: *const Image,
    count: u32,
    out: *mut Stack,
) -> i32 {
    let n = count as usize;
    if atlas.is_null()
        || cards.is_null()
        || out.is_null()
        || n == 0
        || n > isize::MAX as usize / size_of::<Image>()
    {
        return -1;
    }
    let result = catch_unwind(|| {
        // SAFETY: the atlas and n readable descriptors are live by contract.
        let (reader, cards) = unsafe { (Reader::open(&*atlas)?, slice::from_raw_parts(cards, n)) };
        cards
            .iter()
            .map(|image| {
                // SAFETY: each descriptor's backing pixels outlive the whole batch.
                let tile = unsafe { image.view() }?;
                (tile.size() == (80, 80)).then(|| reader.read(&tile))
            })
            .collect::<Option<Vec<_>>>()
    });
    let Ok(Some(stacks)) = result else {
        return -1;
    };
    // SAFETY: n results fit the caller's output array and the private allocation
    // does not overlap it. No partial results are published on malformed input.
    unsafe { out.copy_from_nonoverlapping(stacks.as_ptr(), n) };
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncated_second_tile_does_not_publish_the_first_stack() {
        let icons = [0; 2 * 32 * 32 * 3];
        let digits = [0; 10 * 96];
        let labels = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9];
        let atlas = FlowerAtlas {
            icons: icons.as_ptr(),
            icons_len: icons.len() as u32,
            digits: digits.as_ptr(),
            samples: 10,
            labels: labels.as_ptr(),
        };
        let pixels = [0; 80 * 80 * 3];
        let card = Image {
            data: pixels.as_ptr(),
            len: pixels.len() as u32,
            width: 80,
            height: 80,
            stride: 240,
            format: 0,
        };
        let mut cards = [Image { ..card }, card];
        let mut out = [Stack { icon: 3, count: 1 }, Stack { icon: 4, count: 2 }];
        let read = |cards: &[Image; 2], out: &mut [Stack; 2]| {
            // SAFETY: both descriptors refer to live storage, with separate output.
            unsafe { maapetit_flower_read_v1(&atlas, cards.as_ptr(), 2, out.as_mut_ptr()) }
        };
        cards[1].len -= 1;
        assert_eq!(read(&cards, &mut out), -1);
        assert_eq!((out[0].icon, out[0].count), (3, 1));
        cards[1].len += 1;
        assert_eq!(read(&cards, &mut out), 0);
        assert_eq!((out[0].icon, out[0].count), (-1, 0));
    }

    #[test]
    fn padded_rgba_and_bgr_agree_without_reading_last_row_padding() {
        let mut rgba = vec![0u8; 100 * 420 - 20];
        let mut bgr = vec![0u8; 100 * 300];
        for y in 30..=70 {
            for x in 30..=70 {
                if x > 31 && x < 69 && y > 31 && y < 69 {
                    continue;
                }
                let i = y * 420 + x * 4;
                rgba[i..i + 4].copy_from_slice(&[109, 218, 50, 255]);
                let i = y * 300 + x * 3;
                bgr[i..i + 3].copy_from_slice(&[50, 218, 109]);
            }
        }
        let first = Image {
            data: rgba.as_ptr(),
            len: rgba.len() as u32,
            width: 100,
            height: 100,
            stride: 420,
            format: 1,
        };
        let second = Image {
            data: bgr.as_ptr(),
            len: bgr.len() as u32,
            stride: 300,
            format: 0,
            ..first
        };
        let probe = Probe {
            x: 50,
            y: 50,
            grid_x: 50,
            grid_y: 50,
            pitch_x: 40.,
            pitch_y: 40.,
            flags: 0,
        };
        let mut point = Point { x: -1, y: -1 };
        // SAFETY: all descriptors and backing arrays live through these calls.
        unsafe {
            for frame in [&first, &second] {
                assert_eq!(maapetit_flower_preview_v1(frame, &probe, &mut point), 1);
                assert_eq!((point.x, point.y), (50, 50));
            }
            assert_eq!(maapetit_flower_changed_v1(&first, &second, 50, 50), 0);
            let short = Image {
                len: first.len - 1,
                ..first
            };
            assert_eq!(maapetit_flower_preview_v1(&short, &probe, &mut point), -1);
        }
    }
}

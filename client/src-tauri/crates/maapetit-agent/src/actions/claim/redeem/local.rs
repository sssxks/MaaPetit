//! The game UID and entered code never use Maa's OCR or text-input jobs.
//! Local recognition is also independent of the current keyboard layout.
use super::super::{local_ocr::Reader, Command, Frame, Result, Screen, Session, Ui};
use image::{GrayImage, Luma};

pub(super) struct PrivateUi<'a>(pub &'a Session<'a>);

impl Ui for PrivateUi<'_> {
    type Screen<'a>
        = Frame<'a>
    where
        Self: 'a;
    fn capture(&self) -> Result<Frame<'_>> {
        Ui::capture(self.0)?.masked_uid().ok_or("无法遮挡账号信息")
    }
    fn perform(&self, command: Command, delay_ms: u64) -> Result {
        self.0.perform(command, delay_ms)
    }
}

fn crop(pixels: &[u8], [x, y, w, h]: [usize; 4]) -> GrayImage {
    GrayImage::from_fn(w as u32, h as u32, |col, row| {
        let i = ((y + row as usize) * 1280 + x + col as usize) * 3;
        let [b, g, r] = [pixels[i], pixels[i + 1], pixels[i + 2]].map(u32::from);
        Luma([((29 * b + 150 * g + 77 * r + 128) >> 8) as u8])
    })
}

fn uid(text: &str) -> Option<String> {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let upper = compact.to_ascii_uppercase();
    let digits = upper
        .strip_prefix("UID")?
        .trim_start_matches([':', '：', '.', '-', ';']);
    (digits.len() == 9 && digits.bytes().all(|b| b.is_ascii_digit()))
        .then(|| format!("CN:{digits}"))
}

pub(super) fn account(session: &Session<'_>, reader: &mut Reader) -> Result<Option<String>> {
    let frame = Ui::capture(session)?;
    for roi in [
        [1140, 700, 140, 20],
        [1140, 705, 140, 15],
        [1150, 701, 126, 19],
    ] {
        if let Some(key) = reader
            .line(&crop(frame.pixels(), roi))
            .and_then(|line| uid(&line))
        {
            return Ok(Some(key));
        }
    }
    Ok(None)
}

pub(super) fn matches(reader: &mut Reader, pixels: &[u8], code: &str) -> bool {
    // Exclude the clear button and focus border. Try both dark and bright
    // lettering and remove horizontal padding before line recognition.
    let input = crop(pixels, [462, 307, 259, 29]);
    for light in [false, true] {
        let mut left = input.width();
        let mut right = 0;
        for (x, _, pixel) in input.enumerate_pixels() {
            if (light && pixel[0] > 180) || (!light && pixel[0] < 110) {
                left = left.min(x);
                right = right.max(x + 1);
            }
        }
        if left >= right {
            continue;
        }
        let left = left.saturating_sub(3);
        let width = (right + 3).min(input.width()) - left;
        if width < code.len() as u32 * 3 {
            continue;
        }
        let mut text = image::imageops::crop_imm(&input, left, 0, width, input.height()).to_image();
        if light {
            image::imageops::invert(&mut text);
        }
        if reader.line(&text).is_some_and(|s| s.trim() == code) {
            return true;
        }
    }
    false
}

#[test]
fn never_guess_a_missing_or_truncated_account() {
    assert!(uid("UID: 123456789").is_some());
    assert!(uid("uid：123 456 789").is_some());
    for input in [
        "123456789",
        "UID: 12345678",
        "UID:1234567890",
        "UID:123?56789",
    ] {
        assert!(uid(input).is_none());
    }
}

//! The game UID and entered code never use Maa's OCR or text-input jobs.
//! Local recognition is also independent of the current keyboard layout.
use super::super::local_ocr::crop;
use super::super::{local_ocr::Reader, Command, Frame, Result, Screen, Session, Ui};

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

pub(super) fn account(session: &Session<'_>, reader: &mut Reader) -> Result<Option<String>> {
    Ok(reader.account(Ui::capture(session)?.pixels()))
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

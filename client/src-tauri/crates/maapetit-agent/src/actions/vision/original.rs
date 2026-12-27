//! Temporarily request the controller's original image for an optional photo.
//! Scale restoration is mandatory before any further input or recognition.
use super::{sys, Frame};

impl<'a> Frame<'a> {
    pub(in crate::actions) fn original(&self) -> Result<Option<Self>, &'static str> {
        let Some((controller, window)) = self.session.foreground() else {
            return Ok(None);
        };
        let Ok((width, height)) = controller.resolution() else {
            return Ok(None);
        };
        if width <= 0
            || height <= 0
            || (width as usize, height as usize) == (self.width(), self.height())
        {
            return Ok(None);
        }
        let set = |raw| {
            let mut value = u8::from(raw);
            // SAFETY: ControllerRef borrows the live callback. Like the owning
            // controller's setter, pass a synchronous, one-byte MaaBool.
            unsafe {
                sys::MaaControllerSetOption(
                    controller.raw(),
                    sys::MaaCtrlOptionEnum_MaaCtrlOption_ScreenshotUseRawSize as i32,
                    (&mut value as *mut u8).cast(),
                    1,
                ) != 0
            }
        };
        unscaled(set, || {
            self.session.capture().filter(|frame| {
                window.active()
                    && (frame.width(), frame.height()) == (width as usize, height as usize)
            })
        })
    }
}

fn unscaled<T>(
    set: impl Fn(bool) -> bool,
    capture: impl FnOnce() -> Option<T>,
) -> Result<Option<T>, &'static str> {
    if !set(true) {
        return Ok(None);
    }
    struct Restore<'a> {
        set: &'a dyn Fn(bool) -> bool,
        restored: &'a mut bool,
    }
    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            *self.restored = (self.set)(false);
        }
    }
    let mut restored = false;
    let image = {
        let _guard = Restore {
            set: &set,
            restored: &mut restored,
        };
        capture()
    };
    if !restored {
        return Err("截图后无法恢复识别用的截图缩放。");
    }
    Ok(image)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn failed_or_panicking_capture_still_restores_scale() {
        let raw = Cell::new(false);
        let set = |value| {
            raw.set(value);
            true
        };
        assert_eq!(
            unscaled(set, || {
                assert!(raw.get());
                None::<()>
            }),
            Ok(None)
        );
        assert!(!raw.get());
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = unscaled(set, || -> Option<()> { panic!() });
        }));
        assert!(!raw.get());
        assert!(unscaled(|value| value, || Some(42)).is_err());
        assert_eq!(unscaled(|_| false, || unreachable!()), Ok(None::<()>));
    }
}

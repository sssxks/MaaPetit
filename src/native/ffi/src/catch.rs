use petit_hud::CatchReader;
use std::{
    ffi::c_char,
    panic::{AssertUnwindSafe, catch_unwind},
    ptr, slice, str,
};

/// Construct the recognizer with the compiled species catalog and a caller's
/// UTF-8 OCR alphabet. Returns null on invalid input.
///
/// # Safety
/// `keys` must remain readable for `keys_len` bytes during this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_catch_builtin_v1(
    keys: *const u8,
    keys_len: u32,
) -> *mut CatchReader {
    if keys.is_null() || keys_len as usize > isize::MAX as usize {
        return ptr::null_mut();
    }
    // SAFETY: the caller supplies a readable alphabet with a bounded length.
    let keys = unsafe { slice::from_raw_parts(keys, keys_len as usize) };
    catch_unwind(|| {
        let reader = petit_game::catch_reader(str::from_utf8(keys).ok()?)?;
        Some(Box::into_raw(Box::new(reader)))
    })
    .ok()
    .flatten()
    .unwrap_or(ptr::null_mut())
}

/// Copy UTF-8 fish names and OCR keys into a new reader. Null indicates failure.
///
/// # Safety
/// Each asset must be readable for its supplied byte length during this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_catch_new_v1(
    names: *const u8,
    names_len: u32,
    keys: *const u8,
    keys_len: u32,
) -> *mut CatchReader {
    if names.is_null() || keys.is_null() || names_len.max(keys_len) as usize > isize::MAX as usize {
        return ptr::null_mut();
    }
    // SAFETY: caller supplies two readable assets with bounded lengths.
    let (names, keys) = unsafe {
        (
            slice::from_raw_parts(names, names_len as usize),
            slice::from_raw_parts(keys, keys_len as usize),
        )
    };
    catch_unwind(|| {
        let reader = CatchReader::new(str::from_utf8(names).ok()?, str::from_utf8(keys).ok()?)?;
        Some(Box::into_raw(Box::new(reader)))
    })
    .ok()
    .flatten()
    .unwrap_or(ptr::null_mut())
}

/// Return 1 and write [left, top, right, bottom] relative to this toast,
/// 0 for no crop or -1 for invalid buffers.
///
/// # Safety
/// Provide count readable ARGB pixels and four disjoint writable i32s.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_catch_bounds_v1(
    band: *const u32,
    count: u32,
    out: *mut i32,
) -> i32 {
    if band.is_null()
        || !matches!(
            count as usize,
            petit_hud::BAND_LEN | petit_hud::WIDE_BAND_LEN
        )
        || out.is_null()
    {
        return -1;
    }
    // SAFETY: caller guarantees a readable band of the checked length.
    let pixels = unsafe { slice::from_raw_parts(band, count as usize) };
    match catch_unwind(|| petit_hud::catch_bounds(pixels)) {
        Ok(Some(rect)) => {
            // SAFETY: out points to four writable coordinates.
            unsafe { out.cast::<[i32; 4]>().write(rect) };
            1
        }
        Ok(None) => 0,
        Err(_) => -1,
    }
}

/// Start a new sheet.
///
/// # Safety
/// Pass an exclusive live reader from either constructor.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_catch_reset_v1(reader: *mut CatchReader) {
    // SAFETY: exclusive access is required for the duration of this call.
    if let Some(reader) = unsafe { reader.as_mut() } {
        reader.reset();
    }
}

/// Submit one row. Width includes padding, before scaling. Return 0 to
/// continue, 1 on conflict, -2 on key mismatch or -1 on invalid input.
///
/// # Safety
/// Provide an exclusive live reader and a disjoint aligned buffer of count
/// native-endian floats. No score pointer is retained.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_catch_vote_v1(
    reader: *mut CatchReader,
    scores: *const f32,
    count: u32,
    classes: u32,
    width: u32,
) -> i32 {
    // SAFETY: caller exclusively borrows a live reader.
    let Some(reader) = (unsafe { reader.as_mut() }) else {
        return -1;
    };
    if classes as usize != reader.classes() {
        return -2;
    }
    if scores.is_null()
        || !scores.is_aligned()
        || count as usize > isize::MAX as usize / size_of::<f32>()
        || !count.is_multiple_of(classes)
        || !(1..=petit_hud::TOAST_WIDTH).contains(&(width as usize))
    {
        return -1;
    }
    // SAFETY: checked alignment and size, caller guarantees readable storage.
    let scores = unsafe { slice::from_raw_parts(scores, count as usize) };
    catch_unwind(AssertUnwindSafe(|| {
        i32::from(reader.vote(scores, width as usize))
    }))
    .unwrap_or(-1)
}

/// Borrow the confirmed UTF-8 name or null. Copy before freeing the reader.
///
/// # Safety
/// Pass a live reader with no concurrent mutation.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_catch_result_v1(reader: *const CatchReader) -> *const c_char {
    // SAFETY: caller keeps the reader alive and immutable during this call.
    unsafe { reader.as_ref() }
        .and_then(CatchReader::result)
        .map_or(ptr::null(), |name| name.as_ptr())
}

/// Borrow an unopposed three-frame result, or null to continue sampling.
///
/// # Safety
/// Pass a live reader with no concurrent mutation. Copy the name before freeing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_catch_settled_v1(reader: *const CatchReader) -> *const c_char {
    // SAFETY: caller keeps the reader alive and immutable during this call.
    unsafe { reader.as_ref() }
        .and_then(CatchReader::settled)
        .map_or(ptr::null(), |name| name.as_ptr())
}

/// # Safety
/// Pass null or transfer sole ownership of a live reader exactly once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn maapetit_catch_free_v1(reader: *mut CatchReader) {
    if !reader.is_null() {
        // SAFETY: caller transfers the unique allocation from new.
        drop(unsafe { Box::from_raw(reader) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CStr;

    #[test]
    fn embedded_catalog_votes_for_canonical_names_and_preserves_abstentions() {
        let alphabet = "紅\n鮭";
        let scores = [0., 1., 0., 0., 0., 0., 1., 0.];
        // SAFETY: the alphabet and score buffers are valid for each call.
        // The name is borrowed only before the next mutation.
        unsafe {
            let reader = maapetit_catch_builtin_v1(alphabet.as_ptr(), alphabet.len() as u32);
            assert!(!reader.is_null());
            let vote = || maapetit_catch_vote_v1(reader, scores.as_ptr(), 8, 4, 42);
            assert_eq!(vote(), 0);
            assert!(maapetit_catch_result_v1(reader).is_null());
            assert_eq!(vote(), 0);
            let result = maapetit_catch_result_v1(reader);
            assert!(!result.is_null());
            assert_eq!(CStr::from_ptr(result).to_str().unwrap(), "红鲑");
            maapetit_catch_reset_v1(reader);
            assert!(maapetit_catch_result_v1(reader).is_null());
            maapetit_catch_free_v1(reader);
        }
    }

    #[test]
    fn malformed_frames_do_not_vote_and_names_outlive_assets() {
        let scores = [0., 1., 0., 0., 0., 0., 1., 0.];
        // SAFETY: arrays live through each call and the handle is freed once.
        unsafe {
            let reader = {
                let names = "紅魚".to_owned();
                let keys = "红\n鱼".to_owned();
                maapetit_catch_new_v1(
                    names.as_ptr(),
                    names.len() as u32,
                    keys.as_ptr(),
                    keys.len() as u32,
                )
            };
            assert!(!reader.is_null());
            let vote = |n, classes| maapetit_catch_vote_v1(reader, scores.as_ptr(), n, classes, 42);
            assert_eq!(vote(8, 3), -2);
            assert_eq!(vote(7, 4), -1);
            assert_eq!(vote(8, 4), 0);
            assert!(maapetit_catch_result_v1(reader).is_null());
            assert_eq!(vote(8, 4), 0);
            let name = maapetit_catch_result_v1(reader);
            assert!(!name.is_null());
            assert_eq!(CStr::from_ptr(name).to_bytes(), "紅魚".as_bytes());
            maapetit_catch_reset_v1(reader);
            assert!(maapetit_catch_result_v1(reader).is_null());
            maapetit_catch_free_v1(reader);
        }
    }
}

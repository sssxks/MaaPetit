#![no_std]

#[path = "../../../../src/native/infer/src/kernels/lookup/arm.rs"]
mod arm;

/// # Safety
/// The ORT caller supplies a readable 256-byte table, readable input and
/// exclusive output for this chunk. Output must not overlap either input.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn petit_lookup(src: *const u8, table: *const u8, dst: *mut u8, len: usize) {
    // SAFETY: the C adapter validates the table and chunk bounds. Advanced
    // SIMD is part of the Android arm64-v8a ABI.
    unsafe {
        arm::translate(src, &*table.cast(), dst, len);
    }
}

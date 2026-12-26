#![no_std]

use core::arch::aarch64::*;

/// Apply an arbitrary byte mapping to one disjoint ORT worker chunk.
///
/// # Safety
/// The caller supplies a readable 256-byte table, a readable input and
/// an exclusive output of `len` bytes. Output must not overlap either input.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn petit_lookup(src: *const u8, table: *const u8, dst: *mut u8, len: usize) {
    // SAFETY: The ORT shim validates the table length and bounds each chunk.
    let (input, table, output) = unsafe {
        (
            core::slice::from_raw_parts(src, len),
            &*table.cast::<[u8; 256]>(),
            core::slice::from_raw_parts_mut(dst, len),
        )
    };
    let (blocks, tail) = input.as_chunks::<16>();
    let (out, remainder) = output.as_chunks_mut::<16>();
    // SAFETY: Each load fits its 64-byte table quarter or 16-byte block.
    // Advanced SIMD is part of Android's arm64-v8a ABI.
    unsafe {
        let a = vld1q_u8_x4(table.as_ptr());
        let b = vld1q_u8_x4(table.as_ptr().add(64));
        let c = vld1q_u8_x4(table.as_ptr().add(128));
        let d = vld1q_u8_x4(table.as_ptr().add(192));
        for (src, dst) in blocks.iter().zip(out) {
            let x = vld1q_u8(src.as_ptr());
            let mut y = vqtbl4q_u8(a, x);
            // Subtraction wraps earlier indices out of range, so TBX keeps y.
            y = vqtbx4q_u8(y, b, vsubq_u8(x, vdupq_n_u8(64)));
            y = vqtbx4q_u8(y, c, vsubq_u8(x, vdupq_n_u8(128)));
            y = vqtbx4q_u8(y, d, vsubq_u8(x, vdupq_n_u8(192)));
            vst1q_u8(dst.as_mut_ptr(), y);
        }
    }
    for (&byte, dst) in tail.iter().zip(remainder) {
        *dst = table[byte as usize];
    }
}

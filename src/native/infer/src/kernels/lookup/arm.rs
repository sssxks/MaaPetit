use core::arch::aarch64::*;

/// # Safety
/// Input and output must be valid for len bytes and disjoint or identical.
/// The 256-byte table must not overlap the output. Requires NEON.
#[target_feature(enable = "neon")]
pub unsafe fn translate(src: *const u8, table: &[u8; 256], dst: *mut u8, len: usize) {
    // SAFETY: loads stay in their table quarter or complete block. Each
    // input block is read in full before its corresponding output is written.
    unsafe {
        let a = vld1q_u8_x4(table.as_ptr());
        let b = vld1q_u8_x4(table.as_ptr().add(64));
        let c = vld1q_u8_x4(table.as_ptr().add(128));
        let d = vld1q_u8_x4(table.as_ptr().add(192));
        let mut i = 0;
        while len - i >= 16 {
            let x = vld1q_u8(src.add(i));
            let mut y = vqtbl4q_u8(a, x);
            // Subtraction wraps earlier indices out of range, so TBX keeps y.
            y = vqtbx4q_u8(y, b, vsubq_u8(x, vdupq_n_u8(64)));
            y = vqtbx4q_u8(y, c, vsubq_u8(x, vdupq_n_u8(128)));
            y = vqtbx4q_u8(y, d, vsubq_u8(x, vdupq_n_u8(192)));
            vst1q_u8(dst.add(i), y);
            i += 16;
        }
        for j in i..len {
            *dst.add(j) = table[*src.add(j) as usize];
        }
    }
}

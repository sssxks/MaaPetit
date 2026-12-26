#[cfg(target_arch = "aarch64")]
mod arm;
#[cfg(target_arch = "x86_64")]
mod x86;

type Translate = unsafe fn(*const u8, &[u8; 256], *mut u8, usize);

fn detect() -> Option<Translate> {
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        return Some(arm::translate);
    }
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("avx512vbmi") && is_x86_feature_detected!("avx512bw") {
        return Some(x86::translate);
    }
    None
}

pub(crate) fn lookup(x: &[u8], table: &[u8], dst: &mut [u8]) {
    if let Some(map) = detect() {
        assert_eq!(x.len(), dst.len());
        // SAFETY: safe borrows rule out aliasing the destination. The
        // compiled graph guarantees one entry per possible byte value.
        unsafe {
            map(
                x.as_ptr(),
                table.try_into().unwrap(),
                dst.as_mut_ptr(),
                x.len(),
            );
        }
    } else {
        for (&v, out) in x.iter().zip(dst) {
            *out = table[v as usize];
        }
    }
}

pub(super) fn activate(data: &mut [u8], table: &[u8]) {
    if let Some(map) = detect() {
        let p = data.as_mut_ptr();
        // SAFETY: identical src and dst are explicitly supported.
        unsafe {
            map(p, table.try_into().unwrap(), p, data.len());
        }
    } else {
        for v in data {
            *v = table[*v as usize];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_indices_and_unaligned_tails() {
        let table: Vec<u8> = (0..256).map(|i| (i * 71) as u8).collect();
        let bytes: Vec<u8> = (0..330).map(|i| i as u8).collect();
        for n in 256..=321 {
            let src = &bytes[1..n];
            let expected: Vec<_> = src.iter().map(|&i| table[i as usize]).collect();
            let mut out = vec![17; bytes.len()];
            lookup(src, &table, &mut out[1..n]);
            assert_eq!(&out[1..n], expected);
            assert_eq!(out[n], 17);
            let mut inplace = src.to_vec();
            activate(&mut inplace, &table);
            assert_eq!(inplace, expected);
        }
    }
}

//! GameAudio runs in a separate app_process for each recording. The recorder
//! reads and processes its 20 ms blocks in order on one thread.
use jni::{
    JNIEnv,
    objects::{JByteArray, JClass},
    sys::{jint, jlong},
};
use petit_audio::CoastalKnocks;
use std::cell::RefCell;

thread_local! {
    static KNOCKS: RefCell<CoastalKnocks> = RefCell::default();
}

/// Absolute frame index or -1 for no contact. The detector's refractory
/// period exceeds the block length, so at most one event can be emitted.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_maapetit_agent_GameAudio_analyze(
    env: JNIEnv,
    _class: JClass,
    pcm: JByteArray,
    bytes: jint,
) -> jlong {
    let mut block = [0_i8; 3840];
    if !(4..=3840).contains(&bytes) || bytes % 4 != 0 {
        return -2;
    }
    let block = &mut block[..bytes as usize];
    if env.get_byte_array_region(pcm, 0, block).is_err() {
        return -2;
    }
    let mono = block.as_chunks::<4>().0.iter().map(|frame| {
        let [a, b, c, d] = frame.map(|v| v as u8);
        let left = i16::from_le_bytes([a, b]);
        let right = i16::from_le_bytes([c, d]);
        (f32::from(left) + f32::from(right)) / 65536.
    });
    let mut hit = -1;
    KNOCKS.with_borrow_mut(|detector| detector.feed(mono, |at| hit = at as i64));
    hit
}

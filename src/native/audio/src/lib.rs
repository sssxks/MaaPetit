mod coastal;
mod contact;
mod decode;
mod knock;
mod resample;
mod timeline;
mod timer;

pub use coastal::CoastalKnocks;
pub use contact::{Contact, KnockStream};
pub use decode::SampleFormat;
pub use knock::KnockDetector;
pub use resample::{Resampler, SAMPLE_RATE};
pub use timeline::{AudioBlock, BLOCK_SAMPLES, Timeline};
pub use timer::KnockTimer;

#[cfg(windows)]
mod wasapi;
#[cfg(windows)]
pub use wasapi::{AudioApartment, Loopback, MixFormat, Packet, window_process_id};

//! Android reports non-overlapping clocks inside the evidence reader.
//! Sampling includes the game's animation delay and frame collection.
use super::{Cast, field, stats};
use anyhow::{Result, ensure};
use serde_json::{Value, json};

pub(super) struct Sampling {
    pub sample_us: u64,
    save_us: u64,
    reader_us: u64,
    ocr_us: u64,
    rows: u64,
}

impl Sampling {
    pub fn parse(line: &str) -> Result<Self> {
        let value = |key| -> Result<u64> { Ok(field(line, key)?.parse()?) };
        let measurement = Self {
            sample_us: value("sampleUs=")?,
            save_us: value("saveUs=")?,
            reader_us: value("readerUs=")?,
            ocr_us: value("ocrUs=")?,
            rows: value("rows=")?,
        };
        ensure!(measurement.rows > 0, "empty catch sheet");
        Ok(measurement)
    }

    pub fn profile(casts: &[Cast]) -> Value {
        let samples = || casts.iter().filter_map(|cast| cast.sampling.as_ref());
        json!({
            "rows": stats(samples().map(|s| s.rows)),
            "sampling_us": stats(samples().map(|s| s.sample_us)),
            "save_us": stats(samples().map(|s| s.save_us)),
            "reader_us": stats(samples().map(|s| s.reader_us)),
            "ocr_us": stats(samples().map(|s| s.ocr_us)),
        })
    }
}

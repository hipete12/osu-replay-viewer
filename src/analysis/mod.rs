//! Replay analysis: judgement simulation and statistics.

pub mod judge;
pub mod offset;
pub mod stats;
pub mod synth;
pub mod technique;

pub use stats::{Analysis, analyse};

/// `m:ss.mmm` (negative times get a leading minus).
pub fn fmt_time(ms: f64) -> String {
    let neg = ms < 0.0;
    let ms = ms.abs();
    let total = (ms / 1000.0) as i64;
    format!("{}{}:{:02}.{:03}", if neg { "-" } else { "" }, total / 60, total % 60, (ms % 1000.0) as i64)
}

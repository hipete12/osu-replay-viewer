//! Replay analysis: judgement simulation, statistics and insights.

pub mod insights;
pub mod judge;
pub mod stats;
pub mod synth;

pub use stats::{Analysis, analyse};

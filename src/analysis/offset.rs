//! Combined mean hit error across several replays (for offset calibration).

/// One replay's timing: hit count, mean and standard deviation of hit errors, in real-time ms.
#[derive(Clone, Copy, Debug)]
pub struct ReplayTiming {
    pub hits: usize,
    pub mean: f64,
    pub stddev: f64,
}

impl ReplayTiming {
    /// From map-time statistics; rate mods (DT/HT) are converted to real time, the unit offsets use.
    pub fn from_map_time(hits: usize, mean: f64, stddev: f64, rate: f64) -> Self {
        let rate = if rate > 0.0 { rate } else { 1.0 };
        ReplayTiming { hits, mean: mean / rate, stddev: stddev / rate }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OffsetEstimate {
    /// Hit-weighted mean error (ms; negative = early).
    pub mean: f64,
    /// Half-width of the 95% confidence interval (ms).
    pub ci95: f64,
    pub hits: usize,
    pub replays: usize,
}

/// Hit-weighted mean error with a 95% interval.
///
/// Hits within one play aren't independent (timing drifts with the session), so with several replays the
/// interval comes from the spread of the per-replay means. It never claims more precision than the hit
/// count alone would allow, and with a single replay it falls back to that.
pub fn combine(replays: &[ReplayTiming]) -> Option<OffsetEstimate> {
    let used: Vec<&ReplayTiming> = replays.iter().filter(|r| r.hits > 0 && r.mean.is_finite()).collect();
    let n: usize = used.iter().map(|r| r.hits).sum();
    if n == 0 {
        return None;
    }
    let nf = n as f64;
    let mean = used.iter().map(|r| r.hits as f64 * r.mean).sum::<f64>() / nf;
    // Pooled hit-level variance (within + between replays).
    let pooled = if n > 1 {
        used.iter().map(|r| (r.hits as f64 - 1.0).max(0.0) * r.stddev * r.stddev + r.hits as f64 * (r.mean - mean).powi(2)).sum::<f64>() / (nf - 1.0)
    } else {
        0.0
    };
    let se_hits = (pooled / nf).sqrt();
    let k = used.len();
    let se_replays = if k >= 2 {
        // Standard error of a weighted mean from the between-replay scatter.
        let w2: f64 = used.iter().map(|r| (r.hits as f64 / nf).powi(2)).sum();
        let var = used.iter().map(|r| r.hits as f64 * (r.mean - mean).powi(2)).sum::<f64>() / nf * k as f64 / (k as f64 - 1.0);
        (var * w2).sqrt()
    } else {
        0.0
    };
    Some(OffsetEstimate { mean, ci95: 1.96 * se_hits.max(se_replays), hits: n, replays: k })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_replay_uses_hit_spread() {
        let e = combine(&[ReplayTiming { hits: 400, mean: -5.0, stddev: 20.0 }]).unwrap();
        assert!((e.mean + 5.0).abs() < 1e-9);
        // 1.96 × 20 / sqrt(400) (plus the n−1 correction).
        assert!((e.ci95 - 1.96 * 1.0).abs() < 0.01, "{}", e.ci95);
        assert_eq!((e.hits, e.replays), (400, 1));
    }

    #[test]
    fn weighted_mean_and_between_replay_spread() {
        let rs = [ReplayTiming { hits: 300, mean: -2.0, stddev: 15.0 }, ReplayTiming { hits: 100, mean: -10.0, stddev: 15.0 }];
        let e = combine(&rs).unwrap();
        assert!((e.mean + 4.0).abs() < 1e-9);
        // Two replays 8 ms apart: far less certain than 400 independent hits would suggest.
        assert!(e.ci95 > 1.96 * 15.0 / 20.0, "{}", e.ci95);
    }

    #[test]
    fn rate_mods_convert_to_real_time() {
        let r = ReplayTiming::from_map_time(10, -15.0, 30.0, 1.5);
        assert!((r.mean + 10.0).abs() < 1e-9 && (r.stddev - 20.0).abs() < 1e-9);
        assert!(combine(&[]).is_none());
    }
}

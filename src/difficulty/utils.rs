//! Port of lazer's `DiffUtils` (osu.Game/Rulesets/Difficulty/Utils).

pub fn logistic(x: f64, midpoint_offset: f64, multiplier: f64, max_value: f64) -> f64 {
    max_value / (1.0 + (multiplier * (midpoint_offset - x)).exp())
}

pub fn logistic_exp(exponent: f64) -> f64 {
    1.0 / (1.0 + exponent.exp())
}

pub fn norm(p: f64, values: &[f64]) -> f64 {
    values.iter().map(|x| x.powf(p)).sum::<f64>().powf(1.0 / p)
}

pub fn smoothstep(x: f64, start: f64, end: f64) -> f64 {
    let x = ((x - start) / (end - start)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

pub fn smootherstep(x: f64, start: f64, end: f64) -> f64 {
    let x = ((x - start) / (end - start)).clamp(0.0, 1.0);
    x * x * x * (x * (6.0 * x - 15.0) + 10.0)
}

pub fn smoothstep_bell_curve(x: f64, mean: f64, width: f64) -> f64 {
    let x = x - mean;
    let x = if x > 0.0 { width - x } else { width + x };
    smoothstep(x, 0.0, width)
}

pub fn reverse_lerp(x: f64, start: f64, end: f64) -> f64 {
    ((x - start) / (end - start)).clamp(0.0, 1.0)
}

pub fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

pub fn bpm_to_ms(bpm: f64, delimiter: f64) -> f64 {
    60000.0 / delimiter / bpm
}

pub fn ms_to_bpm(ms: f64, delimiter: f64) -> f64 {
    60000.0 / (ms * delimiter)
}

pub fn bell_curve(x: f64, mean: f64, width: f64, multiplier: f64) -> f64 {
    multiplier * (std::f64::consts::E * -((x - mean).powi(2) / width.powi(2))).exp()
}

/// Abramowitz and Stegun 7.1.26, as in lazer.
pub fn erf(x: f64) -> f64 {
    if x == 0.0 {
        return 0.0;
    }
    if x.is_infinite() {
        return x.signum();
    }
    if x.is_nan() {
        return f64::NAN;
    }
    let t = 1.0 / (1.0 + 0.3275911 * x.abs());
    let tau = t * (0.254829592 + t * (-0.284496736 + t * (1.421413741 + t * (-1.453152027 + t * 1.061405429))));
    let erf = 1.0 - tau * (-x * x).exp();
    if x >= 0.0 { erf } else { -erf }
}

pub fn erfc(x: f64) -> f64 {
    1.0 - erf(x)
}

pub fn erf_inv(x: f64) -> f64 {
    if x <= -1.0 {
        return f64::NEG_INFINITY;
    }
    if x >= 1.0 {
        return f64::INFINITY;
    }
    if x == 0.0 {
        return 0.0;
    }
    const A: f64 = 0.147;
    let sgn = x.signum();
    let x = x.abs();
    let ln = (1.0 - x * x).ln();
    let t1 = 2.0 / (std::f64::consts::PI * A) + ln / 2.0;
    let t2 = ln / A;
    let base = (t1 * t1 - t2).sqrt() - t1;
    let c = if x >= 0.85 { ((x - 0.85) / 0.293).powi(8) } else { 0.0 };
    sgn * (base.sqrt() + c)
}

pub fn erfc_inv(x: f64) -> f64 {
    erf_inv(1.0 - x)
}

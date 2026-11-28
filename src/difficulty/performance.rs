//! Port of lazer's `OsuPerformanceCalculator`.
//!
//! Not ported: the legacy-score miss estimate (`OsuLegacyScoreMissCalculator`), used for scores set on
//! osu!stable; those fall back to the combo-based estimate, so stable plays with combo breaks can differ
//! slightly from the website. Blinds, Traceable, No Fail and Spun Out adjustments are included.

use super::skills::{Flashlight, harmonic_to_performance};
use super::utils::*;
use super::{DifficultyAttributes, PERFORMANCE_BASE_MULTIPLIER, PERFORMANCE_NORM_EXPONENT, aim_to_performance, sum_cognition};
use crate::osu::beatmap::{AppliedDifficulty, difficulty_range};
use crate::osu::mods::{LegacyMods, ModSet};

/// What pp needs to know about a play.
#[derive(Clone, Debug)]
pub struct ScoreState {
    pub n300: u32,
    pub n100: u32,
    pub n50: u32,
    pub miss: u32,
    pub max_combo: u32,
    /// 0..1, lazer's accuracy (includes ticks and slider ends without Classic).
    pub accuracy: f64,
    /// `SliderTailHit` count; `None` = unknown (assumed all hit).
    pub slider_tail_hits: Option<u32>,
    pub large_tick_misses: u32,
    /// Classic mod's NoSliderHeadAccuracy, or a stable score.
    pub classic_slider_accuracy: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Performance {
    pub total: f64,
    pub aim: f64,
    pub speed: f64,
    pub accuracy: f64,
    pub reading: f64,
    pub flashlight: f64,
    pub effective_miss_count: f64,
    pub speed_deviation: Option<f64>,
}

struct Ctx<'a> {
    a: &'a DifficultyAttributes,
    s: &'a ScoreState,
    mods: &'a ModSet,
    score_max_combo: f64,
    accuracy: f64,
    count_slider_ends_dropped: f64,
    effective_miss_count: f64,
    great_window: f64,
    ok_window: f64,
    meh_window: f64,
    od: f64,
    ar: f64,
    hp: f64,
    aim_slider_breaks: f64,
    speed_slider_breaks: f64,
    speed_deviation: Option<f64>,
}

impl Ctx<'_> {
    fn total_hits(&self) -> f64 {
        (self.s.n300 + self.s.n100 + self.s.n50 + self.s.miss) as f64
    }
    fn total_successful_hits(&self) -> f64 {
        (self.s.n300 + self.s.n100 + self.s.n50) as f64
    }
    fn total_imperfect_hits(&self) -> f64 {
        (self.s.n100 + self.s.n50 + self.s.miss) as f64
    }
    fn has(&self, acronym: &str) -> bool {
        self.mods.acronyms.iter().any(|m| m.eq_ignore_ascii_case(acronym))
    }
    fn miss_penalty(miss_count: f64, difficult_strain_count: f64) -> f64 {
        0.93 / (miss_count / (4.0 * difficult_strain_count.max(1.0).ln()) + 1.0)
    }
}

pub fn calculate(a: &DifficultyAttributes, s: &ScoreState, mods: &ModSet, difficulty: &AppliedDifficulty) -> Performance {
    let clock_rate = mods.rate;
    // `OsuHitWindows` half-widths, rate-adjusted.
    let great_window = difficulty.window_300 / clock_rate;
    let preempt = difficulty_range(difficulty.ar as f64, 1800.0, 1200.0, 450.0) / clock_rate;
    let ar = if preempt > 1200.0 { 5.0 - (preempt - 1200.0) / 120.0 } else { 5.0 + (1200.0 - preempt) / 150.0 };
    let mut c = Ctx {
        a,
        s,
        mods,
        score_max_combo: s.max_combo.min(a.max_combo) as f64,
        accuracy: s.accuracy.clamp(0.0, 1.0),
        count_slider_ends_dropped: a.slider_count as f64 - s.slider_tail_hits.unwrap_or(a.slider_count) as f64,
        effective_miss_count: s.miss as f64,
        great_window,
        ok_window: difficulty.window_100 / clock_rate,
        meh_window: difficulty.window_50 / clock_rate,
        od: (79.5 - great_window) / 6.0,
        ar,
        hp: difficulty.hp as f64,
        aim_slider_breaks: 0.0,
        speed_slider_breaks: 0.0,
        speed_deviation: None,
    };

    let combo_based = combo_based_miss_count(&c);
    c.effective_miss_count = combo_based.max(s.miss as f64).min(c.total_hits()).max(0.0);
    if c.effective_miss_count > 0.0 {
        c.aim_slider_breaks = estimated_slider_breaks(&c, a.aim_top_weighted_slider_factor);
        c.speed_slider_breaks = estimated_slider_breaks(&c, a.speed_top_weighted_slider_factor);
    }

    let mut multiplier = PERFORMANCE_BASE_MULTIPLIER;
    if mods.legacy.has(LegacyMods::NO_FAIL) || c.has("NF") {
        multiplier *= (1.0 - 0.02 * c.effective_miss_count).max(0.90);
    }
    if (mods.legacy.has(LegacyMods::SPUN_OUT) || c.has("SO")) && c.total_hits() > 0.0 {
        multiplier *= 1.0 - (a.spinner_count as f64 / c.total_hits()).powf(0.85);
    }
    if mods.relax {
        let ok_multiplier = 0.75 * (if c.od > 0.0 { 1.0 - c.od / 13.33 } else { 1.0 }).max(0.0);
        let meh_multiplier = (if c.od > 0.0 { 1.0 - (c.od / 13.33).powi(5) } else { 1.0 }).max(0.0);
        c.effective_miss_count = (c.effective_miss_count + s.n100 as f64 * ok_multiplier + s.n50 as f64 * meh_multiplier).min(c.total_hits());
    }

    c.speed_deviation = speed_deviation(&c);
    let aim = aim_value(&c);
    let speed = speed_value(&c);
    let accuracy = accuracy_value(&c);
    let reading = reading_value(&c);
    let flashlight = flashlight_value(&c);
    let cognition = sum_cognition(reading, flashlight);
    let total = norm(PERFORMANCE_NORM_EXPONENT, &[aim, speed, accuracy, cognition]) * multiplier;
    Performance { total, aim, speed, accuracy, reading, flashlight, effective_miss_count: c.effective_miss_count, speed_deviation: c.speed_deviation }
}

fn aim_value(c: &Ctx) -> f64 {
    if c.mods.autopilot {
        return 0.0;
    }
    let a = c.a;
    let mut aim_difficulty = a.aim;
    if a.slider_count > 0 && a.aim_difficult_slider_count > 0.0 {
        let improperly_followed = if c.s.classic_slider_accuracy {
            let maximum_possible_dropped = c.total_imperfect_hits();
            maximum_possible_dropped.min(a.max_combo as f64 - c.score_max_combo).clamp(0.0, a.aim_difficult_slider_count)
        } else {
            (c.count_slider_ends_dropped + c.s.large_tick_misses as f64).clamp(0.0, a.aim_difficult_slider_count)
        };
        let slider_nerf = (1.0 - a.slider_factor) * (1.0 - improperly_followed / a.aim_difficult_slider_count).powi(3) + a.slider_factor;
        aim_difficulty *= slider_nerf;
    }
    let mut v = aim_to_performance(aim_difficulty);
    let th = c.total_hits();
    v *= 0.95 + 0.35 * (th / 2000.0).min(1.0) + if th > 2000.0 { (th / 2000.0).log10() * 0.5 } else { 0.0 };
    if c.effective_miss_count > 0.0 {
        let relevant = (c.effective_miss_count + c.aim_slider_breaks).min(c.total_imperfect_hits() + c.s.large_tick_misses as f64);
        v *= Ctx::miss_penalty(relevant, a.aim_difficult_strain_count);
    }
    if c.has("BL") {
        v *= 1.3 + (th * (0.0016 / (1.0 + 2.0 * c.effective_miss_count)) * c.accuracy.powi(16)) * (1.0 - 0.003 * c.hp * c.hp);
    } else if c.has("TC") {
        v *= 1.0 + traceable_bonus(c, a.slider_factor);
    }
    v * c.accuracy
}

fn speed_value(c: &Ctx) -> f64 {
    let Some(deviation) = c.speed_deviation else { return 0.0 };
    if c.mods.relax {
        return 0.0;
    }
    let a = c.a;
    let mut v = harmonic_to_performance(a.speed);
    if c.effective_miss_count > 0.0 {
        let relevant = (c.effective_miss_count + c.speed_slider_breaks).min(c.total_imperfect_hits() + c.s.large_tick_misses as f64);
        v *= Ctx::miss_penalty(relevant, a.speed_difficult_strain_count);
    }
    if c.has("BL") {
        v *= 1.12;
    }
    v *= speed_high_deviation_nerf(c, deviation);
    let effective_hit_window = 20.0 * (4.0 / a.speed).powf(0.35);
    let effective_accuracy = erf(effective_hit_window / deviation);
    v * effective_accuracy.powi(2)
}

fn accuracy_value(c: &Ctx) -> f64 {
    if c.mods.relax {
        return 0.0;
    }
    let a = c.a;
    let mut amount = a.hit_circle_count as f64;
    if !c.s.classic_slider_accuracy || c.mods.legacy.has(LegacyMods::SCORE_V2) {
        amount += a.slider_count as f64;
    }
    let mut better = if amount > 0.0 {
        ((c.s.n300 as f64 - (c.total_hits() - amount).max(0.0)) * 6.0 + c.s.n100 as f64 * 2.0 + c.s.n50 as f64) / (amount * 6.0)
    } else {
        0.0
    };
    if better < 0.0 {
        better = 0.0;
    }
    let mut v = 1.52163f64.powf(c.od) * better.powi(24) * 2.83;
    v *= if amount < 1000.0 { (amount / 1000.0).powf(0.3) } else { (amount / 1000.0).powf(0.1) };
    if c.has("BL") {
        v *= 1.14;
    } else if c.has("TC") {
        v *= 1.0 + 0.08 * reverse_lerp(c.ar, 11.5, 10.0);
    }
    v
}

fn flashlight_value(c: &Ctx) -> f64 {
    let Some(fl) = c.a.flashlight.filter(|_| c.mods.flashlight) else { return 0.0 };
    let mut v = Flashlight::to_performance(fl);
    if c.effective_miss_count > 0.0 {
        v *= 0.97 * (1.0 - (c.effective_miss_count / c.total_hits()).powf(0.775)).powf(c.effective_miss_count.powf(0.875));
    }
    if c.a.max_combo > 0 {
        v *= (c.score_max_combo.powf(0.8) / (c.a.max_combo as f64).powf(0.8)).min(1.0);
    }
    v * (0.5 + c.accuracy / 2.0)
}

fn reading_value(c: &Ctx) -> f64 {
    let mut v = harmonic_to_performance(c.a.reading);
    if c.effective_miss_count > 0.0 {
        v *= Ctx::miss_penalty(c.effective_miss_count + c.aim_slider_breaks, c.a.reading_difficult_note_count);
    }
    v * c.accuracy.powi(3)
}

fn combo_based_miss_count(c: &Ctx) -> f64 {
    let a = c.a;
    let count_miss = c.s.miss as f64;
    if a.slider_count == 0 {
        return count_miss;
    }
    let mut miss_count = count_miss;
    if c.s.classic_slider_accuracy {
        let likely_missed_sliderend_portion = 0.04 + 0.06 * a.aim_top_weighted_slider_factor.min(1.0).powi(2);
        let full_combo_threshold = a.max_combo as f64 - (4.0 + likely_missed_sliderend_portion * a.slider_count as f64).min(a.slider_count as f64);
        if c.score_max_combo < full_combo_threshold {
            miss_count = full_combo_threshold / c.score_max_combo.max(1.0);
        }
        miss_count = miss_count.min(c.total_imperfect_hits());
        // Integer division in lazer.
        let max_possible_slider_breaks = (a.slider_count as i64).min((a.max_combo as i64 - c.score_max_combo as i64) / 2) as f64;
        if miss_count - count_miss > max_possible_slider_breaks {
            miss_count = count_miss + max_possible_slider_breaks;
        }
    } else {
        let full_combo_threshold = a.max_combo as f64 - c.count_slider_ends_dropped;
        if c.score_max_combo < full_combo_threshold {
            miss_count = full_combo_threshold / c.score_max_combo.max(1.0);
        }
        miss_count = miss_count.min(c.s.large_tick_misses as f64 + count_miss);
    }
    miss_count
}

fn estimated_slider_breaks(c: &Ctx, top_weighted_slider_factor: f64) -> f64 {
    let non_miss_mistakes = (c.s.n100 + c.s.n50) as f64;
    if !c.s.classic_slider_accuracy || non_miss_mistakes == 0.0 {
        return 0.0;
    }
    let missed_combo_percent = 1.0 - c.score_max_combo / c.a.max_combo as f64;
    let mut breaks = non_miss_mistakes.min(c.effective_miss_count * top_weighted_slider_factor);
    let adjustment = (non_miss_mistakes - breaks + 4.5) / (non_miss_mistakes + 4.0);
    breaks *= smoothstep(c.effective_miss_count, 1.0, 2.0);
    breaks * adjustment * logistic(missed_combo_percent, 0.33, 15.0, 1.0)
}

fn speed_deviation(c: &Ctx) -> Option<f64> {
    if c.total_successful_hits() == 0.0 {
        return None;
    }
    let mut speed_note_count = c.a.speed_note_count;
    speed_note_count += (c.total_hits() - c.a.speed_note_count) * 0.1;
    let miss = (c.s.miss as f64).min(speed_note_count);
    let meh = (c.s.n50 as f64).min(speed_note_count - miss);
    let ok = (c.s.n100 as f64).min(speed_note_count - miss - meh);
    let great = (speed_note_count - miss - meh - ok).max(0.0);
    deviation(c, great, ok, meh)
}

fn deviation(c: &Ctx, great: f64, ok: f64, meh: f64) -> Option<f64> {
    if great + ok + meh <= 0.0 {
        return None;
    }
    let n = (great + ok).max(1.0);
    let p = great / n;
    const Z: f64 = 2.32634787404;
    let p_lower = p.min((n * p + Z * Z / 2.0) / (n + Z * Z) - Z / (n + Z * Z) * (n * p * (1.0 - p) + Z * Z / 4.0).sqrt());
    let mut dev;
    if p_lower > 0.01 {
        dev = c.great_window / (std::f64::consts::SQRT_2 * erf_inv(p_lower));
        let tail = (2.0 / std::f64::consts::PI).sqrt() * c.ok_window * (-0.5 * (c.ok_window / dev).powi(2)).exp() / (dev * erf(c.ok_window / (std::f64::consts::SQRT_2 * dev)));
        dev *= (1.0 - tail).sqrt();
    } else {
        dev = c.ok_window / 3f64.sqrt();
    }
    let meh_variance = (c.meh_window * c.meh_window + c.ok_window * c.meh_window + c.ok_window * c.ok_window) / 3.0;
    Some((((great + ok) * dev.powi(2) + meh * meh_variance) / (great + ok + meh)).sqrt())
}

fn speed_high_deviation_nerf(c: &Ctx, deviation: f64) -> f64 {
    let speed_value = harmonic_to_performance(c.a.speed);
    let cutoff = 100.0 + 220.0 * (22.0 / deviation).powf(6.5);
    if speed_value <= cutoff {
        return 1.0;
    }
    const SCALE: f64 = 50.0;
    let mut adjusted = SCALE * (((speed_value - cutoff) / SCALE + 1.0).ln() + cutoff / SCALE);
    let t = 1.0 - reverse_lerp(deviation, 22.0, 27.0);
    adjusted = lerp(adjusted, speed_value, t);
    adjusted / speed_value
}

fn traceable_bonus(c: &Ctx, slider_factor: f64) -> f64 {
    let high = 0.5 + slider_factor.powi(6) / 2.0;
    let low = slider_factor.powi(6);
    let mut b = 0.0275 + 0.025 * (12.0 - c.ar.max(7.0)) * high;
    if c.ar < 7.0 {
        b += 0.025 * (7.0 - c.ar.max(0.0)) * low;
    }
    if c.ar < 0.0 {
        b += 0.025 * (1.0 - 1.5f64.powf(c.ar)) * low;
    }
    b
}

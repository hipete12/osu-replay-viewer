//! osu!standard star rating and performance points, ported from lazer
//! (`OsuDifficultyCalculator` version 20260706 and `OsuPerformanceCalculator`).

pub mod evaluators;
pub mod objects;
pub mod performance;
pub mod skills;
pub mod utils;

use crate::osu::beatmap::{ObjectKind, PlayableBeatmap};
use crate::osu::mods::{LegacyMods, ModSet};
use skills::{Aim, Flashlight, Reading, Speed, harmonic_to_performance};

pub const PERFORMANCE_BASE_MULTIPLIER: f64 = 1.12;
pub const PERFORMANCE_NORM_EXPONENT: f64 = 1.1;

/// Lazer's `OsuDifficultyAttributes` (the parts pp needs).
#[derive(Clone, Debug, Default)]
pub struct DifficultyAttributes {
    pub star_rating: f64,
    pub aim: f64,
    pub aim_difficult_slider_count: f64,
    pub speed: f64,
    pub speed_note_count: f64,
    pub flashlight: Option<f64>,
    pub reading: f64,
    pub slider_factor: f64,
    pub aim_difficult_strain_count: f64,
    pub speed_difficult_strain_count: f64,
    pub reading_difficult_note_count: f64,
    pub aim_top_weighted_slider_factor: f64,
    pub speed_top_weighted_slider_factor: f64,
    pub max_combo: u32,
    pub hit_circle_count: u32,
    pub slider_count: u32,
    pub spinner_count: u32,
}

/// Per-object strains for charts (times in map time).
#[derive(Clone, Debug, Default)]
pub struct Strains {
    pub times: Vec<f64>,
    pub aim: Vec<f64>,
    pub speed: Vec<f64>,
    pub reading: Vec<f64>,
    pub flashlight: Vec<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct Difficulty {
    pub attributes: DifficultyAttributes,
    pub strains: Strains,
}

pub(crate) struct ModFlags {
    pub hidden: bool,
    pub flashlight: bool,
    pub relax: bool,
    pub autopilot: bool,
    pub touch_device: bool,
}

impl ModFlags {
    pub(crate) fn of(mods: &ModSet) -> Self {
        let has = |acronym: &str| mods.acronyms.iter().any(|a| a.eq_ignore_ascii_case(acronym));
        ModFlags {
            hidden: mods.hidden,
            flashlight: mods.flashlight,
            relax: mods.relax,
            autopilot: mods.autopilot,
            touch_device: mods.legacy.has(LegacyMods::TOUCH_DEVICE) || has("TD"),
        }
    }
}

fn aim_rating(d: f64) -> f64 {
    d.powf(0.63) * 0.02275
}

fn rating(d: f64) -> f64 {
    d.sqrt() * 0.0675
}

pub fn aim_to_performance(d: f64) -> f64 {
    4.0 * d.powi(3)
}

/// `SumCognitionDifficulty`.
pub fn sum_cognition(reading: f64, flashlight: f64) -> f64 {
    if reading <= 0.0 {
        return flashlight;
    }
    if flashlight <= 0.0 {
        return reading;
    }
    utils::norm(PERFORMANCE_NORM_EXPONENT, &[reading, flashlight * (flashlight / reading).clamp(0.25, 1.0)])
}

/// Star rating and attributes of `map` (already converted with `mods`).
pub fn calculate(map: &PlayableBeatmap, mods: &ModSet) -> Difficulty {
    let flags = ModFlags::of(mods);
    let objs = objects::create(map, mods.rate, flags.hidden);
    let mut aim = Aim::new(true, flags.autopilot, flags.relax, flags.touch_device);
    let mut aim_no_sliders = Aim::new(false, flags.autopilot, flags.relax, flags.touch_device);
    let mut speed = Speed::new(flags.relax, flags.autopilot);
    let mut reading = Reading::new(flags.hidden, flags.touch_device, flags.relax, flags.autopilot);
    let mut flashlight = flags.flashlight.then(|| Flashlight::new(flags.hidden, flags.touch_device, flags.relax, flags.autopilot, map.objects.len()));
    for o in &objs {
        aim.process(&objs, o);
        aim_no_sliders.process(&objs, o);
        speed.process(&objs, o);
        reading.process(&objs, o);
        if let Some(f) = flashlight.as_mut() {
            f.process(&objs, o);
        }
    }

    let count = |k: ObjectKind| map.objects.iter().filter(|o| o.kind == k).count() as u32;
    let mut a = DifficultyAttributes {
        max_combo: map.max_combo,
        hit_circle_count: count(ObjectKind::Circle),
        slider_count: count(ObjectKind::Slider),
        spinner_count: count(ObjectKind::Spinner),
        flashlight: flashlight.as_ref().map(|_| 0.0),
        slider_factor: 1.0,
        ..Default::default()
    };
    let strains = Strains {
        times: objs.iter().map(|o| map.objects[o.object].start_time).collect(),
        aim: aim.object_strains.clone(),
        speed: speed.object_strains.clone(),
        reading: reading.object_strains.clone(),
        flashlight: flashlight.as_ref().map(|f| f.object_strains.clone()).unwrap_or_default(),
    };
    if map.objects.is_empty() {
        return Difficulty { attributes: a, strains };
    }

    let aim_value = aim.difficulty_value();
    let aim_no_sliders_value = aim_no_sliders.difficulty_value();
    let speed_value = speed.difficulty_value();
    let reading_value = reading.difficulty_value();

    a.aim_difficult_strain_count = aim.count_top_weighted_strains(aim_value);
    a.speed_difficult_strain_count = speed.count_top_weighted_objects(speed_value);
    a.reading_difficult_note_count = reading.count_top_weighted_objects(reading_value);
    a.speed_note_count = speed.relevant_object_count();

    let aim_ns_top_sliders = aim_no_sliders.count_top_weighted_sliders(aim_no_sliders_value);
    let aim_ns_strain_count = aim_no_sliders.count_top_weighted_strains(aim_no_sliders_value);
    a.aim_top_weighted_slider_factor = aim_ns_top_sliders / (aim_ns_strain_count - aim_ns_top_sliders).max(1.0);
    let speed_top_sliders = speed.count_top_weighted_sliders(speed_value);
    a.speed_top_weighted_slider_factor = speed_top_sliders / (a.speed_difficult_strain_count - speed_top_sliders).max(1.0);
    a.aim_difficult_slider_count = aim.difficult_sliders();

    a.aim = aim_rating(aim_value);
    let aim_no_sliders_rating = aim_rating(aim_no_sliders_value);
    a.slider_factor = if aim_value > 0.0 { aim_no_sliders_rating / a.aim } else { 1.0 };
    a.speed = rating(speed_value);
    a.reading = rating(reading_value);
    a.flashlight = flashlight.as_ref().map(|f| rating(f.difficulty_value()));

    let base_aim = aim_to_performance(a.aim);
    let base_speed = harmonic_to_performance(a.speed);
    let base_reading = harmonic_to_performance(a.reading);
    let base_flashlight = a.flashlight.map_or(0.0, Flashlight::to_performance);
    let base_cognition = sum_cognition(base_reading, base_flashlight);
    let base = utils::norm(PERFORMANCE_NORM_EXPONENT, &[base_aim, base_speed, base_cognition]);
    a.star_rating = (base * PERFORMANCE_BASE_MULTIPLIER).cbrt();
    Difficulty { attributes: a, strains }
}

/// Lazer's base score per result, for accuracy (`ScoreProcessor.GetBaseScoreForResult`).
fn base_score(key: &str) -> f64 {
    match key {
        "great" | "perfect" => 300.0,
        "good" => 200.0,
        "ok" => 100.0,
        "meh" => 50.0,
        "large_tick_hit" => 30.0,
        "small_tick_hit" => 10.0,
        "slider_tail_hit" => 150.0,
        _ => 0.0,
    }
}

fn weighted(stats: &serde_json::Value) -> f64 {
    stats.as_object().map_or(0.0, |m| m.iter().map(|(k, v)| base_score(k) * v.as_f64().unwrap_or(0.0)).sum())
}

/// The play as recorded in the replay, plus the same play with every miss, tick miss and dropped slider end
/// turned into a hit and full combo ("if FC").
pub fn score_states(replay: &crate::osu::osr::Replay, attributes: &DifficultyAttributes) -> (performance::ScoreState, performance::ScoreState) {
    let lazer = replay.lazer_info.as_ref().filter(|_| replay.is_lazer);
    let stats = lazer.and_then(|i| i.get("statistics"));
    let max_stats = lazer.and_then(|i| i.get("maximum_statistics"));
    let stat = |k: &str| stats.and_then(|s| s.get(k)).and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    let max_stat = |k: &str| max_stats.and_then(|s| s.get(k)).and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    let classic = !replay.is_lazer || replay.mods.classic;
    let (n300, n100, n50, miss) = (replay.count_300 as u32, replay.count_100 as u32, replay.count_50 as u32, replay.count_miss as u32);
    let total = (n300 + n100 + n50 + miss).max(1) as f64;
    let legacy_fc_acc = (300.0 * (n300 + miss) as f64 + 100.0 * n100 as f64 + 50.0 * n50 as f64) / (300.0 * total);
    let (accuracy, fc_accuracy) = match (stats, max_stats) {
        (Some(s), Some(m)) if weighted(m) > 0.0 => {
            let max = weighted(m);
            let lost_ticks = max_stat("large_tick_hit").saturating_sub(stat("large_tick_hit"));
            let lost_tails = max_stat("slider_tail_hit").saturating_sub(stat("slider_tail_hit"));
            let fc = weighted(s) + 300.0 * miss as f64 + 30.0 * lost_ticks as f64 + 150.0 * lost_tails as f64;
            (weighted(s) / max, (fc / max).min(1.0))
        }
        _ => (replay.accuracy(), legacy_fc_acc),
    };
    let tails = (stats.is_some() && !classic).then(|| stat("slider_tail_hit"));
    let play = performance::ScoreState {
        n300,
        n100,
        n50,
        miss,
        max_combo: replay.max_combo as u32,
        accuracy,
        slider_tail_hits: tails,
        large_tick_misses: stat("large_tick_miss"),
        classic_slider_accuracy: classic,
    };
    let fc = performance::ScoreState {
        n300: n300 + miss,
        miss: 0,
        max_combo: attributes.max_combo,
        accuracy: fc_accuracy,
        slider_tail_hits: tails.map(|_| attributes.slider_count),
        large_tick_misses: 0,
        ..play.clone()
    };
    (play, fc)
}

#[cfg(test)]
mod tests {
    use crate::osu::beatmap::{Beatmap, PlayableBeatmap};
    use crate::osu::mods::{LegacyMods, ModSet};

    /// Expected values from lazer's `OsuDifficultyCalculatorTest` (skipped when the reference repo is absent).
    #[test]
    fn matches_lazer_test_suite() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../official_repos/osu/osu.Game.Rulesets.Osu.Tests/Resources/Testing/Beatmaps");
        if !dir.is_dir() {
            return;
        }
        let cases: [(&str, u32, f64, u32); 8] = [
            ("diffcalc-test", 0, 6.5243170265483581, 239),
            ("zero-length-sliders", 0, 1.3280410795791415, 54),
            ("very-fast-slider", 0, 0.40867325147697559, 4),
            ("nan-slider", 0, 0.87058175794353554, 6),
            ("801165", 0, 6.3059767387139756, 2359),
            ("diffcalc-test", LegacyMods::DOUBLE_TIME, 9.4677607900646308, 239),
            ("zero-length-sliders", LegacyMods::DOUBLE_TIME, 1.6856612715618886, 54),
            ("very-fast-slider", LegacyMods::DOUBLE_TIME, 0.53588473186572561, 4),
        ];
        let mut failures = Vec::new();
        for (name, bits, expected, combo) in cases {
            let Ok(b) = Beatmap::load(&dir.join(format!("{name}.osu"))) else { continue };
            let mods = ModSet::from_legacy(LegacyMods(bits));
            let a = super::calculate(&PlayableBeatmap::new(&b, &mods), &mods).attributes;
            // lazer's CHECK_PRECISION is 1e-3.
            if (a.star_rating - expected).abs() > 1e-3 || a.max_combo != combo {
                failures.push(format!("{name} +{bits}: {:.6}★ {}x, expected {expected:.6}★ {combo}x", a.star_rating, a.max_combo));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

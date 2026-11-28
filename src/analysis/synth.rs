//! Procedural demo beatmap + synthetic "human-like" replay generation.
//!
//! Used for the built-in demo (so the app is explorable without any files) and for tests that
//! verify the judgement simulation against known inputs.

use crate::osu::beatmap::{NestedKind, ObjectKind, PlayableBeatmap};
use crate::osu::mods::{LegacyMods, ModSet};
use crate::osu::osr::{Buttons, LifePoint, Replay, ReplayFrame};
use crate::osu::vec2::Vec2;

/// Small deterministic RNG (xorshift64*), so demo replays are reproducible.
#[derive(Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.max(1).wrapping_mul(0x9E3779B97F4A7C15) | 1)
    }
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }
    pub fn uniform(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn normal(&mut self) -> f64 {
        let u1 = self.uniform().max(1e-12);
        let u2 = self.uniform();
        (-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos()
    }
}

/// An original procedurally generated beatmap (180 BPM) exercising every object type.
pub fn demo_beatmap_text() -> String {
    let beat = 60000.0 / 180.0;
    let offset = 1000.0;
    let mut objects: Vec<String> = Vec::new();
    let mut t = offset;
    let mut rng = Rng::new(7);
    let mut nc = true;
    let mut push = |line: String, nc: &mut bool| {
        objects.push(line);
        *nc = false;
    };
    let ty = |base: u32, nc: bool| base | if nc { 4 } else { 0 };

    // Section 1: 1/1 jumps around a pentagon.
    for i in 0..16 {
        let a = i as f64 * std::f64::consts::TAU * 2.0 / 5.0;
        let (x, y) = (256.0 + 150.0 * a.cos(), 192.0 + 130.0 * a.sin());
        push(format!("{},{},{},{},0,0:0:0:0:", x as i32, y as i32, t as i64, ty(1, nc || i % 4 == 0)), &mut nc);
        t += beat;
    }
    // Section 2: sliders of each curve type.
    let sliders = [
        "L|{x2}:{y}",
        "P|{xm}:{yu}|{x2}:{y}",
        "B|{xm}:{yu}|{xm}:{yd}|{x2}:{y}",
        "C|{xm}:{yu}|{x2}:{y}",
    ];
    for (i, shape) in sliders.iter().cycle().take(8).enumerate() {
        let x = if i % 2 == 0 { 100 } else { 300 };
        let y = 100 + (i as i32 % 4) * 60;
        let curve = shape
            .replace("{x2}", &(x + 120).to_string())
            .replace("{xm}", &(x + 60).to_string())
            .replace("{y}", &y.to_string())
            .replace("{yu}", &(y - 50).to_string())
            .replace("{yd}", &(y + 50).to_string());
        let repeats = if i == 5 { 2 } else { 1 };
        push(format!("{x},{y},{},{},0,{curve},{repeats},140", t as i64, ty(2, nc || i % 2 == 0)), &mut nc);
        t += beat * 2.0 * repeats as f64;
    }
    // Section 3: 1/4 streams in a gentle arc, with a stack in the middle.
    nc = true;
    for i in 0..24 {
        let a = i as f64 / 24.0 * std::f64::consts::PI;
        let (x, y) = if (10..13).contains(&i) { (256.0, 192.0) } else { (96.0 + 320.0 * i as f64 / 24.0, 300.0 - 160.0 * a.sin()) };
        push(format!("{},{},{},{},0,0:0:0:0:", x as i32, y as i32, t as i64, ty(1, nc || i % 8 == 0)), &mut nc);
        t += beat / 4.0;
    }
    t += beat;
    // Section 4: spinner.
    push(format!("256,192,{},12,0,{},0:0:0:0:", t as i64, (t + beat * 8.0) as i64), &mut nc);
    t += beat * 10.0;
    nc = true;
    // Section 5: 1/2 random jumps with growing spacing.
    for i in 0..32 {
        let spacing = 80.0 + i as f64 * 6.0;
        let a = rng.uniform() * std::f64::consts::TAU;
        let (x, y) = ((256.0 + spacing * a.cos()).clamp(20.0, 492.0), (192.0 + spacing * 0.75 * a.sin()).clamp(20.0, 364.0));
        push(format!("{},{},{},{},0,0:0:0:0:", x as i32, y as i32, t as i64, ty(1, nc || i % 4 == 0)), &mut nc);
        t += beat / 2.0;
    }
    let end = t + beat;
    format!(
        "osu file format v14

[General]
AudioFilename: 
AudioLeadIn: 0
PreviewTime: {offset}
StackLeniency: 0.7
Mode: 0

[Metadata]
Title:Replay Viewer Demo
TitleUnicode:Replay Viewer Demo
Artist:osu-replay-viewer
ArtistUnicode:osu-replay-viewer
Creator:osu-replay-viewer
Version:Showcase
Source:
Tags:demo generated
BeatmapID:0
BeatmapSetID:-1

[Difficulty]
HPDrainRate:5
CircleSize:4
OverallDifficulty:8
ApproachRate:9
SliderMultiplier:1.6
SliderTickRate:2

[Events]
2,{brk_s},{brk_e}

[TimingPoints]
{offset},{beat},4,2,0,60,1,0
{kiai},-100,4,2,0,60,0,1
{end},-100,4,2,0,60,0,0

[HitObjects]
{objects}
",
        brk_s = (end - 10.0) as i64,
        brk_e = (end - 5.0) as i64,
        kiai = offset + beat * 48.0,
        objects = objects.join("\n"),
    )
}

#[derive(Clone, Debug)]
pub struct SynthParams {
    pub seed: u64,
    pub player: String,
    /// Mean timing offset in ms (negative = early).
    pub timing_bias: f64,
    /// Timing standard deviation in ms.
    pub timing_sigma: f64,
    /// Aim standard deviation in osu!px.
    pub aim_sigma: f64,
    /// Systematic overshoot along the movement direction (px).
    pub overshoot: f64,
    /// Relative increase of errors by the end of the map (fatigue), e.g. 0.5 = +50%.
    pub fatigue: f64,
    pub mods: LegacyMods,
    /// Time between recorded frames (ms).
    pub frame_interval: f64,
}

impl Default for SynthParams {
    fn default() -> Self {
        Self {
            seed: 1,
            player: "demo player".into(),
            timing_bias: -6.0,
            timing_sigma: 11.0,
            aim_sigma: 8.0,
            overshoot: 4.0,
            fatigue: 0.5,
            mods: LegacyMods(0),
            frame_interval: 1000.0 / 60.0,
        }
    }
}

/// Generates a replay that plays `map` like a (configurable) human would.
pub fn synth_replay(map: &PlayableBeatmap, beatmap_md5: &str, params: &SynthParams) -> Replay {
    let mut rng = Rng::new(params.seed);
    let objs = &map.objects;
    let first = map.first_time();
    let last = map.last_time().max(first + 1.0);
    // Key press/release schedule and cursor targets.
    struct Press {
        t: f64,
        release: f64,
        right: bool,
    }
    let mut presses: Vec<Press> = Vec::new();
    // (time, position) waypoints for the cursor.
    let mut way: Vec<(f64, Vec2)> = vec![(first - 1000.0, Vec2::new(256.0, 192.0))];
    let mut prev_end = Vec2::new(256.0, 192.0);
    let mut prev_time = first - 1000.0;
    let mut use_right = false;
    let mut last_hit = f64::NEG_INFINITY;
    for (i, o) in objs.iter().enumerate() {
        let progress = ((o.start_time - first) / (last - first)).clamp(0.0, 1.0);
        let k = 1.0 + params.fatigue * progress;
        // Humans don't tap notes out of order: keep presses at least 12ms apart and in sequence.
        let hit_t = (o.start_time + params.timing_bias + rng.normal() * params.timing_sigma * k).max(last_hit + 12.0);
        last_hit = hit_t;
        let dir = (o.pos - prev_end).normalized();
        let aim = o.pos
            + dir * (params.overshoot as f32)
            + Vec2::new(rng.normal() as f32, rng.normal() as f32) * (params.aim_sigma * k) as f32;
        let gap = o.start_time - prev_time;
        if gap < 160.0 {
            use_right = !use_right;
        } else {
            use_right = false;
        }
        match o.kind {
            ObjectKind::Circle => {
                // Arrive a little before the hit, then rest on the circle.
                let arrive = hit_t - (gap * 0.25).min(60.0);
                let floor = way.last().map(|w| w.0 + 1.0).unwrap_or(f64::NEG_INFINITY);
                way.push((arrive.max(prev_time + 1.0).max(floor).min(hit_t), aim));
                way.push((hit_t, aim));
                presses.push(Press { t: hit_t, release: hit_t + 45.0 + rng.uniform() * 40.0, right: use_right });
                prev_end = aim;
                prev_time = o.start_time;
            }
            ObjectKind::Slider => {
                let s = o.slider.as_ref().unwrap();
                let floor = way.last().map(|w| w.0 + 1.0).unwrap_or(f64::NEG_INFINITY);
                way.push(((hit_t - (gap * 0.25).min(60.0)).max(prev_time + 1.0).max(floor).min(hit_t), aim));
                way.push((hit_t, aim));
                let mut tt = o.start_time.max(hit_t) + 10.0;
                while tt < o.end_time {
                    let jitter = Vec2::new(rng.normal() as f32, rng.normal() as f32) * 3.0;
                    way.push((tt, o.position_at(tt) + jitter));
                    tt += 20.0;
                }
                way.push((o.end_time, o.end_pos));
                let _ = s.nested.iter().filter(|n| n.kind == NestedKind::Tick).count();
                presses.push(Press { t: hit_t, release: o.end_time + 20.0, right: use_right });
                prev_end = o.end_pos;
                prev_time = o.end_time;
            }
            ObjectKind::Spinner => {
                let centre = Vec2::new(256.0, 192.0);
                let mut tt = o.start_time + 30.0;
                let mut angle = 0.0f64;
                while tt < o.end_time {
                    way.push((tt, centre + Vec2::new(angle.cos() as f32, angle.sin() as f32) * 60.0));
                    angle += std::f64::consts::TAU * 6.5 / 1000.0 * 10.0; // ~390 rpm
                    tt += 10.0;
                }
                presses.push(Press { t: o.start_time + 20.0, release: o.end_time, right: false });
                prev_end = centre;
                prev_time = o.end_time;
            }
        }
        let _ = i;
    }
    way.sort_by(|a, b| a.0.total_cmp(&b.0));

    // Sample frames: regular interval + exact press/release instants.
    let mut times: Vec<f64> = Vec::new();
    let mut tt = first - 1000.0;
    while tt <= last + 500.0 {
        times.push(tt.round());
        tt += params.frame_interval;
    }
    for p in &presses {
        times.push(p.t.round());
        times.push(p.release.round());
    }
    times.sort_by(|a, b| a.total_cmp(b));
    times.dedup();

    let pos_at = |t: f64| -> Vec2 {
        let i = way.partition_point(|w| w.0 <= t);
        if i == 0 {
            return way[0].1;
        }
        if i >= way.len() {
            return way[way.len() - 1].1;
        }
        let (t0, p0) = way[i - 1];
        let (t1, p1) = way[i];
        let f = if t1 > t0 { ((t - t0) / (t1 - t0)) as f32 } else { 1.0 };
        // Smoothstep for more natural acceleration.
        let f = f * f * (3.0 - 2.0 * f);
        p0.lerp(p1, f)
    };
    let frames: Vec<ReplayFrame> = times
        .iter()
        .map(|&t| {
            let mut b = 0u8;
            for p in &presses {
                if t >= p.t.round() && t < p.release.round() {
                    b |= if p.right { Buttons::M2 | Buttons::K2 } else { Buttons::M1 | Buttons::K1 };
                }
            }
            let p = pos_at(t);
            ReplayFrame { time: t, x: p.x, y: p.y, buttons: Buttons(b) }
        })
        .collect();

    let mods = ModSet::from_legacy(params.mods);
    let mut replay = Replay {
        mode: 0,
        version: 20250101,
        beatmap_md5: beatmap_md5.to_string(),
        player: params.player.clone(),
        replay_md5: String::new(),
        count_300: 0,
        count_100: 0,
        count_50: 0,
        count_geki: 0,
        count_katu: 0,
        count_miss: 0,
        score: 0,
        max_combo: 0,
        perfect: false,
        mods,
        life_bar: Vec::new(),
        timestamp: 1_764_000_000,
        online_id: 0,
        frames,
        rng_seed: None,
        lazer_info: None,
        lazer_user_id: None,
        is_lazer: false,
    };
    // Fill in the "recorded" statistics from our own simulation so the demo is self-consistent.
    let sim = crate::analysis::judge::simulate(map, &replay.frames, crate::analysis::judge::Ruleset::Stable);
    replay.count_300 = sim.counts.n300 as u16;
    replay.count_100 = sim.counts.n100 as u16;
    replay.count_50 = sim.counts.n50 as u16;
    replay.count_miss = sim.counts.miss as u16;
    replay.max_combo = sim.counts.max_combo as u16;
    replay.perfect = sim.counts.miss == 0 && sim.counts.slider_breaks == 0;
    replay.score = (sim.counts.accuracy() * 1_000_000.0) as i32;
    // A plausible life bar: drains slowly, recovers on hits.
    let mut hp = 1.0f32;
    let mut events = sim.events.iter().peekable();
    let mut t = first;
    while t <= last {
        while let Some(e) = events.peek() {
            if e.time > t {
                break;
            }
            if let crate::analysis::judge::EventKind::Object(j) = e.kind {
                hp = match j {
                    crate::analysis::judge::Judgement::Miss => (hp - 0.15).max(0.0),
                    crate::analysis::judge::Judgement::Meh => (hp - 0.04).max(0.0),
                    crate::analysis::judge::Judgement::Ok => (hp + 0.005).min(1.0),
                    _ => (hp + 0.025).min(1.0),
                };
            }
            events.next();
        }
        replay.life_bar.push(LifePoint { time: t, hp });
        hp = (hp - 0.03).max(0.0);
        t += 500.0;
    }
    replay
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::judge::{Judgement, MissReason, Ruleset, simulate};
    use crate::osu::beatmap::Beatmap;

    fn demo() -> (Beatmap, PlayableBeatmap) {
        let b = Beatmap::parse(demo_beatmap_text().as_bytes()).unwrap();
        let p = PlayableBeatmap::new(&b, &ModSet::from_legacy(LegacyMods(0)));
        (b, p)
    }

    #[test]
    fn perfect_play_is_ss_with_full_combo() {
        let (b, p) = demo();
        let params = SynthParams { timing_bias: 0.0, timing_sigma: 0.0, aim_sigma: 0.0, overshoot: 0.0, fatigue: 0.0, ..Default::default() };
        let r = synth_replay(&p, &b.md5, &params);
        let sim = simulate(&p, &r.frames, Ruleset::Stable);
        assert_eq!(sim.counts.miss, 0, "{:?}", sim.results.iter().filter(|r| r.judgement == Judgement::Miss).map(|r| (r.index, r.miss_reason)).collect::<Vec<_>>());
        assert_eq!(sim.counts.n100 + sim.counts.n50, 0);
        assert_eq!(sim.counts.max_combo, p.max_combo);
        assert_eq!(sim.counts.slider_breaks, 0);
    }

    #[test]
    fn timing_errors_are_recovered() {
        let (b, p) = demo();
        let params = SynthParams { timing_bias: -10.0, timing_sigma: 8.0, aim_sigma: 0.0, overshoot: 0.0, fatigue: 0.0, ..Default::default() };
        let r = synth_replay(&p, &b.md5, &params);
        let sim = simulate(&p, &r.frames, Ruleset::Stable);
        let errs: Vec<f64> = sim.results.iter().filter_map(|r| r.timing_error()).collect();
        let mean = errs.iter().sum::<f64>() / errs.len() as f64;
        let sd = (errs.iter().map(|e| (e - mean).powi(2)).sum::<f64>() / errs.len() as f64).sqrt();
        assert!((mean + 10.0).abs() < 2.5, "mean {mean}");
        assert!((sd - 8.0).abs() < 2.5, "sd {sd}");
    }

    #[test]
    fn far_aim_produces_aim_misses() {
        let (b, p) = demo();
        let params = SynthParams { timing_sigma: 0.0, timing_bias: 0.0, aim_sigma: 0.0, overshoot: 80.0, fatigue: 0.0, ..Default::default() };
        let r = synth_replay(&p, &b.md5, &params);
        let sim = simulate(&p, &r.frames, Ruleset::Stable);
        let aim_misses = sim.results.iter().filter(|r| matches!(r.miss_reason, Some(MissReason::Aim { .. }))).count();
        assert!(aim_misses > 10, "aim misses {aim_misses}");
    }

    #[test]
    fn replay_round_trips_through_osr() {
        let (b, p) = demo();
        let r = synth_replay(&p, &b.md5, &SynthParams::default());
        let back = Replay::parse(&r.encode().unwrap()).unwrap();
        assert_eq!(back.frames.len(), r.frames.len());
        let sim_a = simulate(&p, &r.frames, Ruleset::Stable);
        let sim_b = simulate(&p, &back.frames, Ruleset::Stable);
        assert_eq!(sim_a.counts.n300, sim_b.counts.n300);
        assert_eq!(sim_a.counts.miss, sim_b.counts.miss);
    }
}

#[cfg(test)]
mod analysis_tests {
    use super::*;
    use crate::analysis::stats::{Pattern, analyse};
    use crate::osu::beatmap::Beatmap;

    #[test]
    fn analysis_detects_planted_habits() {
        let b = Beatmap::parse(demo_beatmap_text().as_bytes()).unwrap();
        let p = PlayableBeatmap::new(&b, &ModSet::from_legacy(LegacyMods(0)));
        let params = SynthParams { timing_bias: -12.0, timing_sigma: 6.0, aim_sigma: 2.0, overshoot: 8.0, fatigue: 0.0, ..Default::default() };
        let r = synth_replay(&p, &b.md5, &params);
        let a = analyse(&b, &p, &r);
        assert!(a.sim_matches_replay);
        assert!(a.timing.mean < -8.0, "{}", a.timing.mean);
        let jumps = a.patterns.iter().find(|x| x.pattern == Some(Pattern::Jump)).unwrap();
        assert!(jumps.objects > 10);
        assert!(jumps.mean_along > 4.0, "overshoot {}", jumps.mean_along);
        assert!(a.patterns.iter().any(|x| x.pattern == Some(Pattern::Stream) && x.objects >= 20));
        assert!(a.keys.stream_alternation.unwrap() > 0.9);
    }
}

#[cfg(test)]
mod real_map_tests {
    use super::*;
    use crate::analysis::judge::{Judgement, simulate};
    use crate::osu::beatmap::Beatmap;
    use std::path::Path;

    /// A perfect synthetic play on real ranked maps (from ppy/osu's test resources, if present)
    /// must be judged as all 300s with no slider breaks.
    #[test]
    fn perfect_play_on_real_maps() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../official_repos/osu/osu.Game.Tests/Resources");
        let Ok(entries) = std::fs::read_dir(&dir) else { return };
        let params = SynthParams { timing_bias: 0.0, timing_sigma: 0.0, aim_sigma: 0.0, overshoot: 0.0, fatigue: 0.0, frame_interval: 8.0, ..Default::default() };
        let mut checked = 0;
        let mut failures = Vec::new();
        for e in entries.flatten() {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()) != Some("osu") {
                continue;
            }
            let Ok(b) = Beatmap::load(&path) else { continue };
            if b.mode != 0 || b.hit_objects.len() < 3 {
                continue;
            }
            let p = PlayableBeatmap::new(&b, &ModSet::from_legacy(LegacyMods(0)));
            // Decoder test maps sometimes overlap objects in time, which no player can follow.
            if p.objects.windows(2).any(|w| w[1].start_time < w[0].end_time) {
                continue;
            }
            let r = synth_replay(&p, &b.md5, &params);
            checked += 1;
            for ruleset in [crate::analysis::judge::Ruleset::Stable, crate::analysis::judge::Ruleset::Lazer] {
                let sim = simulate(&p, &r.frames, ruleset);
                let bad: Vec<_> = sim.results.iter().filter(|x| x.judgement != Judgement::Great).map(|x| (x.index, x.judgement, x.miss_reason)).take(5).collect();
                let dropped = sim.counts.slider_breaks + sim.counts.tail_misses;
                // A perfect play follows every slider to the end and drops no ticks.
                let st = crate::analysis::technique::sliders(&p, &sim, &r.frames);
                let (missed, _) = st.tick_drops(true);
                let (missed_other, _) = st.tick_drops(false);
                if missed + missed_other > 0 || st.share_to_end().is_some_and(|v| v < 0.999) {
                    failures.push(format!("{} ({ruleset:?}): slider metrics {:?} followed, {} ticks dropped", path.file_name().unwrap().to_string_lossy(), st.share_to_end(), missed + missed_other));
                }
                if !bad.is_empty() || dropped > 0 || sim.counts.max_combo != p.max_combo {
                    failures.push(format!(
                        "{} ({ruleset:?}): {} non-300, {} slider breaks, {} tails dropped, combo {}/{}, e.g. {:?}",
                        path.file_name().unwrap().to_string_lossy(),
                        sim.results.iter().filter(|x| x.judgement != Judgement::Great).count(),
                        sim.counts.slider_breaks,
                        sim.counts.tail_misses,
                        sim.counts.max_combo,
                        p.max_combo,
                        bad
                    ));
                }
            }
        }
        assert!(failures.is_empty(), "checked {checked} maps:\n{}", failures.join("\n"));
        eprintln!("perfect play verified on {checked} real maps");
    }
}

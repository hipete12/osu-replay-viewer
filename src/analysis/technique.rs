//! Technique metrics: slider handling (more to come: reaction, rhythm changes, tapping and cursor smoothness).

use super::judge::{Simulation, cursor_at};
use crate::osu::beatmap::{NestedKind, ObjectKind, PlayableBeatmap};
use crate::osu::osr::ReplayFrame;

/// A slider is "long" for corner-cutting purposes when the ball travels at least this many radii.
const LONG_SLIDER_RADII: f32 = 3.0;

#[derive(Clone, Debug)]
pub struct SliderMetric {
    pub object: usize,
    /// ms between the cursor last tracking the ball and the slider end (0 = tracked to the end).
    pub left_early: Option<f64>,
    /// Mean / max cursor-to-ball distance while tracking (osu!px).
    pub mean_ball_distance: f32,
    pub max_ball_distance: f32,
    /// Ball speed (osu!px per ms).
    pub speed: f64,
    pub long: bool,
    /// Ticks and repeats (not the end).
    pub ticks: u32,
    pub ticks_missed: u32,
}

#[derive(Clone, Debug, Default)]
pub struct SliderTechnique {
    pub sliders: Vec<SliderMetric>,
}

impl SliderTechnique {
    pub fn get(&self, object: usize) -> Option<&SliderMetric> {
        self.sliders.binary_search_by_key(&object, |s| s.object).ok().map(|i| &self.sliders[i])
    }

    /// Share of sliders (head hit) followed to the end.
    pub fn share_to_end(&self) -> Option<f64> {
        let v: Vec<f64> = self.sliders.iter().filter_map(|s| s.left_early).collect();
        (!v.is_empty()).then(|| v.iter().filter(|&&x| x <= 0.5).count() as f64 / v.len() as f64)
    }

    /// Median ms left early over the sliders that weren't followed to the end.
    pub fn median_left_early(&self) -> Option<f64> {
        median(self.sliders.iter().filter_map(|s| s.left_early).filter(|&x| x > 0.5).collect())
    }

    /// Ball speed from which a slider is among the fastest quarter of this map's sliders.
    pub fn fast_speed(&self) -> f64 {
        let mut v: Vec<f64> = self.sliders.iter().map(|s| s.speed).collect();
        v.sort_by(f64::total_cmp);
        v.get(v.len() * 3 / 4).copied().unwrap_or(f64::INFINITY)
    }

    /// Share of sliders left more than `ms` before their end.
    pub fn share_left_early(&self, ms: f64) -> Option<f64> {
        let v: Vec<f64> = self.sliders.iter().filter_map(|s| s.left_early).collect();
        (!v.is_empty()).then(|| v.iter().filter(|&&x| x > ms).count() as f64 / v.len() as f64)
    }

    /// Mean cursor-to-ball distance on long sliders (osu!px).
    pub fn long_ball_distance(&self) -> Option<f32> {
        let v: Vec<f32> = self.sliders.iter().filter(|s| s.long && s.left_early.is_some()).map(|s| s.mean_ball_distance).collect();
        (!v.is_empty()).then(|| v.iter().sum::<f32>() / v.len() as f32)
    }

    /// (missed, total) ticks on the fastest quarter of sliders / the rest.
    pub fn tick_drops(&self, fast: bool) -> (u32, u32) {
        let threshold = self.fast_speed();
        self.sliders.iter().filter(|s| (s.speed >= threshold) == fast).fold((0, 0), |(m, t), s| (m + s.ticks_missed, t + s.ticks))
    }
}

fn median(mut v: Vec<f64>) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    let m = v.len() / 2;
    Some(if v.len() % 2 == 1 { v[m] } else { (v[m - 1] + v[m]) / 2.0 })
}

pub fn sliders(map: &PlayableBeatmap, sim: &Simulation, frames: &[ReplayFrame]) -> SliderTechnique {
    let radius = map.difficulty.radius;
    let mut out = Vec::new();
    for r in &sim.results {
        let o = &map.objects[r.index];
        let (Some(sd), Some(so)) = (&o.slider, &r.slider) else { continue };
        if o.kind != ObjectKind::Slider {
            continue;
        }
        let duration = (o.end_time - o.start_time).max(1.0);
        let path_len = sd.path.distance * sd.span_count as f64;
        let ticks = so.nested.iter().filter(|n| n.kind != NestedKind::LegacyLastTick).count() as u32;
        let ticks_missed = so.nested.iter().filter(|n| n.kind != NestedKind::LegacyLastTick && !n.hit).count() as u32;
        let left_early = so.head_hit.then(|| so.tracking.last().map_or(duration, |&(_, e)| (o.end_time - e).max(0.0)));
        // Cursor-to-ball distance sampled every 8 ms while tracking.
        let (mut sum, mut n, mut max) = (0.0f32, 0u32, 0.0f32);
        for &(a, b) in &so.tracking {
            let mut t = a.max(o.start_time);
            while t <= b.min(o.end_time) {
                let (cursor, _) = cursor_at(frames, t);
                let d = cursor.distance(o.position_at(t));
                sum += d;
                n += 1;
                max = max.max(d);
                t += 8.0;
            }
        }
        out.push(SliderMetric {
            object: r.index,
            left_early,
            mean_ball_distance: if n > 0 { sum / n as f32 } else { 0.0 },
            max_ball_distance: max,
            speed: path_len / duration,
            long: path_len as f32 >= LONG_SLIDER_RADII * radius,
            ticks,
            ticks_missed,
        });
    }
    out.sort_by_key(|s| s.object);
    SliderTechnique { sliders: out }
}

// ---------------------------------------------------------------- Reaction

/// Reaction to a note appearing. Only measured for notes that appeared after the previous note was done:
/// otherwise the cursor is still busy (or already heading the same way), and movement towards the note says
/// nothing about when it was read.
#[derive(Clone, Copy, Debug)]
pub struct ReactionSample {
    pub object: usize,
    /// When the note appeared (start − preempt, map time).
    pub appear: f64,
    /// When the cursor started moving towards it (map time).
    pub onset: f64,
    /// `onset − appear` in real-time ms.
    pub reaction: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Reaction {
    pub samples: Vec<ReactionSample>,
    /// Approach time in real-time ms.
    pub preempt: f64,
}

impl Reaction {
    pub fn get(&self, object: usize) -> Option<&ReactionSample> {
        self.samples.binary_search_by_key(&object, |s| s.object).ok().map(|i| &self.samples[i])
    }
    /// Median reaction (and sample count) for notes appearing in `[from, to)`.
    pub fn median(&self, from: f64, to: f64) -> Option<(f64, usize)> {
        let v: Vec<f64> = self.samples.iter().filter(|s| s.appear >= from && s.appear < to).map(|s| s.reaction).collect();
        let n = v.len();
        median(v).map(|m| (m, n))
    }
}

pub fn reaction(map: &PlayableBeatmap, sim: &Simulation, frames: &[ReplayFrame]) -> Reaction {
    let preempt = map.difficulty.preempt;
    let rate = map.difficulty.rate.max(0.01);
    let radius = map.difficulty.radius;
    let mut samples = Vec::new();
    for i in 1..map.objects.len() {
        let (prev, o) = (&map.objects[i - 1], &map.objects[i]);
        if o.kind == ObjectKind::Spinner {
            continue;
        }
        let Some(hit) = sim.results[i].hit else { continue };
        let appear = o.start_time - preempt;
        let prev_done = match (&sim.results[i - 1].hit, prev.kind) {
            (_, ObjectKind::Slider | ObjectKind::Spinner) => prev.end_time,
            (Some(h), _) => h.time,
            (None, _) => prev.start_time,
        };
        if prev_done > appear || appear >= hit.time {
            continue;
        }
        // Onset: the last distance peak before the cursor has closed 15% of the way from it.
        let dist = |t: f64| cursor_at(frames, t).0.distance(o.pos);
        let a = frames.partition_point(|f| f.time < appear);
        let b = frames.partition_point(|f| f.time <= hit.time);
        let mut peak = (appear, dist(appear));
        let mut onset = None;
        for f in &frames[a..b] {
            let d = dist(f.time);
            if d >= peak.1 {
                peak = (f.time, d);
            } else if d <= peak.1 * 0.85 {
                onset = Some(peak);
                break;
            }
        }
        let Some((onset, from_distance)) = onset else { continue };
        if from_distance < radius * 2.0 {
            continue;
        }
        samples.push(ReactionSample { object: i, appear, onset, reaction: (onset - appear) / rate });
    }
    Reaction { samples, preempt: preempt / rate }
}

// ---------------------------------------------------------------- Rhythm changes

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transition {
    Steady,
    SpeedUp,
    SlowDown,
    IntoTriplets,
    AfterPause,
    AfterSlider,
}

impl Transition {
    pub const ALL: [Transition; 6] = [Transition::Steady, Transition::SpeedUp, Transition::SlowDown, Transition::IntoTriplets, Transition::AfterSlider, Transition::AfterPause];

    pub fn label(self) -> &'static str {
        match self {
            Transition::Steady => "Steady rhythm",
            Transition::SpeedUp => "Speed-up",
            Transition::SlowDown => "Slow-down",
            Transition::IntoTriplets => "Into triplets",
            Transition::AfterPause => "After a pause",
            Transition::AfterSlider => "After a slider",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Transition::Steady => "Same gap as the two notes before (±5%)",
            Transition::SpeedUp => "Gap at least 20% shorter than the previous one (e.g. 1/2 → 1/4)",
            Transition::SlowDown => "Gap at least 20% longer than the previous one",
            Transition::IntoTriplets => "First 1/3, 1/6 or 1/12 note after a non-triplet rhythm",
            Transition::AfterPause => "Gap of at least a beat, and twice the previous gap",
            Transition::AfterSlider => "First note after a slider",
        }
    }
}

/// Transition type of each object (None = first objects, spinners or minor changes).
pub fn transitions(map: &PlayableBeatmap, contexts: &[super::stats::ObjectContext]) -> Vec<Option<Transition>> {
    let objs = &map.objects;
    let triplet = |snap: f64| snap > 0.0 && [3.0, 6.0, 12.0].iter().any(|t| (snap - t).abs() < 0.01);
    (0..objs.len())
        .map(|i| {
            if i < 2 || objs[i].kind == ObjectKind::Spinner || objs[i - 1].kind == ObjectKind::Spinner {
                return None;
            }
            let (c, p) = (&contexts[i], &contexts[i - 1]);
            if !(c.gap.is_finite() && p.gap.is_finite()) || p.gap <= 0.0 {
                return None;
            }
            let beat = if c.bpm > 0.0 { 60_000.0 / c.bpm } else { 500.0 };
            let ratio = c.gap / p.gap;
            Some(if c.gap >= beat * 0.99 && ratio >= 2.0 {
                Transition::AfterPause
            } else if objs[i - 1].kind == ObjectKind::Slider {
                Transition::AfterSlider
            } else if triplet(c.snap) && !triplet(p.snap) {
                Transition::IntoTriplets
            } else if ratio <= 0.8 {
                Transition::SpeedUp
            } else if ratio >= 1.25 {
                Transition::SlowDown
            } else if (ratio - 1.0).abs() <= 0.05 {
                Transition::Steady
            } else {
                return None;
            })
        })
        .collect()
}

#[derive(Clone, Debug)]
pub struct RhythmRow {
    pub kind: Transition,
    pub timing: super::stats::TimingStats,
}

/// Hit-error statistics per transition type (rows with no hits are left out).
pub fn rhythm(map: &PlayableBeatmap, contexts: &[super::stats::ObjectContext], hits: &[super::stats::HitSample]) -> Vec<RhythmRow> {
    let kinds = transitions(map, contexts);
    Transition::ALL
        .iter()
        .filter_map(|&k| {
            let errors: Vec<f64> = hits.iter().filter(|h| kinds[h.object] == Some(k)).map(|h| h.error).collect();
            (!errors.is_empty()).then(|| RhythmRow { kind: k, timing: super::stats::TimingStats::from_errors(&errors) })
        })
        .collect()
}

// ---------------------------------------------------------------- Tapping & cursor smoothness

#[derive(Clone, Copy, Debug, Default)]
pub struct Spread {
    pub count: usize,
    pub mean: f64,
    pub sd: f64,
}

impl Spread {
    pub fn of(v: &[f64]) -> Option<Spread> {
        if v.len() < 2 {
            return None;
        }
        let n = v.len() as f64;
        let mean = v.iter().sum::<f64>() / n;
        let sd = (v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1.0)).sqrt();
        Some(Spread { count: v.len(), mean, sd })
    }
}

#[derive(Clone, Debug, Default)]
pub struct Tapping {
    /// Hold durations per key (K1, K2, M1, M2) on presses that hit a circle, ms.
    pub holds: [Option<Spread>; 4],
    /// Stream tap interval minus the expected interval, ms (negative = rushing).
    pub stream_intervals: Option<Spread>,
    /// Mean |second difference| of the cursor position per frame (osu!px) while hitting low-spacing notes,
    /// and over the whole replay.
    pub jitter_low_spacing: Option<f64>,
    pub jitter_all: Option<f64>,
}

fn jitter(frames: &[ReplayFrame]) -> (f64, usize) {
    let mut sum = 0.0;
    let mut n = 0;
    for w in frames.windows(3) {
        let (a, b, c) = (&w[0], &w[1], &w[2]);
        let (dx, dy) = (c.x - 2.0 * b.x + a.x, c.y - 2.0 * b.y + a.y);
        sum += ((dx * dx + dy * dy) as f64).sqrt();
        n += 1;
    }
    (sum, n)
}

pub fn tapping(map: &PlayableBeatmap, sim: &Simulation, keys: &super::stats::KeyStats, hits: &[super::stats::HitSample], contexts: &[super::stats::ObjectContext], frames: &[ReplayFrame]) -> Tapping {
    let radius = map.difficulty.radius;
    // Circles only: slider holds last as long as the slider.
    let mut per_key: [Vec<f64>; 4] = Default::default();
    for c in &sim.clicks {
        if let super::judge::ClickOutcome::Hit(o) = c.outcome
            && map.objects[o].kind == ObjectKind::Circle
            && c.release_time.is_finite()
        {
            per_key[c.key.index()].push(c.release_time - c.time);
        }
    }
    let holds = std::array::from_fn(|k| Spread::of(&per_key[k]));
    // Low-spacing windows: from the previous hit to this hit, when this note is within a radius of the last.
    let (mut sum, mut n) = (0.0, 0usize);
    for w in hits.windows(2) {
        if w[1].object != w[0].object + 1 || contexts[w[1].object].spacing > radius {
            continue;
        }
        let a = frames.partition_point(|f| f.time < w[0].hit_time);
        let b = frames.partition_point(|f| f.time <= w[1].hit_time);
        let (s, k) = jitter(&frames[a..b]);
        sum += s;
        n += k;
    }
    let (all_sum, all_n) = jitter(frames);
    Tapping {
        holds,
        stream_intervals: Spread::of(&keys.stream_rhythm_errors),
        jitter_low_spacing: (n >= 10).then(|| sum / n as f64),
        jitter_all: (all_n > 0).then(|| all_sum / all_n as f64),
    }
}

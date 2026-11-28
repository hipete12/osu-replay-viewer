//! Derived statistics computed from a replay + its judgement simulation.

use super::judge::{ClickOutcome, Judgement, Key, MissReason, Simulation, cursor_at, simulate};
use crate::osu::beatmap::{Beatmap, NestedKind, ObjectKind, PlayableBeatmap};
use crate::osu::osr::{Replay, ReplayFrame};
use crate::osu::vec2::Vec2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pattern {
    Stream,
    Burst,
    Jump,
    LowSpacing,
    Slider,
    Spinner,
    /// First object after a long pause (break / start of map).
    Isolated,
}

impl Pattern {
    pub const ALL: [Pattern; 7] = [Pattern::Stream, Pattern::Burst, Pattern::Jump, Pattern::LowSpacing, Pattern::Slider, Pattern::Spinner, Pattern::Isolated];

    pub fn label(self) -> &'static str {
        match self {
            Pattern::Stream => "Streams",
            Pattern::Burst => "Bursts",
            Pattern::Jump => "Jumps",
            Pattern::LowSpacing => "Low spacing",
            Pattern::Slider => "Sliders",
            Pattern::Spinner => "Spinners",
            Pattern::Isolated => "After pauses",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Pattern::Stream => "5+ consecutive notes at 1/3 snap or faster",
            Pattern::Burst => "2–4 consecutive notes at 1/3 snap or faster",
            Pattern::Jump => "1/2 or slower with spacing over 2.5× the circle radius",
            Pattern::LowSpacing => "1/2 or slower with small spacing",
            Pattern::Slider => "Slider heads",
            Pattern::Spinner => "Spinners",
            Pattern::Isolated => "First note after a pause of 2+ beats",
        }
    }
}

/// Per-object context independent of the replay (rhythm, spacing, angle).
#[derive(Clone, Copy, Debug)]
pub struct ObjectContext {
    pub pattern: Pattern,
    /// ms since the previous object's start.
    pub gap: f64,
    /// Beat snap divisor relative to the timing point (e.g. 4.0 for 1/4).
    pub snap: f64,
    /// Distance from the previous object's end position (osu!px).
    pub spacing: f32,
    /// Angle prev→cur→next in degrees (180 = straight line, 0 = back and forth).
    pub angle: Option<f32>,
    /// Unit direction of travel into this object.
    pub direction: Vec2,
    pub bpm: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct HitSample {
    pub object: usize,
    pub time: f64,
    pub hit_time: f64,
    pub error: f64,
    pub judgement: Judgement,
    pub offset: Vec2,
    /// Offset along the direction of travel (positive = overshoot), osu!px.
    pub along: f32,
    /// Offset perpendicular to the direction of travel, osu!px.
    pub perp: f32,
    pub key: Key,
    pub pattern: Pattern,
    /// ms the cursor rested inside the circle before the click.
    pub arrival_lead: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct TimingStats {
    pub count: usize,
    pub mean: f64,
    pub median: f64,
    pub stddev: f64,
    /// stddev × 10 in map time (what osu! shows in-game).
    pub ur: f64,
    pub early: usize,
    pub late: usize,
}

impl TimingStats {
    pub fn from_errors(errors: &[f64]) -> Self {
        if errors.is_empty() {
            return Self::default();
        }
        let n = errors.len() as f64;
        let mean = errors.iter().sum::<f64>() / n;
        let var = errors.iter().map(|e| (e - mean).powi(2)).sum::<f64>() / n;
        let mut sorted = errors.to_vec();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let median = sorted[sorted.len() / 2];
        Self {
            count: errors.len(),
            mean,
            median,
            stddev: var.sqrt(),
            ur: var.sqrt() * 10.0,
            early: errors.iter().filter(|&&e| e < 0.0).count(),
            late: errors.iter().filter(|&&e| e > 0.0).count(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct PatternStats {
    pub pattern: Option<Pattern>,
    pub objects: usize,
    pub n300: usize,
    pub n100: usize,
    pub n50: usize,
    pub misses: usize,
    pub timing: TimingStats,
    pub mean_aim_error: f32,
    pub mean_along: f32,
}

impl PatternStats {
    pub fn accuracy(&self) -> f64 {
        let total = self.n300 + self.n100 + self.n50 + self.misses;
        if total == 0 {
            return 1.0;
        }
        (300 * self.n300 + 100 * self.n100 + 50 * self.n50) as f64 / (300 * total) as f64
    }
}

#[derive(Clone, Debug, Default)]
pub struct BucketStats {
    pub label: String,
    pub hits: usize,
    pub misses: usize,
    pub mean_aim_error: f32,
    pub mean_along: f32,
    pub timing: TimingStats,
}

#[derive(Clone, Debug, Default)]
pub struct KeyStats {
    pub presses: [usize; 4],
    /// Hold durations (ms) per key.
    pub holds: [Vec<f64>; 4],
    /// Fraction of consecutive stream notes hit with alternating keys.
    pub stream_alternation: Option<f64>,
    /// Action presses that didn't land on any object (outside breaks/spinners).
    pub stray_clicks: usize,
    /// (time, presses per second) over a sliding 1s window.
    pub kps: Vec<(f64, f64)>,
    pub max_kps: f64,
    /// Press-interval minus expected-interval for consecutive stream notes (negative = rushing).
    pub stream_rhythm_errors: Vec<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct CursorStats {
    /// (time, speed px/ms) per frame, lightly smoothed.
    pub speed: Vec<(f64, f64)>,
    pub total_distance: f64,
    pub mean_speed: f64,
    pub max_speed: f64,
    pub frame_intervals: Vec<f64>,
    pub median_frame_interval: f64,
}

#[derive(Clone, Debug)]
pub struct SectionStats {
    pub start: f64,
    pub end: f64,
    pub timing: TimingStats,
    pub accuracy: f64,
    pub misses: usize,
    pub mean_aim_error: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MistakeKind {
    Miss,
    Ok,
    Meh,
    SliderBreak,
    SliderEnd,
}

impl MistakeKind {
    pub fn label(self) -> &'static str {
        match self {
            MistakeKind::Miss => "Miss",
            MistakeKind::Ok => "100",
            MistakeKind::Meh => "50",
            MistakeKind::SliderBreak => "Slider break",
            MistakeKind::SliderEnd => "Slider end",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Mistake {
    pub object: usize,
    pub time: f64,
    pub kind: MistakeKind,
    pub detail: String,
    pub pattern: Pattern,
}

#[derive(Clone, Debug)]
pub struct Analysis {
    pub sim: Simulation,
    pub contexts: Vec<ObjectContext>,
    pub hits: Vec<HitSample>,
    pub timing: TimingStats,
    /// UR adjusted for rate ("cv. UR"), equals `timing.ur` without rate changes.
    pub converted_ur: f64,
    pub patterns: Vec<PatternStats>,
    pub distance_buckets: Vec<BucketStats>,
    pub angle_buckets: Vec<BucketStats>,
    pub keys: KeyStats,
    pub cursor: CursorStats,
    pub sections: Vec<SectionStats>,
    pub mistakes: Vec<Mistake>,
    /// (time, accuracy so far)
    pub accuracy_timeline: Vec<(f64, f64)>,
    /// (time, combo)
    pub combo_timeline: Vec<(f64, u32)>,
    pub mean_offset: Vec2,
    pub mean_along: f32,
    pub mean_perp: f32,
    pub mean_aim_error: f32,
    pub mean_arrival_lead: Option<f64>,
    /// Differences between our simulation and the counts stored in the replay.
    pub sim_matches_replay: bool,
    /// Star rating, attributes and strains (with the replay's mods).
    pub difficulty: crate::difficulty::Difficulty,
    pub pp: crate::difficulty::performance::Performance,
    /// pp with misses, dropped slider ends and tick misses turned into hits and full combo.
    pub pp_fc: crate::difficulty::performance::Performance,
    pub sliders: super::technique::SliderTechnique,
    pub reaction: super::technique::Reaction,
    /// Hit errors by rhythm change.
    pub rhythm: Vec<super::technique::RhythmRow>,
    pub tapping: super::technique::Tapping,
}

pub fn object_contexts(beatmap: &Beatmap, map: &PlayableBeatmap) -> Vec<ObjectContext> {
    let objs = &map.objects;
    let radius = map.difficulty.radius;
    let mut out: Vec<ObjectContext> = Vec::with_capacity(objs.len());
    for (i, o) in objs.iter().enumerate() {
        let beat = beatmap.timing_point_at(o.start_time).map(|t| t.beat_length).unwrap_or(500.0);
        let (gap, spacing, direction) = if i > 0 {
            let p = &objs[i - 1];
            let dir = (o.pos - p.end_pos).normalized();
            (o.start_time - p.start_time, p.end_pos.distance(o.pos), dir)
        } else {
            (f64::INFINITY, 0.0, Vec2::ZERO)
        };
        let angle = if i > 0 && i + 1 < objs.len() {
            let a = objs[i - 1].end_pos - o.pos;
            let b = objs[i + 1].pos - o.end_pos;
            if a.length() > 1.0 && b.length() > 1.0 {
                Some((a.dot(b) / (a.length() * b.length())).clamp(-1.0, 1.0).acos().to_degrees())
            } else {
                None
            }
        } else {
            None
        };
        let snap = if gap.is_finite() && gap > 0.0 { beat / gap } else { 0.0 };
        out.push(ObjectContext { pattern: Pattern::Isolated, gap, snap, spacing, angle, direction, bpm: 60000.0 / beat });
    }
    // Pattern classification with run detection for fast rhythms.
    // Object i follows i-1 at 1/3 snap or faster (neither is a spinner).
    let fast_flags: Vec<bool> = (0..objs.len())
        .map(|i| i > 0 && out[i].snap >= 2.9 && objs[i - 1].kind != ObjectKind::Spinner && objs[i].kind != ObjectKind::Spinner)
        .collect();
    let fast = |i: usize| fast_flags[i];
    let mut i = 0;
    while i < objs.len() {
        if fast(i) || (i + 1 < objs.len() && fast(i + 1)) {
            let start = i;
            let mut end = i;
            while end + 1 < objs.len() && fast(end + 1) {
                end += 1;
            }
            let len = end - start + 1;
            let pat = if len >= 5 { Pattern::Stream } else { Pattern::Burst };
            for c in out.iter_mut().take(end + 1).skip(start) {
                c.pattern = pat;
            }
            i = end + 1;
            continue;
        }
        let ctx = &mut out[i];
        ctx.pattern = match objs[i].kind {
            ObjectKind::Spinner => Pattern::Spinner,
            _ if !ctx.gap.is_finite() || ctx.snap < 0.5 => Pattern::Isolated,
            ObjectKind::Slider => Pattern::Slider,
            ObjectKind::Circle if ctx.spacing > radius * 2.5 => Pattern::Jump,
            ObjectKind::Circle => Pattern::LowSpacing,
        };
        i += 1;
    }
    // Sliders inside streams still count as sliders for the slider row.
    for (c, o) in out.iter_mut().zip(objs) {
        if o.kind == ObjectKind::Slider && !matches!(c.pattern, Pattern::Stream | Pattern::Burst | Pattern::Isolated) {
            c.pattern = Pattern::Slider;
        }
    }
    out
}

fn arrival_lead(frames: &[ReplayFrame], centre: Vec2, radius: f32, hit_time: f64) -> Option<f64> {
    let end = frames.partition_point(|f| f.time <= hit_time);
    if end == 0 {
        return None;
    }
    let mut entered = None;
    for f in frames[..end].iter().rev() {
        if hit_time - f.time > 1500.0 {
            break;
        }
        if Vec2::new(f.x, f.y).distance(centre) <= radius {
            entered = Some(f.time);
        } else {
            break;
        }
    }
    entered.map(|t| hit_time - t)
}

pub fn analyse(beatmap: &Beatmap, map: &PlayableBeatmap, replay: &Replay) -> Analysis {
    let frames = &replay.frames;
    let sim = simulate(map, frames, super::judge::Ruleset::for_replay(replay));
    let contexts = object_contexts(beatmap, map);
    let d = map.difficulty;
    let objs = &map.objects;

    // ---- hit samples --------------------------------------------------------------------
    let mut hits = Vec::new();
    for r in &sim.results {
        let Some(h) = r.hit.filter(|h| h.judgement != Judgement::Miss) else { continue };
        let ctx = contexts[r.index];
        let (along, perp) = if ctx.direction.length() > 0.5 && ctx.spacing > d.radius * 0.5 {
            (h.offset.dot(ctx.direction), h.offset.dot(ctx.direction.perp()))
        } else {
            (0.0, 0.0)
        };
        hits.push(HitSample {
            object: r.index,
            time: objs[r.index].start_time,
            hit_time: h.time,
            error: h.error,
            judgement: h.judgement,
            offset: h.offset,
            along,
            perp,
            key: h.key,
            pattern: ctx.pattern,
            arrival_lead: arrival_lead(frames, objs[r.index].pos, d.radius, h.time),
        });
    }
    let errors: Vec<f64> = hits.iter().map(|h| h.error).collect();
    let timing = TimingStats::from_errors(&errors);
    let converted_ur = timing.ur / replay.mods.rate;

    let n_hits = hits.len().max(1) as f32;
    let mean_offset = hits.iter().fold(Vec2::ZERO, |a, h| a + h.offset) / n_hits;
    let directional: Vec<&HitSample> = hits.iter().filter(|h| h.along != 0.0 || h.perp != 0.0).collect();
    let nd = directional.len().max(1) as f32;
    let mean_along = directional.iter().map(|h| h.along).sum::<f32>() / nd;
    let mean_perp = directional.iter().map(|h| h.perp).sum::<f32>() / nd;
    let mean_aim_error = hits.iter().map(|h| h.offset.length()).sum::<f32>() / n_hits;
    let leads: Vec<f64> = hits.iter().filter_map(|h| h.arrival_lead).collect();
    let mean_arrival_lead = if leads.is_empty() { None } else { Some(leads.iter().sum::<f64>() / leads.len() as f64) };

    // ---- per pattern ----------------------------------------------------------------------
    let mut patterns: Vec<PatternStats> = Pattern::ALL.iter().map(|&p| PatternStats { pattern: Some(p), ..Default::default() }).collect();
    for r in &sim.results {
        let ps = &mut patterns[Pattern::ALL.iter().position(|&p| p == contexts[r.index].pattern).unwrap()];
        ps.objects += 1;
        match r.judgement {
            Judgement::Great => ps.n300 += 1,
            Judgement::Ok => ps.n100 += 1,
            Judgement::Meh => ps.n50 += 1,
            Judgement::Miss => ps.misses += 1,
        }
    }
    for ps in &mut patterns {
        let hs: Vec<&HitSample> = hits.iter().filter(|h| Some(h.pattern) == ps.pattern).collect();
        ps.timing = TimingStats::from_errors(&hs.iter().map(|h| h.error).collect::<Vec<_>>());
        if !hs.is_empty() {
            ps.mean_aim_error = hs.iter().map(|h| h.offset.length()).sum::<f32>() / hs.len() as f32;
            ps.mean_along = hs.iter().map(|h| h.along).sum::<f32>() / hs.len() as f32;
        }
    }

    // ---- distance / angle buckets --------------------------------------------------------
    let bucket = |label: String, pred: &dyn Fn(usize) -> bool| -> BucketStats {
        let hs: Vec<&HitSample> = hits.iter().filter(|h| pred(h.object)).collect();
        let misses = sim.results.iter().filter(|r| r.judgement == Judgement::Miss && r.kind == ObjectKind::Circle && pred(r.index)).count();
        let n = hs.len().max(1) as f32;
        BucketStats {
            label,
            hits: hs.len(),
            misses,
            mean_aim_error: hs.iter().map(|h| h.offset.length()).sum::<f32>() / n,
            mean_along: hs.iter().map(|h| h.along).sum::<f32>() / n,
            timing: TimingStats::from_errors(&hs.iter().map(|h| h.error).collect::<Vec<_>>()),
        }
    };
    let r = d.radius;
    let dist_edges = [0.0, 1.0, 2.5, 4.0, 6.0, f32::INFINITY];
    let distance_buckets: Vec<BucketStats> = dist_edges
        .windows(2)
        .map(|w| {
            let label = if w[1].is_infinite() { format!("> {:.0}px", w[0] * r) } else { format!("{:.0}–{:.0}px", w[0] * r, w[1] * r) };
            bucket(label, &|i| {
                let s = contexts[i].spacing;
                i > 0 && s >= w[0] * r && s < w[1] * r && objs[i].kind == ObjectKind::Circle
            })
        })
        .collect();
    let angle_edges = [0.0f32, 45.0, 90.0, 135.0, 180.1];
    let angle_buckets: Vec<BucketStats> = angle_edges
        .windows(2)
        .map(|w| {
            bucket(format!("{:.0}°–{:.0}°", w[0], w[1].min(180.0)), &|i| {
                let c = contexts[i];
                c.pattern == Pattern::Jump && c.angle.is_some_and(|a| a >= w[0] && a < w[1])
            })
        })
        .collect();

    // ---- keys ------------------------------------------------------------------------------
    let mut keys = KeyStats::default();
    let breaks = &beatmap.breaks;
    let in_quiet_time = |t: f64| {
        breaks.iter().any(|&(s, e)| t >= s && t <= e)
            || objs.iter().any(|o| o.kind == ObjectKind::Spinner && t >= o.start_time - 200.0 && t <= o.end_time)
            || t < map.first_time() - 1000.0
            || t > map.last_time() + 500.0
    };
    for c in &sim.clicks {
        keys.presses[c.key.index()] += 1;
        if c.release_time.is_finite() {
            keys.holds[c.key.index()].push(c.release_time - c.time);
        }
        if c.action_press && c.outcome == ClickOutcome::Nothing && !in_quiet_time(c.time) {
            keys.stray_clicks += 1;
        }
    }
    let stream_hits: Vec<&HitSample> = hits.iter().filter(|h| matches!(h.pattern, Pattern::Stream | Pattern::Burst)).collect();
    let mut alt = 0usize;
    let mut pairs = 0usize;
    for w in stream_hits.windows(2) {
        if w[1].object == w[0].object + 1 {
            pairs += 1;
            let key_side = |k: Key| matches!(k, Key::K1 | Key::M1);
            if key_side(w[0].key) != key_side(w[1].key) {
                alt += 1;
            }
            let expected = objs[w[1].object].start_time - objs[w[0].object].start_time;
            keys.stream_rhythm_errors.push((w[1].hit_time - w[0].hit_time) - expected);
        }
    }
    if pairs >= 4 {
        keys.stream_alternation = Some(alt as f64 / pairs as f64);
    }
    let press_times: Vec<f64> = sim.clicks.iter().filter(|c| c.action_press).map(|c| c.time).collect();
    if !press_times.is_empty() {
        let mut lo = 0;
        let step = 100.0;
        let mut t = press_times[0];
        let end = *press_times.last().unwrap();
        while t <= end {
            while lo < press_times.len() && press_times[lo] < t - 1000.0 {
                lo += 1;
            }
            let hi = press_times.partition_point(|&p| p <= t);
            let kps = (hi - lo) as f64;
            keys.max_kps = keys.max_kps.max(kps);
            keys.kps.push((t, kps));
            t += step;
        }
    }

    // ---- cursor ------------------------------------------------------------------------------
    let mut cursor = CursorStats::default();
    let (t0, t1) = (map.first_time() - 500.0, map.last_time() + 200.0);
    let mut prev: Option<&ReplayFrame> = None;
    let mut raw_speed = Vec::new();
    for f in frames.iter() {
        if let Some(p) = prev {
            let dt = f.time - p.time;
            if dt > 0.0 {
                let dist = Vec2::new(f.x, f.y).distance(Vec2::new(p.x, p.y)) as f64;
                cursor.frame_intervals.push(dt);
                if f.time >= t0 && f.time <= t1 {
                    cursor.total_distance += dist;
                }
                raw_speed.push((f.time, dist / dt));
            }
        }
        prev = Some(f);
    }
    // Smooth over a ~30ms window to tame frame-time jitter.
    let mut acc = 0.0;
    let mut window: std::collections::VecDeque<(f64, f64)> = Default::default();
    for &(t, s) in &raw_speed {
        window.push_back((t, s));
        acc += s;
        while window.len() > 1 && t - window.front().unwrap().0 > 30.0 {
            acc -= window.pop_front().unwrap().1;
        }
        let v = acc / window.len() as f64;
        cursor.max_speed = cursor.max_speed.max(v);
        cursor.speed.push((t, v));
    }
    let active = (t1 - t0).max(1.0);
    cursor.mean_speed = cursor.total_distance / active;
    if !cursor.frame_intervals.is_empty() {
        let mut fi = cursor.frame_intervals.clone();
        fi.sort_by(|a, b| a.total_cmp(b));
        cursor.median_frame_interval = fi[fi.len() / 2];
    }

    // ---- sections (fatigue) ------------------------------------------------------------------
    let n_sections = 4;
    let (s0, s1) = (map.first_time(), map.last_time());
    let len = ((s1 - s0) / n_sections as f64).max(1.0);
    let sections = (0..n_sections)
        .map(|k| {
            let (a, b) = (s0 + k as f64 * len, s0 + (k + 1) as f64 * len + if k == n_sections - 1 { 1.0 } else { 0.0 });
            let hs: Vec<&HitSample> = hits.iter().filter(|h| h.time >= a && h.time < b).collect();
            let rs: Vec<_> = sim.results.iter().filter(|r| objs[r.index].start_time >= a && objs[r.index].start_time < b).collect();
            let total = rs.len().max(1);
            let score: u32 = rs.iter().map(|r| r.judgement.score()).sum();
            SectionStats {
                start: a,
                end: b,
                timing: TimingStats::from_errors(&hs.iter().map(|h| h.error).collect::<Vec<_>>()),
                accuracy: if rs.is_empty() { 1.0 } else { score as f64 / (300 * total) as f64 },
                misses: rs.iter().filter(|r| r.judgement == Judgement::Miss).count(),
                mean_aim_error: if hs.is_empty() { 0.0 } else { hs.iter().map(|h| h.offset.length()).sum::<f32>() / hs.len() as f32 },
            }
        })
        .collect();

    // ---- mistakes ----------------------------------------------------------------------------
    let mut mistakes = Vec::new();
    for res in &sim.results {
        let o = &objs[res.index];
        let pattern = contexts[res.index].pattern;
        let detail = match (&res.miss_reason, res.hit) {
            (Some(MissReason::Aim { distance_from_edge, time_error }), _) => {
                format!("Aim: {:.0} px outside ({:+.0} ms)", distance_from_edge, time_error)
            }
            (Some(MissReason::TooEarly { time_error }), _) => format!("Too early: {:.0} ms", -time_error),
            (Some(MissReason::Notelock { blocking_object }), _) => format!("Notelocked by #{}", blocking_object + 1),
            (Some(MissReason::Skipped { by }), _) => format!("Skipped: #{} hit first", by + 1),
            (Some(reason), _) => reason.label().to_string(),
            (None, Some(h)) => format!("{:+.1} ms · {:.0} px", h.error, h.offset.length()),
            (None, None) => String::new(),
        };
        let kind = match res.judgement {
            Judgement::Miss => Some(MistakeKind::Miss),
            Judgement::Meh => Some(MistakeKind::Meh),
            Judgement::Ok => Some(MistakeKind::Ok),
            Judgement::Great => None,
        };
        if let Some(kind) = kind {
            let detail = if let Some(s) = &res.slider {
                let dropped: Vec<&str> = s
                    .nested
                    .iter()
                    .filter(|n| !n.hit)
                    .map(|n| match n.kind {
                        NestedKind::Tick => "tick",
                        NestedKind::Repeat => "repeat",
                        NestedKind::LegacyLastTick => "end",
                    })
                    .collect();
                let head = if s.head_hit { "" } else { "head missed; " };
                format!("{head}dropped: {} ({}/{})", if dropped.is_empty() { "-".into() } else { dropped.join(", ") }, s.hits(), s.total())
            } else {
                detail
            };
            mistakes.push(Mistake { object: res.index, time: o.start_time, kind, detail, pattern });
        }
        if let Some(s) = &res.slider {
            if res.judgement != Judgement::Miss && s.broke_combo() {
                let at = s.nested.iter().find(|n| !n.hit && n.kind != NestedKind::LegacyLastTick).map(|n| n.time).unwrap_or(o.start_time);
                let reason = if !s.head_hit { "slider head missed".to_string() } else { "left the follow circle / released".into() };
                mistakes.push(Mistake { object: res.index, time: at, kind: MistakeKind::SliderBreak, detail: format!("Combo broken: {reason}"), pattern });
            } else if s.end_missed() && !s.broke_combo() {
                let end = s.nested.iter().find(|n| n.kind == NestedKind::LegacyLastTick).unwrap();
                mistakes.push(Mistake {
                    object: res.index,
                    time: end.time,
                    kind: MistakeKind::SliderEnd,
                    detail: format!("Slider end dropped ({:.0}px from ball)", end.cursor_distance),
                    pattern,
                });
            }
        }
    }
    mistakes.sort_by(|a, b| a.time.total_cmp(&b.time));

    // ---- timelines ---------------------------------------------------------------------------
    let mut accuracy_timeline = Vec::new();
    let mut combo_timeline = Vec::new();
    let (mut score, mut count) = (0u64, 0u64);
    for e in &sim.events {
        combo_timeline.push((e.time, e.combo_after));
        if let super::judge::EventKind::Object(j) = e.kind {
            score += j.score() as u64;
            count += 1;
            accuracy_timeline.push((e.time, score as f64 / (300 * count) as f64));
        }
    }

    let sim_matches_replay = sim.counts.n300 == replay.count_300 as u32
        && sim.counts.n100 == replay.count_100 as u32
        && sim.counts.n50 == replay.count_50 as u32
        && sim.counts.miss == replay.count_miss as u32;

    let difficulty = crate::difficulty::calculate(map, &replay.mods);
    let (play, fc) = crate::difficulty::score_states(replay, &difficulty.attributes);
    let pp = crate::difficulty::performance::calculate(&difficulty.attributes, &play, &replay.mods, &map.difficulty);
    let pp_fc = crate::difficulty::performance::calculate(&difficulty.attributes, &fc, &replay.mods, &map.difficulty);

    let sliders = super::technique::sliders(map, &sim, frames);
    let reaction = super::technique::reaction(map, &sim, frames);
    let rhythm = super::technique::rhythm(map, &contexts, &hits);
    let tapping = super::technique::tapping(map, &sim, &keys, &hits, &contexts, frames);

    Analysis {
        sliders,
        reaction,
        rhythm,
        tapping,
        difficulty,
        pp,
        pp_fc,
        sim,
        contexts,
        hits,
        timing,
        converted_ur,
        patterns,
        distance_buckets,
        angle_buckets,
        keys,
        cursor,
        sections,
        mistakes,
        accuracy_timeline,
        combo_timeline,
        mean_offset,
        mean_along,
        mean_perp,
        mean_aim_error,
        mean_arrival_lead,
        sim_matches_replay,
    }
}

/// Rolling mean / UR over the previous `window` hits, evaluated at every hit.
pub fn rolling_timing(hits: &[HitSample], window: usize) -> Vec<(f64, f64, f64)> {
    let window = window.max(2);
    let mut out = Vec::with_capacity(hits.len());
    for i in 0..hits.len() {
        let lo = (i + 1).saturating_sub(window);
        let errs: Vec<f64> = hits[lo..=i].iter().map(|h| h.error).collect();
        let s = TimingStats::from_errors(&errs);
        out.push((hits[i].time, s.mean, s.ur));
    }
    out
}

/// Cursor position/buttons helper re-exported for UI code.
pub fn cursor_state(frames: &[ReplayFrame], time: f64) -> (Vec2, crate::osu::osr::Buttons) {
    cursor_at(frames, time)
}

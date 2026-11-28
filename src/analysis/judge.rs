//! Replay judgement simulation.
//!
//! The simulation re-derives every judgement from the raw input so the app can explain *why* each
//! hit/miss happened (aim, timing, notelock, slider break, ...). Two rule sets are supported:
//! osu!stable (also lazer with the Classic mod) and lazer's own rules. See AGENTS.md for details.

use crate::osu::beatmap::{AppliedDifficulty, HitObject, MISS_WINDOW, NestedKind, ObjectKind, PlayableBeatmap};
use crate::osu::osr::{Buttons, ReplayFrame};
use crate::osu::vec2::Vec2;

/// Maximum spinner speed osu!stable allows (~477 RPM), in radians per ms.
const MAX_SPIN_RAD_PER_MS: f64 = 477.0 * std::f64::consts::TAU / 60000.0;

/// Which game's judgement rules to apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Ruleset {
    /// osu!stable, and osu!lazer with the Classic mod.
    #[default]
    Stable,
    /// osu!lazer without the Classic mod: slider heads have accuracy, ticks and tails give combo,
    /// start-time ordered note lock.
    Lazer,
}

impl Ruleset {
    pub fn for_replay(replay: &crate::osu::osr::Replay) -> Self {
        if replay.is_lazer && !replay.mods.classic { Ruleset::Lazer } else { Ruleset::Stable }
    }

    pub fn label(self) -> &'static str {
        match self {
            Ruleset::Stable => "stable rules",
            Ruleset::Lazer => "lazer rules",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Judgement {
    Great,
    Ok,
    Meh,
    Miss,
}

impl Judgement {
    pub fn score(self) -> u32 {
        match self {
            Judgement::Great => 300,
            Judgement::Ok => 100,
            Judgement::Meh => 50,
            Judgement::Miss => 0,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Judgement::Great => "300",
            Judgement::Ok => "100",
            Judgement::Meh => "50",
            Judgement::Miss => "Miss",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    K1,
    K2,
    M1,
    M2,
}

impl Key {
    pub const ALL: [Key; 4] = [Key::K1, Key::K2, Key::M1, Key::M2];

    pub fn label(self) -> &'static str {
        match self {
            Key::K1 => "K1",
            Key::K2 => "K2",
            Key::M1 => "M1",
            Key::M2 => "M2",
        }
    }

    pub fn index(self) -> usize {
        match self {
            Key::K1 => 0,
            Key::K2 => 1,
            Key::M1 => 2,
            Key::M2 => 3,
        }
    }

    pub fn held(self, b: Buttons) -> bool {
        match self {
            Key::K1 => b.k1(),
            Key::K2 => b.k2(),
            Key::M1 => b.m1(),
            Key::M2 => b.m2(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MissReason {
    /// No click near the object at all.
    NoClick,
    /// Clicked in time but the cursor was outside the circle (distance from the edge in osu!px).
    Aim { distance_from_edge: f32, time_error: f64 },
    /// Clicked inside the circle but earlier than the 50 window (within 400ms).
    TooEarly { time_error: f64 },
    /// Click was ignored because an earlier object was still pending (notelock).
    Notelock { blocking_object: usize },
    /// Slider head missed but the rest of the slider was judged.
    SliderHead,
    /// A slider tick/repeat was dropped (slider break) — only for sliders whose overall result is a miss.
    SliderBreak,
    /// Spinner not completed in time.
    SpinnerIncomplete { progress: f32 },
    /// lazer: a later note was hit first, which forcefully missed this one.
    Skipped { by: usize },
}

impl MissReason {
    pub fn label(&self) -> &'static str {
        match self {
            MissReason::NoClick => "No click",
            MissReason::Aim { .. } => "Aim miss",
            MissReason::TooEarly { .. } => "Clicked too early",
            MissReason::Notelock { .. } => "Notelocked",
            MissReason::SliderHead => "Slider head missed",
            MissReason::SliderBreak => "Slider break",
            MissReason::SpinnerIncomplete { .. } => "Spinner incomplete",
            MissReason::Skipped { .. } => "Skipped",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct HitInfo {
    pub time: f64,
    /// Hit time minus object start time (map time ms). Negative = early.
    pub error: f64,
    pub cursor: Vec2,
    /// Cursor minus circle centre.
    pub offset: Vec2,
    pub key: Key,
    pub judgement: Judgement,
}

#[derive(Clone, Copy, Debug)]
pub struct NestedResult {
    pub time: f64,
    pub kind: NestedKind,
    pub hit: bool,
    pub pos: Vec2,
    /// Distance of the cursor from the ball when checked.
    pub cursor_distance: f32,
}

#[derive(Clone, Debug, Default)]
pub struct SliderOutcome {
    pub head_hit: bool,
    pub nested: Vec<NestedResult>,
    /// Time intervals during which the slider was being tracked.
    pub tracking: Vec<(f64, f64)>,
}

impl SliderOutcome {
    pub fn hits(&self) -> usize {
        self.head_hit as usize + self.nested.iter().filter(|n| n.hit).count()
    }
    pub fn total(&self) -> usize {
        1 + self.nested.len()
    }
    /// A combo-breaking drop inside the slider (head, tick or repeat).
    pub fn broke_combo(&self) -> bool {
        !self.head_hit || self.nested.iter().any(|n| !n.hit && n.kind != NestedKind::LegacyLastTick)
    }
    pub fn end_missed(&self) -> bool {
        self.nested.iter().any(|n| !n.hit && n.kind == NestedKind::LegacyLastTick)
    }
}

#[derive(Clone, Debug, Default)]
pub struct SpinnerOutcome {
    pub rotations: f64,
    pub required: u32,
    /// (time, rpm in map time)
    pub rpm: Vec<(f64, f64)>,
    pub max_rpm: f64,
    pub avg_rpm: f64,
    /// lazer spinner ticks earned (small bonus) and bonus spins (large bonus).
    pub bonus_small: u32,
    pub bonus_large: u32,
}

#[derive(Clone, Debug)]
pub struct ObjectResult {
    pub index: usize,
    pub kind: ObjectKind,
    pub judgement: Judgement,
    /// When the final judgement happened.
    pub judged_at: f64,
    /// Circle / slider head hit details (if the head was clicked inside the 400ms window).
    pub hit: Option<HitInfo>,
    pub miss_reason: Option<MissReason>,
    pub combo_after: u32,
    pub slider: Option<SliderOutcome>,
    pub spinner: Option<SpinnerOutcome>,
}

impl ObjectResult {
    /// Hit error for UR purposes (circle or slider head that was hit inside the 50 window).
    pub fn timing_error(&self) -> Option<f64> {
        self.hit.filter(|h| h.judgement != Judgement::Miss).map(|h| h.error)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ClickOutcome {
    /// Hit (or early-missed) object `n`.
    Hit(usize),
    /// Click on object `n` was blocked by notelock.
    Notelocked(usize),
    /// Click landed on an object but outside its ±400ms window.
    Shaken(usize),
    /// Click did not touch any object.
    Nothing,
}

#[derive(Clone, Copy, Debug)]
pub struct Click {
    pub time: f64,
    pub release_time: f64,
    pub pos: Vec2,
    pub key: Key,
    pub frame: usize,
    pub outcome: ClickOutcome,
    /// True when this press started a new gameplay action (false for e.g. K1 pressed while M1 is held).
    pub action_press: bool,
}

/// A single point-in-time gameplay event, for timelines and live displays.
#[derive(Clone, Copy, Debug)]
pub enum EventKind {
    Object(Judgement),
    Nested { kind: NestedKind, hit: bool },
    SliderHead { hit: bool },
}

#[derive(Clone, Copy, Debug)]
pub struct GameEvent {
    pub time: f64,
    pub object: usize,
    pub pos: Vec2,
    pub kind: EventKind,
    pub combo_after: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Counts {
    pub n300: u32,
    pub n100: u32,
    pub n50: u32,
    pub miss: u32,
    pub max_combo: u32,
    pub slider_breaks: u32,
    pub slider_end_misses: u32,
    pub notelocks: u32,
    /// Slider ticks + repeats.
    pub tick_hits: u32,
    pub tick_misses: u32,
    /// Slider ends (stable: the legacy last tick).
    pub tail_hits: u32,
    pub tail_misses: u32,
    pub bonus_small: u32,
    pub bonus_large: u32,
}

impl Counts {
    pub fn accuracy(&self) -> f64 {
        let total = self.n300 + self.n100 + self.n50 + self.miss;
        if total == 0 {
            return 1.0;
        }
        (300.0 * self.n300 as f64 + 100.0 * self.n100 as f64 + 50.0 * self.n50 as f64) / (300.0 * total as f64)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Simulation {
    pub results: Vec<ObjectResult>,
    pub clicks: Vec<Click>,
    /// All events sorted by time.
    pub events: Vec<GameEvent>,
    pub counts: Counts,
    pub ruleset: Ruleset,
}

impl Simulation {
    /// Counts and combo as of `time` (events at or before `time`).
    pub fn state_at(&self, time: f64) -> (Counts, u32) {
        let mut c = Counts::default();
        let mut combo = 0;
        for e in self.events.iter().take_while(|e| e.time <= time) {
            combo = e.combo_after;
            c.max_combo = c.max_combo.max(combo);
            if let EventKind::Object(j) = e.kind {
                match j {
                    Judgement::Great => c.n300 += 1,
                    Judgement::Ok => c.n100 += 1,
                    Judgement::Meh => c.n50 += 1,
                    Judgement::Miss => c.miss += 1,
                }
            }
        }
        (c, combo)
    }

    /// Index of the first event after `time`.
    pub fn event_index_after(&self, time: f64) -> usize {
        self.events.partition_point(|e| e.time <= time)
    }
}

/// Cursor state at an arbitrary time (linear interpolation of position, buttons of the previous frame).
pub fn cursor_at(frames: &[ReplayFrame], time: f64) -> (Vec2, Buttons) {
    if frames.is_empty() {
        return (Vec2::new(256.0, 192.0), Buttons(0));
    }
    let i = frames.partition_point(|f| f.time <= time);
    if i == 0 {
        let f = frames[0];
        return (Vec2::new(f.x, f.y), Buttons(0));
    }
    let a = frames[i - 1];
    if i >= frames.len() {
        return (Vec2::new(a.x, a.y), a.buttons);
    }
    let b = frames[i];
    let span = b.time - a.time;
    let t = if span > 0.0 { ((time - a.time) / span) as f32 } else { 0.0 };
    (Vec2::new(a.x, a.y).lerp(Vec2::new(b.x, b.y), t), a.buttons)
}

#[derive(Clone, Copy, PartialEq)]
enum HeadState {
    Pending,
    Hit,
    Missed,
}

/// Circle / slider-head state built while replaying the input in time order.
struct HeadPhase {
    head: Vec<HeadState>,
    judged_at: Vec<f64>,
    hit_info: Vec<Option<HitInfo>>,
    early_miss_error: Vec<Option<f64>>,
    notelocked_by: Vec<Option<usize>>,
    skipped_by: Vec<Option<usize>>,
    clicks: Vec<Click>,
}

/// What a single action press did.
struct PressResult {
    outcome: ClickOutcome,
    judgement: Option<Judgement>,
    blocker: Option<usize>,
}

fn result_for(d: &AppliedDifficulty, offset: f64) -> Option<Judgement> {
    let a = offset.abs();
    if a <= d.window_300 {
        Some(Judgement::Great)
    } else if a <= d.window_100 {
        Some(Judgement::Ok)
    } else if a <= d.window_50 {
        Some(Judgement::Meh)
    } else if a <= MISS_WINDOW {
        Some(Judgement::Miss)
    } else {
        None
    }
}

pub fn simulate(map: &PlayableBeatmap, frames: &[ReplayFrame], ruleset: Ruleset) -> Simulation {
    let objs = &map.objects;
    let d = map.difficulty;
    let n = objs.len();
    let HeadPhase { head, judged_at: head_judged_at, hit_info, early_miss_error, notelocked_by, skipped_by, clicks } = run_heads(map, frames, ruleset);

    // ---- Assemble per-object results -------------------------------------------------------
    let mut results = Vec::with_capacity(n);
    let mut events: Vec<GameEvent> = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        let mut res = ObjectResult {
            index: i,
            kind: o.kind,
            judgement: Judgement::Miss,
            judged_at: o.end_time,
            hit: hit_info[i],
            miss_reason: None,
            combo_after: 0,
            slider: None,
            spinner: None,
        };
        let head_judgement = if head[i] == HeadState::Hit { hit_info[i].map(|h| h.judgement).unwrap_or(Judgement::Miss) } else { Judgement::Miss };
        match o.kind {
            ObjectKind::Circle => {
                res.judgement = head_judgement;
                res.judged_at = head_judged_at[i];
                events.push(GameEvent { time: res.judged_at, object: i, pos: o.pos, kind: EventKind::Object(res.judgement), combo_after: 0 });
            }
            ObjectKind::Slider => {
                let head_hit = head[i] == HeadState::Hit;
                let mut outcome = match ruleset {
                    Ruleset::Stable => simulate_slider(o, d.radius, frames),
                    Ruleset::Lazer => simulate_slider_lazer(o, &d, frames, head_hit, head_judged_at[i], hit_info[i].map(|h| h.key)),
                };
                outcome.head_hit = head_hit;
                events.push(GameEvent { time: head_judged_at[i], object: i, pos: o.pos, kind: EventKind::SliderHead { hit: outcome.head_hit }, combo_after: 0 });
                for nr in &outcome.nested {
                    events.push(GameEvent { time: nr.time, object: i, pos: nr.pos, kind: EventKind::Nested { kind: nr.kind, hit: nr.hit }, combo_after: 0 });
                }
                match ruleset {
                    Ruleset::Stable => {
                        let (hits, total) = (outcome.hits(), outcome.total());
                        res.judgement = if hits == total {
                            Judgement::Great
                        } else if hits * 2 >= total {
                            Judgement::Ok
                        } else if hits > 0 {
                            Judgement::Meh
                        } else {
                            Judgement::Miss
                        };
                        res.judged_at = o.end_time;
                        events.push(GameEvent { time: o.end_time, object: i, pos: o.end_pos, kind: EventKind::Object(res.judgement), combo_after: 0 });
                    }
                    Ruleset::Lazer => {
                        // The head carries the accuracy judgement; the slider itself only scores via its parts.
                        res.judgement = head_judgement;
                        res.judged_at = head_judged_at[i];
                        events.push(GameEvent { time: res.judged_at, object: i, pos: o.pos, kind: EventKind::Object(res.judgement), combo_after: 0 });
                    }
                }
                res.slider = Some(outcome);
            }
            ObjectKind::Spinner => {
                let outcome = match ruleset {
                    Ruleset::Stable => simulate_spinner(o.start_time, o.end_time, o.spins_required, frames),
                    Ruleset::Lazer => simulate_spinner_lazer(o, &d, frames),
                };
                let progress = if o.spins_required == 0 { 1.0 } else { outcome.rotations / o.spins_required as f64 };
                res.judgement = if progress >= 1.0 {
                    Judgement::Great
                } else if progress > 0.9 {
                    Judgement::Ok
                } else if progress > 0.75 {
                    Judgement::Meh
                } else {
                    Judgement::Miss
                };
                if res.judgement == Judgement::Miss {
                    res.miss_reason = Some(MissReason::SpinnerIncomplete { progress: progress as f32 });
                }
                res.judged_at = o.end_time;
                events.push(GameEvent { time: o.end_time, object: i, pos: o.pos, kind: EventKind::Object(res.judgement), combo_after: 0 });
                res.spinner = Some(outcome);
            }
        }
        results.push(res);
    }

    // Miss reasons for circles / slider heads.
    for i in 0..n {
        let o = &objs[i];
        if o.kind == ObjectKind::Spinner || head[i] == HeadState::Hit {
            continue;
        }
        let reason = if let Some(err) = early_miss_error[i] {
            MissReason::TooEarly { time_error: err }
        } else if let Some(blocker) = notelocked_by[i] {
            MissReason::Notelock { blocking_object: blocker }
        } else if let Some(by) = skipped_by[i] {
            MissReason::Skipped { by }
        } else {
            // Closest click (in time) inside the hit window that didn't hit anything else.
            let window = d.window_50;
            let candidate = clicks
                .iter()
                .filter(|c| {
                    let off_target = match c.outcome {
                        ClickOutcome::Nothing | ClickOutcome::Shaken(_) => true,
                        // Clicked a different note that was notelocked: the cursor wasn't on this one.
                        ClickOutcome::Notelocked(j) => j != i,
                        ClickOutcome::Hit(_) => false,
                    };
                    c.action_press && off_target && (c.time - o.start_time).abs() <= window
                })
                .min_by(|a, b| (a.time - o.start_time).abs().total_cmp(&(b.time - o.start_time).abs()));
            match candidate {
                Some(c) => MissReason::Aim { distance_from_edge: (c.pos.distance(o.pos) - d.radius).max(0.0), time_error: c.time - o.start_time },
                None => MissReason::NoClick,
            }
        };
        let r = &mut results[i];
        if o.kind == ObjectKind::Circle || r.judgement == Judgement::Miss {
            r.miss_reason = Some(reason);
        } else {
            // Slider still judged, but the head was dropped (stable rules only).
            r.miss_reason = Some(MissReason::SliderHead);
        }
    }
    for r in &mut results {
        if r.judgement == Judgement::Miss && r.kind == ObjectKind::Slider && r.miss_reason.is_none() {
            r.miss_reason = Some(MissReason::SliderBreak);
        }
    }

    // ---- Combo and counts ---------------------------------------------------------------------
    events.sort_by(|a, b| a.time.total_cmp(&b.time).then(event_order(&a.kind).cmp(&event_order(&b.kind))));
    let mut combo = 0u32;
    let mut counts = Counts::default();
    for e in &mut events {
        match e.kind {
            EventKind::Object(j) => {
                match objs[e.object].kind {
                    ObjectKind::Circle | ObjectKind::Spinner => {
                        if j == Judgement::Miss {
                            combo = 0;
                        } else {
                            combo += 1;
                        }
                    }
                    // Slider combo comes from its head and nested events.
                    ObjectKind::Slider => {}
                }
                match j {
                    Judgement::Great => counts.n300 += 1,
                    Judgement::Ok => counts.n100 += 1,
                    Judgement::Meh => counts.n50 += 1,
                    Judgement::Miss => counts.miss += 1,
                }
                results[e.object].combo_after = combo;
            }
            EventKind::SliderHead { hit } => {
                if hit {
                    combo += 1
                } else {
                    combo = 0
                }
            }
            EventKind::Nested { kind, hit } => {
                let is_tail = kind == NestedKind::LegacyLastTick;
                match (is_tail, hit) {
                    (true, true) => counts.tail_hits += 1,
                    (true, false) => counts.tail_misses += 1,
                    (false, true) => counts.tick_hits += 1,
                    (false, false) => counts.tick_misses += 1,
                }
                if hit {
                    combo += 1;
                } else if !is_tail {
                    combo = 0;
                }
            }
        }
        e.combo_after = combo;
        counts.max_combo = counts.max_combo.max(combo);
    }
    for r in &results {
        if let Some(s) = &r.slider {
            if s.broke_combo() && r.judgement != Judgement::Miss {
                counts.slider_breaks += 1;
            }
            if s.end_missed() && !s.broke_combo() {
                counts.slider_end_misses += 1;
            }
        }
        if let Some(s) = &r.spinner {
            counts.bonus_small += s.bonus_small;
            counts.bonus_large += s.bonus_large;
        }
    }
    counts.notelocks = clicks.iter().filter(|c| matches!(c.outcome, ClickOutcome::Notelocked(_))).count() as u32;

    Simulation { results, clicks, events, counts, ruleset }
}

/// Replays the input in time order and judges every circle and slider head.
fn run_heads(map: &PlayableBeatmap, frames: &[ReplayFrame], ruleset: Ruleset) -> HeadPhase {
    let objs = &map.objects;
    let d = map.difficulty;
    let n = objs.len();
    let mut ph = HeadPhase {
        head: vec![HeadState::Pending; n],
        judged_at: vec![0.0; n],
        hit_info: vec![None; n],
        early_miss_error: vec![None; n],
        notelocked_by: vec![None; n],
        skipped_by: vec![None; n],
        clicks: Vec::new(),
    };
    let mut open_clicks: [Option<usize>; 4] = [None; 4];
    let mut first_pending = 0usize; // first object whose head may still be pending
    let mut prev_buttons = Buttons(0);

    for (fi, frame) in frames.iter().enumerate() {
        let t = frame.time;
        let pos = Vec2::new(frame.x, frame.y);

        // 1. Time out heads whose 50 window has passed.
        for i in first_pending..n {
            if objs[i].start_time + d.window_50 >= t {
                break;
            }
            if objs[i].kind != ObjectKind::Spinner && ph.head[i] == HeadState::Pending {
                ph.head[i] = HeadState::Missed;
                ph.judged_at[i] = objs[i].start_time + d.window_50;
            }
        }
        while first_pending < n && (objs[first_pending].kind == ObjectKind::Spinner || ph.head[first_pending] != HeadState::Pending) {
            first_pending += 1;
        }

        // 2. Key releases / presses.
        let b = frame.buttons;
        for key in Key::ALL {
            if key.held(prev_buttons)
                && !key.held(b)
                && let Some(ci) = open_clicks[key.index()].take()
            {
                ph.clicks[ci].release_time = t;
            }
        }
        let new_left = b.left() && !prev_buttons.left();
        let new_right = b.right() && !prev_buttons.right();
        for (pressed, key) in [(new_left, if b.k1() { Key::K1 } else { Key::M1 }), (new_right, if b.k2() { Key::K2 } else { Key::M2 })] {
            if !pressed {
                continue;
            }
            let press = match ruleset {
                Ruleset::Stable => press_stable(&mut ph, objs, &d, t, pos, first_pending),
                Ruleset::Lazer => press_lazer(&mut ph, objs, &d, t, pos, first_pending),
            };
            if let (ClickOutcome::Hit(i), Some(judgement)) = (press.outcome, press.judgement) {
                let o = &objs[i];
                ph.hit_info[i] = Some(HitInfo { time: t, error: t - o.start_time, cursor: pos, offset: pos - o.pos, key, judgement });
                if judgement == Judgement::Miss {
                    ph.early_miss_error[i] = Some(t - o.start_time);
                }
            }
            if let ClickOutcome::Notelocked(i) = press.outcome
                && ph.notelocked_by[i].is_none()
            {
                ph.notelocked_by[i] = press.blocker.or(Some(i.saturating_sub(1)));
            }
            ph.clicks.push(Click { time: t, release_time: f64::INFINITY, pos, key, frame: fi, outcome: press.outcome, action_press: true });
            // Keep a separate open click per physical key (both K1 and M1 may map to Left).
            open_clicks[key.index()] = Some(ph.clicks.len() - 1);
        }
        // Keys that became held without a new action press (e.g. K1 while M1 held) still need tracking for release.
        for key in Key::ALL {
            if key.held(b) && !key.held(prev_buttons) && open_clicks[key.index()].is_none() {
                // Not an action press: record as a "silent" click with Nothing outcome for key statistics.
                ph.clicks.push(Click { time: t, release_time: f64::INFINITY, pos, key, frame: fi, outcome: ClickOutcome::Nothing, action_press: false });
                open_clicks[key.index()] = Some(ph.clicks.len() - 1);
            }
        }
        prev_buttons = b;
    }
    // Remaining pending heads are misses.
    for i in 0..n {
        if objs[i].kind != ObjectKind::Spinner && ph.head[i] == HeadState::Pending {
            ph.head[i] = HeadState::Missed;
            ph.judged_at[i] = objs[i].start_time + d.window_50;
        }
    }
    ph
}

/// osu!stable click handling (`LegacyHitPolicy`).
fn press_stable(ph: &mut HeadPhase, objs: &[HitObject], d: &AppliedDifficulty, t: f64, pos: Vec2, first_pending: usize) -> PressResult {
    let radius_sq = d.radius * d.radius;
    let mut i = first_pending;
    while i < objs.len() {
        let o = &objs[i];
        if o.start_time - d.preempt > t {
            break; // not visible yet; later objects are even further away
        }
        if o.kind == ObjectKind::Spinner || ph.head[i] != HeadState::Pending || (pos - o.pos).length_sq() > radius_sq {
            i += 1;
            continue;
        }
        // If the previous (alive) object is stacked and not yet judged, the click passes through.
        if i > 0 {
            let prev = &objs[i - 1];
            let prev_alive = prev.start_time - d.preempt <= t;
            if prev_alive && prev.stack_height > 0 && !all_judged(i - 1, t, objs, &ph.head) {
                i += 1;
                continue;
            }
        }
        let Some(result) = result_for(d, t - o.start_time) else {
            return PressResult { outcome: ClickOutcome::Shaken(i), judgement: None, blocker: None };
        };
        // Notelock: an earlier, not fully judged object that ends >3ms before this one starts.
        for j in 0..i {
            let y = &objs[j];
            if y.start_time - d.preempt > t || all_judged(j, t, objs, &ph.head) {
                continue;
            }
            if y.end_time + 3.0 < o.start_time {
                let blocker = (0..i).find(|&j| !all_judged(j, t, objs, &ph.head));
                return PressResult { outcome: ClickOutcome::Notelocked(i), judgement: None, blocker };
            }
        }
        ph.head[i] = if result == Judgement::Miss { HeadState::Missed } else { HeadState::Hit };
        ph.judged_at[i] = t;
        return PressResult { outcome: ClickOutcome::Hit(i), judgement: Some(result), blocker: None };
    }
    PressResult { outcome: ClickOutcome::Nothing, judgement: None, blocker: None }
}

/// osu!lazer click handling (`StartTimeOrderedHitPolicy`): the earliest hovered, unjudged circle takes
/// the click. It is blocked only while the previous circle is unjudged *and* hasn't reached its start
/// time; a hit forcefully misses every earlier unjudged circle.
fn press_lazer(ph: &mut HeadPhase, objs: &[HitObject], d: &AppliedDifficulty, t: f64, pos: Vec2, first_pending: usize) -> PressResult {
    let radius_sq = d.radius * d.radius;
    let target = (first_pending..objs.len())
        .take_while(|&i| objs[i].start_time - d.preempt <= t)
        .find(|&i| objs[i].kind != ObjectKind::Spinner && ph.head[i] == HeadState::Pending && (pos - objs[i].pos).length_sq() <= radius_sq);
    let Some(i) = target else {
        return PressResult { outcome: ClickOutcome::Nothing, judgement: None, blocker: None };
    };
    let start = objs[i].start_time;
    let blocker = (0..i).rev().find(|&j| objs[j].kind != ObjectKind::Spinner && objs[j].start_time < start);
    if let Some(b) = blocker
        && ph.head[b] == HeadState::Pending
        && t < objs[b].start_time
    {
        return PressResult { outcome: ClickOutcome::Notelocked(i), judgement: None, blocker: Some(b) };
    }
    let Some(result) = result_for(d, t - start) else {
        return PressResult { outcome: ClickOutcome::Shaken(i), judgement: None, blocker: None };
    };
    ph.head[i] = if result == Judgement::Miss { HeadState::Missed } else { HeadState::Hit };
    ph.judged_at[i] = t;
    for j in 0..i {
        if objs[j].kind != ObjectKind::Spinner && ph.head[j] == HeadState::Pending && objs[j].start_time < start {
            ph.head[j] = HeadState::Missed;
            ph.judged_at[j] = t;
            ph.skipped_by[j] = Some(i);
        }
    }
    PressResult { outcome: ClickOutcome::Hit(i), judgement: Some(result), blocker: None }
}

fn event_order(k: &EventKind) -> u8 {
    match k {
        EventKind::SliderHead { .. } => 0,
        EventKind::Nested { .. } => 1,
        EventKind::Object(_) => 2,
    }
}

fn all_judged(j: usize, t: f64, objs: &[HitObject], head: &[HeadState]) -> bool {
    let o = &objs[j];
    match o.kind {
        ObjectKind::Circle => head[j] != HeadState::Pending,
        ObjectKind::Slider => head[j] != HeadState::Pending && t >= o.end_time,
        ObjectKind::Spinner => t >= o.end_time,
    }
}

fn simulate_slider(o: &HitObject, radius: f32, frames: &[ReplayFrame]) -> SliderOutcome {
    let s = o.slider.as_ref().expect("slider data");
    let follow = radius * 2.4;
    let mut out = SliderOutcome::default();
    let mut tracking = false;
    let mut track_start = 0.0;
    let begin = frames.partition_point(|f| f.time < o.start_time);
    let mut nested_iter = s.nested.iter().peekable();
    let mut fi = begin;
    let check = |tracking: bool, t: f64| -> (bool, f32, Vec2) {
        let (cursor, buttons) = cursor_at(frames, t);
        let ball = o.position_at(t);
        let dist = cursor.distance(ball);
        let r = if tracking { follow } else { radius };
        (buttons.any() && dist <= r, dist, ball)
    };
    loop {
        let next_frame_t = frames.get(fi).map(|f| f.time).filter(|&t| t <= o.end_time);
        let next_nested_t = nested_iter.peek().map(|nst| nst.time);
        match (next_frame_t, next_nested_t) {
            (None, None) => break,
            (Some(ft), nt) if nt.is_none_or(|nt| ft <= nt) => {
                let f = frames[fi];
                let ball = o.position_at(ft);
                let r = if tracking { follow } else { radius };
                let now = f.buttons.any() && Vec2::new(f.x, f.y).distance(ball) <= r;
                if now != tracking {
                    if now {
                        track_start = ft;
                    } else {
                        out.tracking.push((track_start, ft));
                    }
                    tracking = now;
                }
                fi += 1;
            }
            (_, Some(nt)) => {
                let ev = nested_iter.next().unwrap();
                let (hit, dist, ball) = check(tracking, nt);
                out.nested.push(NestedResult { time: nt, kind: ev.kind, hit, pos: ball, cursor_distance: dist });
            }
            (Some(_), None) => unreachable!(),
        }
    }
    if tracking {
        out.tracking.push((track_start, o.end_time));
    }
    out
}

fn simulate_spinner(start: f64, end: f64, required: u32, frames: &[ReplayFrame]) -> SpinnerOutcome {
    let centre = Vec2::new(256.0, 192.0);
    let mut total = 0.0f64;
    let mut rpm = Vec::new();
    let mut prev: Option<(f64, f32)> = None;
    let mut history: std::collections::VecDeque<(f64, f64)> = std::collections::VecDeque::new();
    let begin = frames.partition_point(|f| f.time < start);
    let mut max_rpm: f64 = 0.0;
    for f in frames[begin..].iter().take_while(|f| f.time <= end) {
        let angle = (Vec2::new(f.x, f.y) - centre).angle();
        if f.buttons.any() {
            if let Some((pt, pa)) = prev {
                let mut delta = (angle - pa) as f64;
                while delta > std::f64::consts::PI {
                    delta -= std::f64::consts::TAU;
                }
                while delta < -std::f64::consts::PI {
                    delta += std::f64::consts::TAU;
                }
                let dt = (f.time - pt).max(0.0);
                total += delta.abs().min(MAX_SPIN_RAD_PER_MS * dt);
            }
            prev = Some((f.time, angle));
        } else {
            prev = None;
        }
        history.push_back((f.time, total));
        while history.len() > 1 && f.time - history.front().unwrap().0 > 500.0 {
            history.pop_front();
        }
        if let Some(&(ht, hr)) = history.front() {
            let dt = f.time - ht;
            if dt > 50.0 {
                let r = (total - hr) / std::f64::consts::TAU / dt * 60000.0;
                max_rpm = max_rpm.max(r);
                rpm.push((f.time, r));
            }
        }
    }
    let rotations = total / std::f64::consts::TAU;
    let duration = (end - start).max(1.0);
    SpinnerOutcome { rotations, required, rpm, max_rpm, avg_rpm: rotations / duration * 60000.0, ..Default::default() }
}

/// lazer's `SliderEventGenerator.TAIL_LENIENCY`: the tail can be judged this early (ms, negative).
const TAIL_LENIENCY: f64 = -36.0;

/// lazer slider (`SliderInputManager`): ticks/repeats need tracking when reached, the tail needs
/// tracking at any point in its last 36ms. Nothing is judged before the head; when the head is hit
/// late, passed parts are hit if the cursor is still near all of them.
fn simulate_slider_lazer(o: &HitObject, d: &AppliedDifficulty, frames: &[ReplayFrame], head_hit: bool, head_t: f64, head_key: Option<Key>) -> SliderOutcome {
    let s = o.slider.as_ref().expect("slider data");
    let radius = d.radius;
    let follow = radius * 2.4;
    let end = o.end_time;
    let tail_from = end + TAIL_LENIENCY;
    let head_left = head_key.map(|k| matches!(k, Key::K1 | Key::M1));
    // The tail is the last nested event (LegacyLastTick in the beatmap model) but is due at the end.
    let due = |k: usize| if s.nested[k].kind == NestedKind::LegacyLastTick { end } else { s.nested[k].time };
    let count = s.nested.len();

    // Sample at every replay frame plus every moment something can be judged (positions are interpolated,
    // like lazer's replay playback).
    let from = o.start_time - d.preempt;
    let until = end.max(head_t);
    let lo = frames.partition_point(|f| f.time < from);
    let hi = frames.partition_point(|f| f.time <= until);
    let mut times: Vec<f64> = frames[lo..hi].iter().map(|f| f.time).collect();
    times.extend((0..count).map(due));
    times.extend([tail_from, end, head_t]);
    times.retain(|&t| t >= from && t <= until);
    times.sort_by(f64::total_cmp);
    times.dedup();

    let mut judged: Vec<Option<(bool, f64, f32)>> = vec![None; count];
    let mut out = SliderOutcome::default();
    let mut tracking = false;
    let mut track_start = 0.0;
    let mut accept_any: Option<f64> = None;
    let mut last_pressed = (false, false);
    let mut post_processed = false;

    for &t in &times {
        let (cursor, buttons) = cursor_at(frames, t);
        let ball = o.position_at(t);
        let dist = cursor.distance(ball);
        let head_judged = t >= head_t;
        let was_tracking = tracking;

        let mut update = |valid_pos: bool, judged: &[Option<(bool, f64, f32)>], tracking: &mut bool| {
            let head_action = if head_hit && head_judged { head_left } else { None };
            if head_action.is_none() {
                accept_any = None;
            }
            if let Some(left) = head_action
                && accept_any.is_none()
            {
                let other_held = if left { last_pressed.1 } else { last_pressed.0 };
                if !other_held {
                    accept_any = Some(t);
                }
            }
            let pressed = (buttons.left(), buttons.right());
            last_pressed = pressed;
            let restricted = head_action.filter(|_| accept_any.is_none_or(|ta| t <= ta));
            let valid_action = match restricted {
                Some(true) => pressed.0,
                Some(false) => pressed.1,
                None => pressed.0 || pressed.1,
            };
            let all_judged = head_judged && judged.iter().all(Option::is_some);
            *tracking = (!all_judged || t <= end) && valid_pos && valid_action;
        };

        if head_judged && !post_processed {
            post_processed = true;
            if head_hit && dist <= follow {
                // PostProcessHeadJudgement.
                let passed: Vec<usize> = (0..count).filter(|&k| judged[k].is_none()).take_while(|&k| due(k) <= t).collect();
                let all_in = passed.iter().all(|&k| cursor.distance(o.position_at(due(k))) <= follow);
                for k in passed {
                    judged[k] = Some((all_in, t, cursor.distance(o.position_at(due(k)))));
                }
                update(all_in || dist <= radius, &judged, &mut tracking);
            }
        }
        update(dist <= if tracking { follow } else { radius }, &judged, &mut tracking);

        if head_judged {
            for k in 0..count {
                if judged[k].is_some() {
                    continue;
                }
                if s.nested[k].kind == NestedKind::LegacyLastTick {
                    let ticks_done = judged[..k].iter().all(Option::is_some);
                    if t >= tail_from && ticks_done {
                        if tracking {
                            judged[k] = Some((true, t, dist));
                        } else if t >= end {
                            judged[k] = Some((false, t, dist));
                        }
                    }
                } else if t >= s.nested[k].time {
                    judged[k] = Some((tracking, t, dist));
                } else {
                    break;
                }
            }
        }

        if tracking != was_tracking {
            if tracking {
                track_start = t;
            } else {
                out.tracking.push((track_start, t));
            }
        }
    }
    if tracking {
        out.tracking.push((track_start, end));
    }
    out.nested = (0..count)
        .map(|k| {
            let (hit, time, cursor_distance) = judged[k].unwrap_or((false, due(k), f32::INFINITY));
            NestedResult { time, kind: s.nested[k].kind, hit, pos: o.position_at(due(k)), cursor_distance }
        })
        .collect();
    out
}

/// lazer's `SpinnerSpinHistory`: counts full spins in either direction without double-counting
/// back-and-forth wiggles.
#[derive(Default)]
struct SpinHistory {
    completed: u32,
    accumulated: f32,
    accumulated_at_completion: f32,
    current_max: f32,
}

impl SpinHistory {
    fn report(&mut self, delta: f32) {
        if delta == 0.0 {
            return;
        }
        self.accumulated += delta;
        let current = |h: &Self| h.accumulated - h.accumulated_at_completion;
        self.current_max = self.current_max.max(current(self).abs());
        while self.current_max >= 360.0 {
            let direction = current(self).signum();
            self.completed += 1;
            self.accumulated_at_completion += direction * 360.0;
            self.current_max = current(self).abs();
        }
    }

    /// Total rotation in degrees.
    fn total(&self) -> f32 {
        360.0 * self.completed as f32 + self.current_max
    }
}

/// lazer spinner: rotation while a button is held (no RPM cap, scaled by the playback rate), judged by
/// progress; each full spin past the requirement earns bonus ticks.
fn simulate_spinner_lazer(o: &HitObject, d: &AppliedDifficulty, frames: &[ReplayFrame]) -> SpinnerOutcome {
    let (start, end) = (o.start_time, o.end_time);
    let begin = frames.partition_point(|f| f.time < start - d.preempt);
    let rate = d.rate as f32;
    let mut history = SpinHistory::default();
    let mut last_angle: Option<f32> = None;
    let mut window: std::collections::VecDeque<(f64, f32)> = std::collections::VecDeque::new();
    let mut rpm = Vec::new();
    let mut max_rpm: f64 = 0.0;
    for f in frames[begin..].iter().take_while(|f| f.time < end) {
        let angle = -(f.x - 256.0).atan2(f.y - 192.0).to_degrees();
        let mut delta = last_angle.map(|l| angle - l).unwrap_or(0.0);
        if delta > 180.0 {
            delta -= 360.0;
        }
        if delta < -180.0 {
            delta += 360.0;
        }
        last_angle = Some(angle);
        let spinnable = f.time >= start && f.time < end;
        if spinnable && f.buttons.any() {
            history.report(delta * rate.abs());
        }
        if !spinnable {
            continue;
        }
        let total = history.total();
        window.push_back((f.time, total));
        while window.len() > 1 && f.time - window.front().unwrap().0 > 500.0 {
            window.pop_front();
        }
        if let Some(&(wt, wr)) = window.front() {
            let dt = f.time - wt;
            if dt > 50.0 {
                let r = (total - wr) as f64 / 360.0 / dt * 60000.0;
                max_rpm = max_rpm.max(r);
                rpm.push((f.time, r));
            }
        }
    }
    let rotations = history.total() as f64 / 360.0;
    let duration = (end - start).max(1.0);
    let required = o.spins_required;
    let max_rps = crate::osu::beatmap::difficulty_range(d.od as f64, 250.0, 380.0, 430.0) / 60.0;
    let max_bonus = ((max_rps * duration / 1000.0 + 0.0001) as i64 - required as i64 - 2).max(0) as u32;
    let spins = history.completed;
    SpinnerOutcome {
        rotations,
        required,
        rpm,
        max_rpm,
        avg_rpm: rotations / duration * 60000.0,
        bonus_small: spins.min(required + 2),
        bonus_large: spins.saturating_sub(required + 2).min(max_bonus),
    }
}

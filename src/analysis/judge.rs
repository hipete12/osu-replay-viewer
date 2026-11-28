//! Replay judgement simulation using osu!stable ("classic") rules.
//!
//! The simulation re-derives every judgement from the raw input so the app can explain *why* each
//! hit/miss happened (aim, timing, notelock, slider break, ...). See AGENTS.md for the rules used.

use crate::osu::beatmap::{MISS_WINDOW, NestedKind, ObjectKind, PlayableBeatmap};
use crate::osu::osr::{Buttons, ReplayFrame};
use crate::osu::vec2::Vec2;

/// Maximum spinner speed osu!stable allows (~477 RPM), in radians per ms.
const MAX_SPIN_RAD_PER_MS: f64 = 477.0 * std::f64::consts::TAU / 60000.0;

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

pub fn simulate(map: &PlayableBeatmap, frames: &[ReplayFrame]) -> Simulation {
    let objs = &map.objects;
    let d = map.difficulty;
    let n = objs.len();
    let mut head = vec![HeadState::Pending; n];
    let mut head_judged_at = vec![0.0f64; n];
    let mut hit_info: Vec<Option<HitInfo>> = vec![None; n];
    let mut early_miss_error: Vec<Option<f64>> = vec![None; n];
    let mut notelocked_by: Vec<Option<usize>> = vec![None; n];
    let mut clicks: Vec<Click> = Vec::new();
    let mut open_clicks: [Option<usize>; 4] = [None; 4];

    let result_for = |offset: f64| -> Option<Judgement> {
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
    };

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
            if objs[i].kind != ObjectKind::Spinner && head[i] == HeadState::Pending {
                head[i] = HeadState::Missed;
                head_judged_at[i] = objs[i].start_time + d.window_50;
            }
        }
        while first_pending < n && (objs[first_pending].kind == ObjectKind::Spinner || head[first_pending] != HeadState::Pending) {
            first_pending += 1;
        }

        // 2. Key releases / presses.
        let b = frame.buttons;
        for key in Key::ALL {
            let was = key.held(prev_buttons);
            let is = key.held(b);
            if was && !is
                && let Some(ci) = open_clicks[key.index()].take() {
                    clicks[ci].release_time = t;
                }
        }
        let new_left = b.left() && !prev_buttons.left();
        let new_right = b.right() && !prev_buttons.right();
        for (pressed, key) in [(new_left, if b.k1() { Key::K1 } else { Key::M1 }), (new_right, if b.k2() { Key::K2 } else { Key::M2 })] {
            if !pressed {
                continue;
            }
            let outcome = handle_click(t, pos, objs, &d, &mut head, &mut head_judged_at, first_pending, result_for, |i, judgement| {
                let o = &objs[i];
                hit_info[i] = Some(HitInfo { time: t, error: t - o.start_time, cursor: pos, offset: pos - o.pos, key, judgement });
                if judgement == Judgement::Miss {
                    early_miss_error[i] = Some(t - o.start_time);
                }
            });
            if let ClickOutcome::Notelocked(i) = outcome
                && notelocked_by[i].is_none() {
                    // Find the object that blocked it (first pending earlier object).
                    let blocker = (0..i).find(|&j| !all_judged(j, t, objs, &head));
                    notelocked_by[i] = blocker.or(Some(i.saturating_sub(1)));
                }
            clicks.push(Click { time: t, release_time: f64::INFINITY, pos, key, frame: fi, outcome, action_press: true });
            // Keep a separate open click per physical key (both K1 and M1 may map to Left).
            open_clicks[key.index()] = Some(clicks.len() - 1);
        }
        // Keys that became held without a new action press (e.g. K1 while M1 held) still need tracking for release.
        for key in Key::ALL {
            if key.held(b) && !key.held(prev_buttons) && open_clicks[key.index()].is_none() {
                // Not an action press: record as a "silent" click with Nothing outcome for key statistics.
                clicks.push(Click { time: t, release_time: f64::INFINITY, pos, key, frame: fi, outcome: ClickOutcome::Nothing, action_press: false });
                open_clicks[key.index()] = Some(clicks.len() - 1);
            }
        }
        prev_buttons = b;
    }
    // Remaining pending heads are misses.
    for i in 0..n {
        if objs[i].kind != ObjectKind::Spinner && head[i] == HeadState::Pending {
            head[i] = HeadState::Missed;
            head_judged_at[i] = objs[i].start_time + d.window_50;
        }
    }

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
        match o.kind {
            ObjectKind::Circle => {
                res.judgement = if head[i] == HeadState::Hit { hit_info[i].map(|h| h.judgement).unwrap_or(Judgement::Miss) } else { Judgement::Miss };
                res.judged_at = head_judged_at[i];
                events.push(GameEvent { time: res.judged_at, object: i, pos: o.pos, kind: EventKind::Object(res.judgement), combo_after: 0 });
            }
            ObjectKind::Slider => {
                let mut outcome = simulate_slider(o, map.difficulty.radius, frames);
                outcome.head_hit = head[i] == HeadState::Hit;
                events.push(GameEvent { time: head_judged_at[i], object: i, pos: o.pos, kind: EventKind::SliderHead { hit: outcome.head_hit }, combo_after: 0 });
                for nr in &outcome.nested {
                    events.push(GameEvent { time: nr.time, object: i, pos: nr.pos, kind: EventKind::Nested { kind: nr.kind, hit: nr.hit }, combo_after: 0 });
                }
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
                res.slider = Some(outcome);
            }
            ObjectKind::Spinner => {
                let outcome = simulate_spinner(o.start_time, o.end_time, o.spins_required, frames);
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
            // Slider still judged, but the head was dropped.
            r.miss_reason = Some(MissReason::SliderHead);
            let _ = reason;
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
                if hit {
                    combo += 1;
                } else if kind != NestedKind::LegacyLastTick {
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
    }
    counts.notelocks = clicks.iter().filter(|c| matches!(c.outcome, ClickOutcome::Notelocked(_))).count() as u32;

    Simulation { results, clicks, events, counts }
}

fn event_order(k: &EventKind) -> u8 {
    match k {
        EventKind::SliderHead { .. } => 0,
        EventKind::Nested { .. } => 1,
        EventKind::Object(_) => 2,
    }
}

fn all_judged(j: usize, t: f64, objs: &[crate::osu::beatmap::HitObject], head: &[HeadState]) -> bool {
    let o = &objs[j];
    match o.kind {
        ObjectKind::Circle => head[j] != HeadState::Pending,
        ObjectKind::Slider => head[j] != HeadState::Pending && t >= o.end_time,
        ObjectKind::Spinner => t >= o.end_time,
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_click(
    t: f64,
    pos: Vec2,
    objs: &[crate::osu::beatmap::HitObject],
    d: &crate::osu::beatmap::AppliedDifficulty,
    head: &mut [HeadState],
    head_judged_at: &mut [f64],
    first_pending: usize,
    result_for: impl Fn(f64) -> Option<Judgement>,
    mut on_hit: impl FnMut(usize, Judgement),
) -> ClickOutcome {
    let radius_sq = d.radius * d.radius;
    let mut i = first_pending;
    while i < objs.len() {
        let o = &objs[i];
        if o.start_time - d.preempt > t {
            break; // not visible yet; later objects are even further away
        }
        if o.kind == ObjectKind::Spinner || head[i] != HeadState::Pending || (pos - o.pos).length_sq() > radius_sq {
            i += 1;
            continue;
        }
        // LegacyHitPolicy: if the previous (alive) object is stacked and not yet judged, the click passes through.
        if i > 0 {
            let prev = &objs[i - 1];
            let prev_alive = prev.start_time - d.preempt <= t;
            if prev_alive && prev.stack_height > 0 && !all_judged(i - 1, t, objs, head) {
                i += 1;
                continue;
            }
        }
        let Some(result) = result_for(t - o.start_time) else {
            return ClickOutcome::Shaken(i);
        };
        // Notelock: an earlier, not fully judged object that ends >3ms before this one starts.
        for j in 0..i {
            let y = &objs[j];
            if y.start_time - d.preempt > t || all_judged(j, t, objs, head) {
                continue;
            }
            if y.end_time + 3.0 < o.start_time {
                return ClickOutcome::Notelocked(i);
            }
        }
        head[i] = if result == Judgement::Miss { HeadState::Missed } else { HeadState::Hit };
        head_judged_at[i] = t;
        on_hit(i, result);
        return ClickOutcome::Hit(i);
    }
    ClickOutcome::Nothing
}

fn simulate_slider(o: &crate::osu::beatmap::HitObject, radius: f32, frames: &[ReplayFrame]) -> SliderOutcome {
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
    SpinnerOutcome { rotations, required, rpm, max_rpm, avg_rpm: rotations / duration * 60000.0 }
}

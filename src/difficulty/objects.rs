//! Port of lazer's `OsuDifficultyHitObject` (osu.Game.Rulesets.Osu/Difficulty/Preprocessing).

use crate::osu::beatmap::{HitObject, NestedKind, ObjectKind, PlayableBeatmap};
use crate::osu::vec2::Vec2;

pub const NORMALISED_RADIUS: f64 = 50.0;
pub const NORMALISED_DIAMETER: f64 = NORMALISED_RADIUS * 2.0;
pub const MIN_DELTA_TIME: f64 = 25.0;
const MAXIMUM_SLIDER_RADIUS: f32 = NORMALISED_RADIUS as f32 * 2.4;
const ASSUMED_SLIDER_RADIUS: f32 = NORMALISED_RADIUS as f32 * 1.8;
const TAIL_LENIENCY: f64 = -36.0;
pub const PREEMPT_MIN: f64 = 450.0;

/// A slider's nested object as lazer's difficulty calculator sees it (head, ticks, repeats, tail; sorted by time).
#[derive(Clone, Copy, Debug)]
pub struct Nested {
    pub time: f64,
    pub pos: Vec2,
    pub kind: NestedType,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NestedType {
    Head,
    Tick,
    Repeat,
    Tail,
}

/// Lazer's view of a slider's nested objects (the legacy last tick is not one of them).
pub fn nested_objects(o: &HitObject) -> Vec<Nested> {
    let Some(s) = &o.slider else { return Vec::new() };
    let mut v = vec![Nested { time: o.start_time, pos: o.pos, kind: NestedType::Head }];
    for n in &s.nested {
        let kind = match n.kind {
            NestedKind::Tick => NestedType::Tick,
            NestedKind::Repeat => NestedType::Repeat,
            NestedKind::LegacyLastTick => continue,
        };
        v.push(Nested { time: n.time, pos: o.pos + s.path.position_at(n.progress), kind });
    }
    v.push(Nested { time: o.end_time, pos: o.end_pos, kind: NestedType::Tail });
    v.sort_by(|a, b| a.time.total_cmp(&b.time));
    v
}

#[derive(Clone, Debug)]
pub struct DiffObject {
    pub index: usize,
    /// Index into `PlayableBeatmap::objects`.
    pub object: usize,
    pub kind: ObjectKind,
    /// Times are divided by the clock rate.
    pub start_time: f64,
    pub end_time: f64,
    pub delta_time: f64,
    pub adjusted_delta_time: f64,
    pub last_object_end_delta_time: f64,
    pub clock_rate: f64,
    /// Full width of the 300 window (2 × half-window) divided by the clock rate; 0 for spinners.
    pub hit_window_great: f64,
    /// Unscaled object timing (map time).
    pub raw_start_time: f64,
    pub raw_preempt: f64,
    pub raw_fade_in: f64,
    pub radius: f64,
    pub stacked_pos: Vec2,
    pub stacked_end_pos: Vec2,
    pub repeat_count: u32,
    pub nested: Vec<Nested>,

    pub jump_distance: f64,
    pub lazy_jump_distance: f64,
    pub minimum_jump_distance: f64,
    pub minimum_jump_time: f64,
    pub travel_distance: f64,
    pub travel_time: f64,
    pub lazy_end_position: Option<Vec2>,
    pub lazy_travel_distance: f64,
    pub lazy_travel_time: f64,
    pub angle: Option<f64>,
    pub normalised_vector_angle: Option<f64>,
}

impl DiffObject {
    pub fn is_slider(&self) -> bool {
        self.kind == ObjectKind::Slider
    }
    pub fn is_spinner(&self) -> bool {
        self.kind == ObjectKind::Spinner
    }
    pub fn preempt(&self) -> f64 {
        self.raw_preempt / self.clock_rate
    }
    pub fn small_circle_bonus(&self) -> f64 {
        (1.0 + (30.0 - self.radius) / 70.0).max(1.0)
    }
    pub fn overall_difficulty(&self) -> f64 {
        (79.5 - self.hit_window_great / 2.0) / 6.0
    }

    /// `OpacityAt` (time in map time, unscaled).
    pub fn opacity_at(&self, time: f64, hidden: bool) -> f64 {
        if time > self.raw_start_time {
            return 0.0;
        }
        let fade_in_start = self.raw_start_time - self.raw_preempt;
        let fade_in_duration = 400.0 * (self.raw_preempt / PREEMPT_MIN).min(1.0);
        let fade_in = ((time - fade_in_start) / fade_in_duration).clamp(0.0, 1.0);
        if hidden {
            let fade_out_start = self.raw_start_time - self.raw_preempt + self.raw_fade_in;
            let fade_out_duration = self.raw_preempt * 0.3;
            return fade_in.min(1.0 - ((time - fade_out_start) / fade_out_duration).clamp(0.0, 1.0));
        }
        fade_in
    }

    pub fn end_cursor_position(&self) -> Vec2 {
        self.lazy_end_position.unwrap_or(self.stacked_pos)
    }
}

/// `CalculateDoubleTapFeasibility`.
pub fn double_tap_feasibility(curr: &DiffObject, next: Option<&DiffObject>) -> f64 {
    let Some(next) = next else { return 0.0 };
    let curr_dt = curr.delta_time.max(1.0);
    let next_dt = next.delta_time.max(1.0);
    let delta_difference = (next_dt - curr_dt).abs();
    let speed_ratio = curr_dt / curr_dt.max(delta_difference);
    let window_ratio = (curr_dt / curr.hit_window_great).min(1.0).powi(5);
    let distance_factor = super::utils::reverse_lerp(curr.lazy_jump_distance, NORMALISED_DIAMETER, NORMALISED_RADIUS).powi(2);
    1.0 - speed_ratio.powf(distance_factor * (1.0 - window_ratio))
}

/// Builds difficulty objects for every object after the first.
pub fn create(map: &PlayableBeatmap, clock_rate: f64, hidden_fade_in: bool) -> Vec<DiffObject> {
    let d = &map.difficulty;
    let radius = d.radius as f64;
    let fade_in = if hidden_fade_in { d.preempt * 0.4 } else { 400.0 * (d.preempt / PREEMPT_MIN).min(1.0) };
    let mut objects: Vec<DiffObject> = Vec::with_capacity(map.objects.len());
    for i in 1..map.objects.len() {
        let (o, last) = (&map.objects[i], &map.objects[i - 1]);
        let delta_time = (o.start_time - last.start_time) / clock_rate;
        let start_time = o.start_time / clock_rate;
        let adjusted_delta_time = delta_time.max(MIN_DELTA_TIME);
        let last_object_end_delta_time = match objects.last() {
            Some(prev) => (start_time - prev.end_time).max(MIN_DELTA_TIME),
            None => adjusted_delta_time,
        };
        let mut obj = DiffObject {
            index: objects.len(),
            object: i,
            kind: o.kind,
            start_time,
            end_time: o.end_time / clock_rate,
            delta_time,
            adjusted_delta_time,
            last_object_end_delta_time,
            clock_rate,
            hit_window_great: if o.kind == ObjectKind::Spinner { 0.0 } else { 2.0 * d.window_300 / clock_rate },
            raw_start_time: o.start_time,
            raw_preempt: d.preempt,
            raw_fade_in: fade_in,
            radius,
            stacked_pos: o.pos,
            stacked_end_pos: o.end_pos,
            repeat_count: o.slider.as_ref().map_or(0, |s| s.span_count.saturating_sub(1)),
            nested: nested_objects(o),
            jump_distance: 0.0,
            lazy_jump_distance: 0.0,
            minimum_jump_distance: 0.0,
            minimum_jump_time: 0.0,
            travel_distance: 0.0,
            travel_time: 0.0,
            lazy_end_position: None,
            lazy_travel_distance: 0.0,
            lazy_travel_time: 0.0,
            angle: None,
            normalised_vector_angle: None,
        };
        compute_slider_cursor_position(&mut obj, o);
        set_distances(&mut obj, o, last, &objects, clock_rate);
        objects.push(obj);
    }
    objects
}

fn compute_slider_cursor_position(obj: &mut DiffObject, o: &HitObject) {
    let Some(s) = &o.slider else { return };
    let duration = o.end_time - o.start_time;
    let mut tracking_end_time = (o.start_time + duration + TAIL_LENIENCY).max(o.start_time + duration / 2.0);
    let mut nested = obj.nested.clone();
    let last_real_tick = nested.iter().rposition(|n| n.kind == NestedType::Tick);
    if let Some(k) = last_real_tick
        && nested[k].time > tracking_end_time
    {
        tracking_end_time = nested[k].time;
        let tick = nested.remove(k);
        nested.push(tick);
    }
    obj.lazy_travel_time = tracking_end_time - o.start_time;

    let mut end_time_min = obj.lazy_travel_time / s.span_duration;
    if end_time_min % 2.0 >= 1.0 {
        end_time_min = 1.0 - end_time_min % 1.0;
    } else {
        end_time_min %= 1.0;
    }
    let mut lazy_end = o.pos + s.path.position_at(end_time_min);
    let mut curr_cursor = o.pos;
    let scaling_factor = NORMALISED_RADIUS / obj.radius;

    for i in 1..nested.len() {
        let curr_obj = nested[i];
        let mut curr_movement = curr_obj.pos - curr_cursor;
        let mut curr_movement_length = scaling_factor * curr_movement.length() as f64;
        let mut required_movement = ASSUMED_SLIDER_RADIUS as f64;
        if i == nested.len() - 1 {
            let lazy_movement = lazy_end - curr_cursor;
            if lazy_movement.length() < curr_movement.length() {
                curr_movement = lazy_movement;
            }
            curr_movement_length = scaling_factor * curr_movement.length() as f64;
        } else if curr_obj.kind == NestedType::Repeat {
            required_movement = NORMALISED_RADIUS;
        }
        if curr_movement_length > required_movement {
            curr_cursor += curr_movement * ((curr_movement_length - required_movement) / curr_movement_length) as f32;
            curr_movement_length *= (curr_movement_length - required_movement) / curr_movement_length;
            obj.lazy_travel_distance += curr_movement_length;
        }
        if i == nested.len() - 1 {
            lazy_end = curr_cursor;
        }
    }
    obj.lazy_end_position = Some(lazy_end);
}

fn calculate_angle(current: Vec2, last: Vec2, last_last: Vec2) -> f64 {
    let v1 = last_last - last;
    let v2 = current - last;
    let dot = v1.dot(v2);
    let det = v1.x * v2.y - v1.y * v2.x;
    (det as f64).atan2(dot as f64).abs()
}

fn set_distances(obj: &mut DiffObject, o: &HitObject, last: &HitObject, prev: &[DiffObject], clock_rate: f64) {
    if obj.is_slider() {
        obj.travel_distance = obj.lazy_travel_distance * (obj.repeat_count as f64).powf(0.3).max(1.0);
        obj.travel_time = (obj.lazy_travel_time / clock_rate).max(MIN_DELTA_TIME);
    }
    obj.minimum_jump_time = obj.adjusted_delta_time;
    if o.kind == ObjectKind::Spinner || last.kind == ObjectKind::Spinner {
        return;
    }
    let scaling_factor = NORMALISED_RADIUS as f32 / obj.radius as f32;
    let last_obj = prev.last();
    let last_last_obj = if prev.len() >= 2 { prev.get(prev.len() - 2) } else { None };

    let mut last_cursor = last_obj.map_or(last.pos, |l| l.end_cursor_position());
    obj.jump_distance = ((last.pos - o.pos).length() * scaling_factor) as f64;
    obj.lazy_jump_distance = ((o.pos - last_cursor).length() * scaling_factor) as f64;
    obj.minimum_jump_distance = obj.lazy_jump_distance;

    if last.kind == ObjectKind::Slider
        && let Some(l) = last_obj
    {
        let last_travel_time = (l.lazy_travel_time / clock_rate).max(MIN_DELTA_TIME);
        obj.minimum_jump_time = (obj.adjusted_delta_time - last_travel_time).max(MIN_DELTA_TIME);
        let tail_jump_distance = (last.end_pos - o.pos).length() * scaling_factor;
        obj.minimum_jump_distance = (obj.lazy_jump_distance - (MAXIMUM_SLIDER_RADIUS - ASSUMED_SLIDER_RADIUS) as f64)
            .min((tail_jump_distance - MAXIMUM_SLIDER_RADIUS) as f64)
            .max(0.0);
    }

    if let (Some(l), Some(ll)) = (last_obj, last_last_obj)
        && !ll.is_spinner()
    {
        if l.is_slider() && l.travel_distance > 0.0 {
            last_cursor = l.stacked_pos;
        }
        let last_last_cursor = ll.end_cursor_position();
        let angle = calculate_angle(o.pos, last_cursor, last_last_cursor);

        // calculateSliderAngle
        let mut ll_cursor = last_last_cursor;
        let l_cursor = l.end_cursor_position();
        if l.is_slider() && l.travel_distance > 0.0 && l.nested.len() >= 2 {
            ll_cursor = l.nested[l.nested.len() - 2].pos;
        }
        let slider_angle = calculate_angle(o.pos, l_cursor, ll_cursor);

        let v = o.pos - last_cursor;
        obj.normalised_vector_angle = Some((v.y.abs() as f64).atan2(v.x.abs() as f64));
        obj.angle = Some(angle.min(slider_angle));
    }
}

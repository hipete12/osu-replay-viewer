//! Port of lazer's osu! difficulty evaluators (osu.Game.Rulesets.Osu/Difficulty/Evaluators).

use super::objects::{DiffObject, NORMALISED_DIAMETER, NORMALISED_RADIUS, double_tap_feasibility};
use super::utils::*;

fn prev<'a>(objs: &'a [DiffObject], cur: &DiffObject, skip: usize) -> Option<&'a DiffObject> {
    cur.index.checked_sub(skip + 1).and_then(|i| objs.get(i))
}

fn next<'a>(objs: &'a [DiffObject], cur: &DiffObject, skip: usize) -> Option<&'a DiffObject> {
    objs.get(cur.index + skip + 1)
}

fn deg(d: f64) -> f64 {
    d.to_radians()
}

// ---------------------------------------------------------------- Snap aim

fn calc_angle_wideness(angle: f64) -> f64 {
    smoothstep(angle, deg(40.0), deg(140.0))
}

pub fn calc_angle_acuteness(angle: f64) -> f64 {
    smoothstep(angle, deg(140.0), deg(40.0))
}

pub fn snap_aim(objs: &[DiffObject], cur: &DiffObject, with_sliders: bool) -> f64 {
    let Some(last) = prev(objs, cur, 0) else { return 0.0 };
    if cur.is_spinner() || cur.index <= 1 || last.is_spinner() {
        return 0.0;
    }
    const WIDE_ANGLE_MULTIPLIER: f64 = 9.67;
    const ACUTE_ANGLE_MULTIPLIER: f64 = 2.41;
    const SLIDER_MULTIPLIER: f64 = 1.5;
    const VELOCITY_CHANGE_MULTIPLIER: f64 = 0.9;
    const WIGGLE_MULTIPLIER: f64 = 1.02;
    let last2 = prev(objs, cur, 2);
    let radius = NORMALISED_RADIUS;
    let diameter = NORMALISED_DIAMETER;

    let curr_distance = if with_sliders { cur.lazy_jump_distance } else { cur.jump_distance };
    let mut curr_velocity = curr_distance / cur.adjusted_delta_time;
    if last.is_slider() && with_sliders {
        let slider_distance = last.lazy_travel_distance + cur.lazy_jump_distance;
        curr_velocity = curr_velocity.max(slider_distance / cur.adjusted_delta_time);
    }
    let prev_distance = if with_sliders { last.lazy_jump_distance } else { last.jump_distance };
    let prev_velocity = prev_distance / last.adjusted_delta_time;

    let mut snap = curr_velocity;
    snap *= vector_angle_repetition(objs, cur, last);

    if let (Some(curr_angle), Some(last_angle)) = (cur.angle, last.angle) {
        let velocity_influence = curr_velocity.min(prev_velocity);
        let mut acute_bonus = 0.0;
        let (a, b) = (cur.adjusted_delta_time, last.adjusted_delta_time);
        if a.max(b) < 1.25 * a.min(b) {
            acute_bonus = calc_angle_acuteness(curr_angle);
            acute_bonus *= 0.08 + 0.92 * (1.0 - acute_bonus.min(calc_angle_acuteness(last_angle).powi(3)));
            acute_bonus *= velocity_influence * smootherstep(ms_to_bpm(cur.adjusted_delta_time, 2.0), 300.0, 400.0) * smootherstep(curr_distance, 0.0, diameter * 2.0);
        }
        let mut wide_bonus = calc_angle_wideness(curr_angle);
        wide_bonus *= 0.25 + 0.75 * (1.0 - wide_bonus.min(calc_angle_wideness(last_angle).powi(3)));
        const WIDE_ANGLE_TIME_SCALE: f64 = 1.45;
        let mut wide_curr_velocity = curr_distance / cur.adjusted_delta_time.powf(WIDE_ANGLE_TIME_SCALE);
        let wide_prev_velocity = prev_distance / last.adjusted_delta_time.powf(WIDE_ANGLE_TIME_SCALE);
        if last.is_slider() && with_sliders {
            let slider_distance = last.lazy_travel_distance + cur.lazy_jump_distance;
            wide_curr_velocity = wide_curr_velocity.max(slider_distance / cur.adjusted_delta_time.powf(WIDE_ANGLE_TIME_SCALE));
        }
        wide_bonus *= wide_curr_velocity.min(wide_prev_velocity);
        if let Some(l2) = last2 {
            let distance = (l2.stacked_pos - last.stacked_pos).length();
            if distance < 1.0 {
                wide_bonus *= 1.0 - 0.55 * (1.0 - distance as f64);
            }
        }
        snap += (acute_bonus * ACUTE_ANGLE_MULTIPLIER).max(wide_bonus * WIDE_ANGLE_MULTIPLIER);

        let wiggle = velocity_influence
            * smootherstep(curr_distance, radius, diameter)
            * reverse_lerp(curr_distance, diameter * 3.0, diameter).powf(1.8)
            * smootherstep(curr_angle, deg(110.0), deg(60.0))
            * smootherstep(prev_distance, radius, diameter)
            * reverse_lerp(prev_distance, diameter * 3.0, diameter).powf(1.8)
            * smootherstep(last_angle, deg(110.0), deg(60.0));
        snap += wiggle * WIGGLE_MULTIPLIER;
    }

    if prev_velocity.max(curr_velocity) != 0.0 {
        if with_sliders {
            curr_velocity = curr_distance / cur.adjusted_delta_time;
        }
        let dist_ratio = smoothstep((prev_velocity - curr_velocity).abs() / prev_velocity.max(curr_velocity), 0.0, 1.0);
        let min_dt = cur.adjusted_delta_time.min(last.adjusted_delta_time);
        let max_dt = cur.adjusted_delta_time.max(last.adjusted_delta_time);
        let overlap_velocity_buff = (diameter * 1.25 / min_dt).min((prev_velocity - curr_velocity).abs());
        let mut velocity_change_bonus = overlap_velocity_buff * dist_ratio;
        velocity_change_bonus *= (min_dt / max_dt).powi(2);
        snap += velocity_change_bonus * VELOCITY_CHANGE_MULTIPLIER;
    }

    if cur.is_slider() && with_sliders {
        let slider_bonus = cur.travel_distance / cur.travel_time;
        snap += (if slider_bonus < 1.0 { slider_bonus } else { slider_bonus.powf(0.75) }) * SLIDER_MULTIPLIER;
    }

    snap *= cur.small_circle_bonus();
    snap *= 1.0 / (1.0 - 0.03f64.powf((cur.adjusted_delta_time / 1000.0).powf(0.65)));
    snap
}

fn vector_angle_repetition(objs: &[DiffObject], cur: &DiffObject, previous: &DiffObject) -> f64 {
    let (Some(curr_angle), Some(last_angle)) = (cur.angle, previous.angle) else { return 1.0 };
    const NOTE_LIMIT: usize = 6;
    const MAXIMUM_REPETITION_NERF: f64 = 0.15;
    const MAXIMUM_VECTOR_INFLUENCE: f64 = 0.5;
    let mut constant_angle_count = 0.0;
    for index in 0..NOTE_LIMIT {
        let Some(p) = prev(objs, cur, index) else { break };
        if cur.adjusted_delta_time.max(p.adjusted_delta_time) > 1.1 * cur.adjusted_delta_time.min(p.adjusted_delta_time) {
            break;
        }
        if let (Some(pa), Some(ca)) = (p.normalised_vector_angle, cur.normalised_vector_angle) {
            let angle_difference = (ca - pa).abs();
            constant_angle_count += (8.0 * deg(11.25).min(angle_difference)).cos();
        }
    }
    let vector_repetition = (0.5 / constant_angle_count).min(1.0).powi(2);
    let stack_factor = smootherstep(cur.lazy_jump_distance, 0.0, NORMALISED_DIAMETER);
    let angle_difference_adjusted = (2.0 * deg(45.0).min((curr_angle - last_angle).abs() * stack_factor)).cos();
    let base_nerf = 1.0 - MAXIMUM_REPETITION_NERF * calc_angle_acuteness(last_angle) * angle_difference_adjusted;
    (base_nerf + (1.0 - base_nerf) * vector_repetition * MAXIMUM_VECTOR_INFLUENCE * stack_factor).powi(2)
}

// ---------------------------------------------------------------- Agility

pub fn agility(objs: &[DiffObject], cur: &DiffObject) -> f64 {
    if cur.is_spinner() {
        return 0.0;
    }
    const DISTANCE_CAP: f64 = NORMALISED_DIAMETER * 1.2;
    let travel_distance = if cur.index > 0 { prev(objs, cur, 0).map_or(0.0, |p| p.lazy_travel_distance) } else { 0.0 };
    let distance = travel_distance + cur.lazy_jump_distance;
    let distance_scaled = distance.min(DISTANCE_CAP) / DISTANCE_CAP;
    let mut d = distance_scaled * 1000.0 / cur.adjusted_delta_time;
    d *= cur.small_circle_bonus().powf(1.5);
    d *= 1.0 / (1.0 - 0.2f64.powf(cur.adjusted_delta_time / 1000.0));
    d
}

// ---------------------------------------------------------------- Flow aim

fn overlap_factor(first: &DiffObject, second: &DiffObject) -> f64 {
    let r = first.radius;
    let distance = first.stacked_pos.distance(second.stacked_pos) as f64;
    (1.0 - ((distance - r).max(0.0) / r).powi(2)).clamp(0.0, 1.0)
}

pub fn flow_aim(objs: &[DiffObject], cur: &DiffObject, with_sliders: bool) -> f64 {
    let Some(last) = prev(objs, cur, 0) else { return 0.0 };
    if cur.is_spinner() || cur.index <= 1 || last.is_spinner() {
        return 0.0;
    }
    const VELOCITY_CHANGE_MULTIPLIER: f64 = 0.52;
    let last_last = prev(objs, cur, 1);
    let curr_distance = if with_sliders { cur.lazy_jump_distance } else { cur.jump_distance };
    let prev_distance = if with_sliders { last.lazy_jump_distance } else { last.jump_distance };
    let mut curr_velocity = curr_distance / cur.adjusted_delta_time;
    if last.is_slider() && with_sliders {
        let slider_distance = last.lazy_travel_distance + cur.lazy_jump_distance;
        curr_velocity = curr_velocity.max(slider_distance / cur.adjusted_delta_time);
    }
    let prev_velocity = prev_distance / last.adjusted_delta_time;

    let mut flow = curr_velocity;
    flow *= cur.small_circle_bonus().sqrt();
    let (a, b) = (cur.adjusted_delta_time, last.adjusted_delta_time);
    flow *= 1.0 + 0.25f64.min(((a.max(b) - a.min(b)) / 50.0).powi(4));

    if let (Some(ca), Some(la)) = (cur.angle, last.angle) {
        let angle_difference = (ca - la).abs();
        let adjusted = (angle_difference / 2.0).sin() * 180.0;
        let angular_velocity = adjusted / (cur.adjusted_delta_time * 0.1);
        flow *= 0.8 + (angular_velocity / 270.0).sqrt();
    }

    let mut overlapped_notes_weight = 1.0;
    if cur.index > 2
        && let Some(ll) = last_last
    {
        let o1 = overlap_factor(cur, last);
        let o2 = overlap_factor(cur, ll);
        let o3 = overlap_factor(last, ll);
        overlapped_notes_weight = 1.0 - o1 * o2 * o3;
    }

    if let Some(ca) = cur.angle {
        flow += curr_velocity * calc_angle_acuteness(ca) * overlapped_notes_weight;
    }

    if prev_velocity.max(curr_velocity) != 0.0 {
        if with_sliders {
            curr_velocity = curr_distance / cur.adjusted_delta_time;
        }
        let dist_ratio = smoothstep((prev_velocity - curr_velocity).abs() / prev_velocity.max(curr_velocity), 0.0, 1.0);
        let overlap_velocity_buff = (NORMALISED_DIAMETER * 1.25 / a.min(b)).min((prev_velocity - curr_velocity).abs());
        flow += overlap_velocity_buff * dist_ratio * overlapped_notes_weight * VELOCITY_CHANGE_MULTIPLIER;
    }

    if cur.is_slider() && with_sliders {
        flow += cur.travel_distance / cur.travel_time;
    }

    flow = flow.powf(1.45);
    flow * smootherstep(curr_distance, 0.0, NORMALISED_RADIUS)
}

// ---------------------------------------------------------------- Speed

pub fn speed(objs: &[DiffObject], cur: &DiffObject) -> f64 {
    if cur.is_spinner() {
        return 0.0;
    }
    const MIN_SPEED_BONUS: f64 = 200.0;
    const SPEED_BALANCING_FACTOR: f64 = 40.0;
    let mut strain_time = cur.adjusted_delta_time;
    let double_tap = 1.0 - double_tap_feasibility(cur, next(objs, cur, 0));
    strain_time /= ((strain_time / cur.hit_window_great) / 0.93).clamp(0.92, 1.0);
    let mut speed_bonus = 0.0;
    if ms_to_bpm(strain_time, 4.0) > MIN_SPEED_BONUS {
        speed_bonus = 0.75 * ((bpm_to_ms(MIN_SPEED_BONUS, 4.0) - strain_time) / SPEED_BALANCING_FACTOR).powi(2);
    }
    let mut d = (1.0 + speed_bonus) * 1000.0 / strain_time;
    d *= 1.0 / (1.0 - 0.3f64.powf(cur.adjusted_delta_time / 1000.0));
    d * double_tap
}

// ---------------------------------------------------------------- Rhythm

struct Island {
    delta: i64,
    delta_count: i64,
    occurrences: i64,
}

impl Island {
    fn new(delta: i64) -> Self {
        Island { delta: delta.max(super::objects::MIN_DELTA_TIME as i64), delta_count: 1, occurrences: 1 }
    }
    fn add_delta(&mut self, delta: i64) {
        if self.delta == i32::MAX as i64 {
            self.delta = delta.max(super::objects::MIN_DELTA_TIME as i64);
        }
        self.delta_count += 1;
    }
    fn is_similar_polarity(&self, other: &Island, epsilon: f64) -> bool {
        if self.delta_count <= 1 || other.delta_count <= 1 {
            return false;
        }
        ((self.delta - other.delta).abs() as f64) < epsilon && self.delta_count % 2 == other.delta_count % 2
    }
    fn almost_equals(&self, other: &Island, epsilon: f64) -> bool {
        ((self.delta - other.delta).abs() as f64) < epsilon && self.delta_count == other.delta_count
    }
}

fn rhythm_effective_difficulty(ratio: f64) -> f64 {
    let fraction = ratio - ratio.trunc();
    // SmoothstepBellCurve(x) with the default mean/width.
    let x = 0.5 - (fraction - 0.5).abs();
    let x = (x * 2.0).clamp(0.0, 1.0);
    1.0 + 26.0 * 0.5f64.min(x * x * (3.0 - 2.0 * x))
}

pub fn rhythm(objs: &[DiffObject], cur: &DiffObject) -> f64 {
    if cur.is_spinner() {
        return 0.0;
    }
    const HISTORY_TIME_MAX: f64 = 5000.0;
    const HISTORY_OBJECTS_MAX: usize = 32;
    const RHYTHM_OVERALL_MULTIPLIER: f64 = 0.95;
    const DELTA_MIN_VALUE: f64 = 1e-7;
    let mut rhythm_complexity_sum = 0.0;
    let eps = cur.hit_window_great * 0.3;

    // Islands are reference types in lazer: keep them in an arena and refer by index.
    let mut arena: Vec<Island> = vec![Island::new(i32::MAX as i64), Island::new(i32::MAX as i64)];
    let mut island = 0usize;
    let mut previous_island = 1usize;
    let mut islands: Vec<usize> = Vec::new();
    let mut start_difficulty = 0.0;
    let mut first_delta_switch = false;
    let historical_note_count = cur.index.min(HISTORY_OBJECTS_MAX);
    let mut rhythm_start = 0usize;
    while (rhythm_start as i64) < historical_note_count as i64 - 2 && prev(objs, cur, rhythm_start).is_some_and(|p| cur.start_time - p.start_time < HISTORY_TIME_MAX) {
        rhythm_start += 1;
    }
    let mut prev_obj = prev(objs, cur, rhythm_start);
    let mut prev_prev_obj = prev(objs, cur, rhythm_start + 1);

    for i in (1..=rhythm_start).rev() {
        let curr_obj = prev(objs, cur, i - 1).expect("history object");
        if curr_obj.is_spinner() {
            continue;
        }
        let (Some(p), Some(pp)) = (prev_obj, prev_prev_obj) else { break };
        let time_decay = (HISTORY_TIME_MAX - (cur.start_time - curr_obj.start_time)) / HISTORY_TIME_MAX;
        let note_decay = (historical_note_count - i) as f64 / historical_note_count as f64;
        let decay = note_decay.min(time_decay);
        let curr_delta = curr_obj.delta_time.max(DELTA_MIN_VALUE);
        let prev_delta = p.delta_time.max(DELTA_MIN_VALUE);
        let delta_difference = (prev_delta - curr_delta).abs();
        if arena[island].delta == i32::MAX as i64 {
            arena.push(Island::new(curr_delta as i64));
            island = arena.len() - 1;
        }
        let ratio = prev_delta.max(curr_delta) / prev_delta.min(curr_delta);
        let difference_multiplier = (2.0 - ratio / 8.0).clamp(0.0, 1.0);
        let window_penalty = ((delta_difference - eps) / eps).clamp(0.0, 1.0);
        let mut effective = rhythm_effective_difficulty(ratio) * window_penalty * difference_multiplier;

        if p.is_slider() {
            let lazy_end = curr_obj.minimum_jump_time;
            let lazy_ratio = lazy_end.max(curr_delta) / lazy_end.min(curr_delta);
            let real_end = curr_obj.last_object_end_delta_time;
            let real_ratio = real_end.max(curr_delta) / real_end.min(curr_delta);
            let slider_effective = rhythm_effective_difficulty(lazy_ratio).min(rhythm_effective_difficulty(real_ratio));
            effective = slider_effective.min(effective);
        }

        if delta_difference < eps {
            arena[island].add_delta(curr_delta as i64);
        }

        if first_delta_switch {
            if delta_difference > eps {
                if curr_obj.is_slider() {
                    effective *= 0.5;
                }
                if arena[island].is_similar_polarity(&arena[previous_island], eps) {
                    effective *= 0.5;
                }
                if pp.delta_time.max(DELTA_MIN_VALUE) > prev_delta + eps && prev_delta > curr_delta + eps {
                    effective *= 0.125;
                }
                if arena[previous_island].delta_count == arena[island].delta_count {
                    effective *= 0.5;
                }
                if prev_delta > curr_delta + eps {
                    effective *= 0.65;
                }
                let mut found = false;
                for &existing in &islands {
                    if arena[existing].almost_equals(&arena[island], eps) {
                        if arena[previous_island].almost_equals(&arena[island], eps) {
                            arena[existing].occurrences += 1;
                        }
                        let power = logistic(arena[island].delta as f64, 58.33, 0.24, 2.75);
                        let occ = arena[existing].occurrences as f64;
                        effective *= (3.0 / occ).min((1.0 / occ).powf(power));
                        found = true;
                        break;
                    }
                }
                if !found && arena[island].delta_count > 0 {
                    islands.push(island);
                }
                effective *= 1.0 - double_tap_feasibility(p, Some(curr_obj)) * 0.75;
                if arena[island].delta_count > 1 {
                    rhythm_complexity_sum += (effective * start_difficulty).sqrt() * decay;
                } else {
                    rhythm_complexity_sum += 0.7 * decay;
                }
                start_difficulty = effective;
                if prev_delta + eps < curr_delta {
                    first_delta_switch = false;
                }
                previous_island = island;
                arena.push(Island::new(curr_delta as i64));
                island = arena.len() - 1;
            }
        } else if prev_delta > curr_delta + eps {
            first_delta_switch = true;
            if curr_obj.is_slider() {
                effective *= 0.6;
            }
            if p.is_slider() {
                effective *= 0.6;
            }
            start_difficulty = effective;
            arena.push(Island::new(curr_delta as i64));
            island = arena.len() - 1;
        }

        prev_prev_obj = Some(p);
        prev_obj = Some(curr_obj);
    }

    rhythm_complexity_sum *= reverse_lerp(arena[island].delta_count as f64, 22.0, 3.0);
    (4.0 + rhythm_complexity_sum * RHYTHM_OVERALL_MULTIPLIER).sqrt() / 2.0
}

// ---------------------------------------------------------------- Reading

const READING_WINDOW_SIZE: f64 = 3000.0;
const DISTANCE_INFLUENCE_THRESHOLD: f64 = NORMALISED_DIAMETER * 1.5;

fn time_nerf_factor(delta_time: f64) -> f64 {
    (2.0 - delta_time / (READING_WINDOW_SIZE / 2.0)).clamp(0.0, 1.0)
}

pub fn reading(objs: &[DiffObject], cur: &DiffObject, hidden: bool) -> f64 {
    if cur.is_spinner() || cur.index == 0 {
        return 0.0;
    }
    let next_obj = next(objs, cur, 0);
    let velocity = (cur.lazy_jump_distance / cur.adjusted_delta_time).max(1.0);
    let current_density = current_visible_object_density(objs, cur);
    let past_influence = past_object_difficulty_influence(objs, cur);
    let constant_angle_nerf = constant_angle_nerf_factor(objs, cur);

    // Density difficulty.
    let mut future_influence = current_density.sqrt();
    if let Some(n) = next_obj {
        future_influence *= smootherstep(n.lazy_jump_distance, 15.0, DISTANCE_INFLUENCE_THRESHOLD);
    }
    let mut density = (past_influence + future_influence).powf(1.7) * 0.4 * constant_angle_nerf * velocity;
    density = (density - 2.5).max(0.0);
    density = density.powf(0.45) * 2.4;

    let hidden_difficulty = if hidden { hidden_difficulty(objs, cur, past_influence, current_density, velocity, constant_angle_nerf) } else { 0.0 };

    // Preempt difficulty.
    let preempt = cur.preempt();
    let mut preempt_difficulty = ((500.0 - preempt + (preempt - 500.0).abs()) / 2.0).powf(2.5) / 140000.0;
    preempt_difficulty *= constant_angle_nerf * velocity;

    let mut d = norm(1.5, &[preempt_difficulty, hidden_difficulty, density]);
    d *= 1.0 / (1.0 - 0.8f64.powf(cur.adjusted_delta_time / 1000.0));
    d
}

fn hidden_difficulty(objs: &[DiffObject], cur: &DiffObject, past_influence: f64, current_density: f64, velocity: f64, constant_angle_nerf: f64) -> f64 {
    const HIDDEN_MULTIPLIER: f64 = 0.28;
    let preempt_factor = cur.preempt().powf(2.2) * 0.01;
    let density_factor = (current_density + past_influence).powf(3.3) * 3.0;
    let mut h = (preempt_factor + density_factor) * constant_angle_nerf * velocity * 0.01;
    h = h.powf(0.4) * HIDDEN_MULTIPLIER;
    if let Some(p) = prev(objs, cur, 0)
        && cur.lazy_jump_distance == 0.0
        && cur.opacity_at(p.raw_start_time, true) == 0.0
        && p.start_time > cur.start_time - cur.preempt()
    {
        h += HIDDEN_MULTIPLIER * 2500.0 / cur.adjusted_delta_time.powf(1.5);
    }
    h
}

fn past_object_difficulty_influence(objs: &[DiffObject], cur: &DiffObject) -> f64 {
    let mut sum = 0.0;
    for i in 0..cur.index {
        let Some(o) = prev(objs, cur, i) else { break };
        if cur.start_time - o.start_time > READING_WINDOW_SIZE || o.start_time < cur.start_time - cur.preempt() {
            break;
        }
        let mut d = cur.opacity_at(o.raw_start_time, false);
        d *= smootherstep(o.lazy_jump_distance, 15.0, DISTANCE_INFLUENCE_THRESHOLD);
        d *= time_nerf_factor(cur.start_time - o.start_time);
        sum += d;
    }
    sum
}

fn current_visible_object_density(objs: &[DiffObject], cur: &DiffObject) -> f64 {
    let mut count = 0.0;
    let mut k = cur.index + 1;
    while let Some(o) = objs.get(k) {
        if o.start_time - cur.start_time > READING_WINDOW_SIZE || cur.start_time < o.start_time - o.preempt() {
            break;
        }
        count += o.opacity_at(cur.raw_start_time, false) * time_nerf_factor(o.start_time - cur.start_time);
        k += 1;
    }
    count
}

fn constant_angle_nerf_factor(objs: &[DiffObject], cur: &DiffObject) -> f64 {
    const MINIMUM_ANGLE_RELEVANCY_TIME: f64 = 2000.0;
    const MAXIMUM_ANGLE_RELEVANCY_TIME: f64 = 200.0;
    let mut count = 0.0;
    let mut index = 0;
    let mut current_time_gap = 0.0;
    let mut p0: &DiffObject = cur;
    let mut p1: Option<&DiffObject> = None;
    let mut p2: Option<&DiffObject> = None;
    while current_time_gap < MINIMUM_ANGLE_RELEVANCY_TIME {
        let Some(lo) = prev(objs, cur, index) else { break };
        let long_interval_factor = 1.0 - reverse_lerp(lo.adjusted_delta_time, MAXIMUM_ANGLE_RELEVANCY_TIME, MINIMUM_ANGLE_RELEVANCY_TIME);
        if let (Some(la), Some(ca)) = (lo.angle, cur.angle) {
            let angle_difference = (ca - la).abs();
            let mut alternating = std::f64::consts::PI;
            if let (Some(a0), Some(a1), Some(a2)) = (p0.angle, p1.and_then(|o| o.angle), p2.and_then(|o| o.angle)) {
                alternating = (a1 - la).abs() + (a2 - a0).abs();
                let mut weight = 1.0;
                weight *= reverse_lerp(la.min(a0) * 180.0 / std::f64::consts::PI, 20.0, 5.0);
                weight *= reverse_lerp(la.max(a0) * 180.0 / std::f64::consts::PI, 60.0, 120.0);
                alternating = lerp(std::f64::consts::PI, 0.1 * alternating, weight);
            }
            let stack_factor = smootherstep(lo.lazy_jump_distance, 0.0, NORMALISED_RADIUS);
            count += (3.0 * deg(30.0).min(angle_difference.min(alternating) * stack_factor)).cos() * long_interval_factor;
        }
        current_time_gap = cur.start_time - lo.start_time;
        index += 1;
        p2 = p1;
        p1 = Some(p0);
        p0 = lo;
    }
    (2.0 / count).clamp(0.2, 1.0)
}

// ---------------------------------------------------------------- Flashlight

pub fn flashlight(objs: &[DiffObject], cur: &DiffObject, hidden: bool) -> f64 {
    if cur.is_spinner() {
        return 0.0;
    }
    const MAX_OPACITY_BONUS: f64 = 0.4;
    const HIDDEN_BONUS: f64 = 0.2;
    const MIN_VELOCITY: f64 = 0.5;
    const SLIDER_MULTIPLIER: f64 = 1.3;
    const MIN_ANGLE_MULTIPLIER: f64 = 0.2;
    let scaling_factor = 52.0 / cur.radius;
    let mut small_dist_nerf = 1.0;
    let mut cumulative_strain_time = 0.0;
    let mut d = 0.0;
    let mut last = cur;
    let mut angle_repeat_count = 0.0;
    for i in 0..cur.index.min(10) {
        let Some(o) = prev(objs, cur, i) else { break };
        cumulative_strain_time += last.adjusted_delta_time;
        if !o.is_spinner() {
            let jump_distance = (cur.stacked_pos - o.stacked_end_pos).length() as f64;
            if i == 0 {
                small_dist_nerf = (jump_distance / 75.0).min(1.0);
            }
            let stack_nerf = ((o.lazy_jump_distance / scaling_factor) / 25.0).min(1.0);
            let opacity_bonus = 1.0 + MAX_OPACITY_BONUS * (1.0 - cur.opacity_at(o.raw_start_time, hidden));
            d += stack_nerf * opacity_bonus * scaling_factor * jump_distance / cumulative_strain_time;
            if let (Some(oa), Some(ca)) = (o.angle, cur.angle)
                && (oa - ca).abs() < 0.02
            {
                angle_repeat_count += (1.0 - 0.1 * i as f64).max(0.0);
            }
        }
        last = o;
    }
    d = (small_dist_nerf * d).powi(2);
    if hidden {
        d *= 1.0 + HIDDEN_BONUS;
    }
    d *= MIN_ANGLE_MULTIPLIER + (1.0 - MIN_ANGLE_MULTIPLIER) / (angle_repeat_count + 1.0);
    let mut slider_bonus = 0.0;
    if cur.is_slider() {
        let pixel_travel_distance = cur.lazy_travel_distance / scaling_factor;
        slider_bonus = (pixel_travel_distance / cur.travel_time - MIN_VELOCITY).max(0.0).powf(0.5);
        slider_bonus *= pixel_travel_distance;
        if cur.repeat_count > 0 {
            slider_bonus /= (cur.repeat_count + 1) as f64;
        }
    }
    d + slider_bonus * SLIDER_MULTIPLIER
}

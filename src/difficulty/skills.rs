//! Port of lazer's skill aggregation (`VariableLengthStrainSkill`, `HarmonicSkill`, `StrainSkill`) and the
//! osu! skills built on them (Aim, Speed, Reading, Flashlight).

use super::evaluators;
use super::objects::DiffObject;
use super::utils::{lerp, logistic};

fn count_top_weighted(values: &[f64], consistent_top: f64, midpoint: f64, multiplier: f64) -> f64 {
    values.iter().map(|&s| logistic(s / consistent_top, midpoint, multiplier, 1.1)).sum()
}

// ---------------------------------------------------------------- VariableLengthStrainSkill

#[derive(Clone, Copy, Debug)]
pub struct StrainPeak {
    pub value: f64,
    pub section_length: f64,
}

impl StrainPeak {
    fn new(value: f64, section_length: f64) -> Self {
        // C#'s Math.Round rounds half to even.
        StrainPeak { value, section_length: section_length.round_ties_even() }
    }
}

/// Inserts keeping `peaks` sorted by value, highest first.
fn add_in_place(peaks: &mut Vec<StrainPeak>, p: StrainPeak) {
    let i = peaks.partition_point(|x| x.value > p.value);
    peaks.insert(i, p);
}

struct VariableLength {
    decay_weight: f64,
    max_section_length: f64,
    current_section_peak: f64,
    current_section_begin: f64,
    current_section_end: f64,
    max_stored_length: f64,
    strain_peaks: Vec<StrainPeak>,
    total_length: f64,
    queued: std::collections::VecDeque<(f64, f64)>,
}

impl VariableLength {
    fn new() -> Self {
        let decay_weight = 0.9;
        VariableLength {
            decay_weight,
            max_section_length: 400.0,
            current_section_peak: 0.0,
            current_section_begin: 0.0,
            current_section_end: 0.0,
            max_stored_length: 11.0 / (1.0 - decay_weight),
            strain_peaks: Vec::new(),
            total_length: 0.0,
            queued: Default::default(),
        }
    }

    /// `strain_at` computes the object's strain; `initial(time)` the decayed strain at a section start.
    fn process(&mut self, cur: &DiffObject, strain_at: impl FnOnce() -> f64, initial: impl Fn(f64) -> f64) -> f64 {
        if cur.index == 0 {
            self.current_section_begin = cur.start_time;
            self.current_section_end = self.current_section_begin + self.max_section_length;
            self.current_section_peak = strain_at();
            return self.current_section_peak;
        }
        // backfillPeaks
        while cur.start_time > self.current_section_end {
            self.save_peak(self.current_section_end - self.current_section_begin);
            self.current_section_begin = self.current_section_end;
            if let Some((strain, start)) = self.queued.pop_front() {
                self.current_section_end = start + self.max_section_length;
                self.current_section_peak = initial(self.current_section_begin);
                self.current_section_peak = self.current_section_peak.max(strain);
            } else {
                self.current_section_end = self.current_section_begin + self.max_section_length;
                self.current_section_peak = initial(self.current_section_begin);
            }
        }
        let strain = strain_at();
        if strain > self.current_section_peak {
            self.queued.clear();
            self.save_peak(cur.start_time - self.current_section_begin);
            self.current_section_begin = cur.start_time;
            self.current_section_end = self.current_section_begin + self.max_section_length;
            self.current_section_peak = strain;
        } else {
            while self.queued.back().is_some_and(|q| q.0 < strain) {
                self.queued.pop_back();
            }
            self.queued.push_back((strain, cur.start_time));
        }
        strain
    }

    fn save_peak(&mut self, section_length: f64) {
        add_in_place(&mut self.strain_peaks, StrainPeak::new(self.current_section_peak, section_length));
        self.total_length += section_length;
        while self.total_length > self.max_stored_length * self.max_section_length {
            let Some(last) = self.strain_peaks.pop() else { break };
            self.total_length -= last.section_length;
        }
    }

    fn current_peaks(&self) -> Vec<StrainPeak> {
        let mut peaks = self.strain_peaks.clone();
        add_in_place(&mut peaks, StrainPeak::new(self.current_section_peak, self.current_section_end - self.current_section_begin));
        peaks
    }
}

// ---------------------------------------------------------------- Aim

pub struct Aim {
    pub include_sliders: bool,
    autopilot: bool,
    relax: bool,
    touch_device: bool,
    current_strain: f64,
    slider_strains: Vec<f64>,
    pub object_strains: Vec<f64>,
    sections: VariableLength,
}

impl Aim {
    pub fn new(include_sliders: bool, autopilot: bool, relax: bool, touch_device: bool) -> Self {
        Aim { include_sliders, autopilot, relax, touch_device, current_strain: 0.0, slider_strains: Vec::new(), object_strains: Vec::new(), sections: VariableLength::new() }
    }

    fn decay(ms: f64) -> f64 {
        0.2f64.powf(ms / 1000.0)
    }

    pub fn process(&mut self, objs: &[DiffObject], cur: &DiffObject) {
        // Sections are back-filled with the strain as it was before this object (lazer calls
        // `backfillPeaks` before `StrainValueAt`); the new strain doesn't depend on section state.
        let prev_start = cur.index.checked_sub(1).map(|i| objs[i].start_time);
        let old_strain = self.current_strain;
        let initial = |time: f64| old_strain * Self::decay(time - prev_start.unwrap_or(time));
        let new_strain = if self.autopilot {
            0.0
        } else {
            let decay = Self::decay(cur.adjusted_delta_time);
            self.current_strain = old_strain * decay + self.adjusted_difficulty(objs, cur) * (1.0 - decay);
            if cur.is_slider() {
                self.slider_strains.push(self.current_strain);
            }
            self.current_strain
        };
        let strain = self.sections.process(cur, || new_strain, initial);
        self.object_strains.push(strain);
    }

    fn adjusted_difficulty(&self, objs: &[DiffObject], cur: &DiffObject) -> f64 {
        const SNAP: f64 = 70.9;
        const AGILITY: f64 = 2.35;
        const FLOW: f64 = 242.0;
        let mut snap = evaluators::snap_aim(objs, cur, self.include_sliders) * SNAP;
        let agility = evaluators::agility(objs, cur) * AGILITY;
        let mut flow = evaluators::flow_aim(objs, cur, self.include_sliders) * FLOW;

        const TOTAL: f64 = 1.12;
        const COMBINED_SNAP_NORM: f64 = 1.2;
        let mut combined_snap = super::utils::norm(COMBINED_SNAP_NORM, &[snap, agility]);
        let p_snap = snap_flow_probability(flow / combined_snap);
        let p_flow = 1.0 - p_snap;
        if self.touch_device {
            snap = snap.powf(0.89);
            combined_snap = super::utils::norm(COMBINED_SNAP_NORM, &[snap, agility]);
        }
        if self.relax {
            combined_snap *= 0.75;
            flow *= 0.6;
        }
        let mut total = (combined_snap * p_snap + flow * p_flow) * TOTAL;
        total *= 0.985 + cur.overall_difficulty().max(0.0).powi(2) / 4000.0;
        total
    }

    pub fn difficult_sliders(&self) -> f64 {
        let max = self.slider_strains.iter().copied().fold(0.0, f64::max);
        if self.slider_strains.is_empty() || max == 0.0 {
            return 0.0;
        }
        self.slider_strains.iter().map(|s| logistic(s / max, 0.5, 12.0, 1.0)).sum()
    }

    pub fn count_top_weighted_sliders(&self, difficulty: f64) -> f64 {
        let top = difficulty * (1.0 - self.sections.decay_weight);
        if self.slider_strains.is_empty() || top == 0.0 {
            return 0.0;
        }
        count_top_weighted(&self.slider_strains, top, 0.88, 10.0)
    }

    pub fn count_top_weighted_strains(&self, difficulty: f64) -> f64 {
        if self.object_strains.is_empty() {
            return 0.0;
        }
        let top = difficulty * (1.0 - self.sections.decay_weight);
        if top == 0.0 {
            return self.object_strains.len() as f64;
        }
        count_top_weighted(&self.object_strains, top, 0.88, 10.0)
    }

    pub fn difficulty_value(&self) -> f64 {
        let dw = self.sections.decay_weight;
        let msl = self.sections.max_section_length;
        let mut difficulty = 0.0;
        let mut time = 0.0;
        for s in self.reduced_peaks() {
            let start = time;
            let end = time + s.section_length / msl;
            let weight = dw.powf(start) - dw.powf(end);
            difficulty += s.value * weight;
            time = end;
        }
        difficulty / (1.0 - dw)
    }

    fn reduced_peaks(&self) -> Vec<StrainPeak> {
        const REDUCED_SECTION_TIME: f64 = 4000.0;
        const REDUCED_STRAIN_BASELINE: f64 = 0.727;
        const CHUNK: f64 = 20.0;
        let mut strains: Vec<StrainPeak> = self.sections.current_peaks().into_iter().filter(|p| p.value > 0.0).collect();
        let mut time = 0.0;
        let mut skip = 0;
        while strains.len() > skip && time < REDUCED_SECTION_TIME {
            let s = strains[skip];
            let mut added = 0.0;
            while added < s.section_length {
                let scale = lerp(1.0, 10.0, ((time + added) / REDUCED_SECTION_TIME).clamp(0.0, 1.0)).log10();
                strains.push(StrainPeak::new(s.value * lerp(REDUCED_STRAIN_BASELINE, 1.0, scale), CHUNK.min(s.section_length - added)));
                added += CHUNK;
            }
            time += s.section_length;
            skip += 1;
        }
        let mut rest: Vec<StrainPeak> = strains.split_off(skip);
        rest.sort_by(|a, b| b.value.total_cmp(&a.value));
        rest
    }
}

fn snap_flow_probability(ratio: f64) -> f64 {
    const K: f64 = 7.27;
    if ratio == 0.0 {
        return 0.0;
    }
    if ratio.is_nan() {
        return 1.0;
    }
    super::utils::logistic_exp(-K * ratio.ln())
}

// ---------------------------------------------------------------- HarmonicSkill

fn harmonic_value(difficulties: &[f64], harmonic_scale: f64, decay_exponent: f64) -> (f64, f64) {
    let mut sorted: Vec<f64> = difficulties.iter().copied().filter(|&v| v > 0.0).collect();
    sorted.sort_by(|a, b| b.total_cmp(a));
    let (mut difficulty, mut weight_sum) = (0.0, 0.0);
    for (index, d) in sorted.iter().enumerate() {
        let i = index as f64;
        let weight = (1.0 + harmonic_scale / (1.0 + i)) / (i.powf(decay_exponent) + 1.0 + harmonic_scale / (1.0 + i));
        weight_sum += weight;
        difficulty += d * weight;
    }
    (difficulty, weight_sum)
}

pub fn harmonic_to_performance(difficulty: f64) -> f64 {
    4.0 * difficulty.powi(3)
}

// ---------------------------------------------------------------- Speed

pub struct Speed {
    relax: bool,
    autopilot: bool,
    current_strain: f64,
    slider_strains: Vec<f64>,
    pub object_strains: Vec<f64>,
    weight_sum: f64,
}

impl Speed {
    pub fn new(relax: bool, autopilot: bool) -> Self {
        Speed { relax, autopilot, current_strain: 0.0, slider_strains: Vec::new(), object_strains: Vec::new(), weight_sum: 0.0 }
    }

    pub fn process(&mut self, objs: &[DiffObject], cur: &DiffObject) {
        const SKILL_MULTIPLIER: f64 = 1.16;
        let total = if self.relax {
            0.0
        } else {
            let decay = 0.3f64.powf(cur.adjusted_delta_time / 1000.0);
            let mut d = evaluators::speed(objs, cur);
            if self.autopilot {
                d *= 0.5;
            }
            self.current_strain = self.current_strain * decay + d * (1.0 - decay) * SKILL_MULTIPLIER;
            let total = self.current_strain * evaluators::rhythm(objs, cur);
            if cur.is_slider() {
                self.slider_strains.push(total);
            }
            total
        };
        self.object_strains.push(total);
    }

    pub fn difficulty_value(&mut self) -> f64 {
        let (d, w) = harmonic_value(&self.object_strains, 20.0, 0.9);
        self.weight_sum = w;
        d
    }

    pub fn relevant_object_count(&self) -> f64 {
        let max = self.object_strains.iter().copied().fold(0.0, f64::max);
        if self.object_strains.is_empty() || max == 0.0 {
            return 0.0;
        }
        self.object_strains.iter().map(|s| logistic(s / max, 0.5, 12.0, 1.0)).sum()
    }

    pub fn count_top_weighted_sliders(&self, difficulty: f64) -> f64 {
        if self.slider_strains.is_empty() || self.weight_sum == 0.0 {
            return 0.0;
        }
        let top = difficulty / self.weight_sum;
        if top == 0.0 {
            return 0.0;
        }
        count_top_weighted(&self.slider_strains, top, 0.88, 10.0)
    }

    pub fn count_top_weighted_objects(&self, difficulty: f64) -> f64 {
        if self.object_strains.is_empty() || self.weight_sum == 0.0 {
            return 0.0;
        }
        let top = difficulty / self.weight_sum;
        if top == 0.0 {
            return 0.0;
        }
        count_top_weighted(&self.object_strains, top, 0.88, 10.0)
    }
}

// ---------------------------------------------------------------- Reading

pub struct Reading {
    hidden: bool,
    touch_device: bool,
    relax: bool,
    autopilot: bool,
    current_strain: f64,
    reduced_note_count: f64,
    reduced_duration: Option<f64>,
    pub object_strains: Vec<f64>,
    weight_sum: f64,
}

impl Reading {
    pub fn new(hidden: bool, touch_device: bool, relax: bool, autopilot: bool) -> Self {
        Reading { hidden, touch_device, relax, autopilot, current_strain: 0.0, reduced_note_count: 0.0, reduced_duration: None, object_strains: Vec::new(), weight_sum: 0.0 }
    }

    pub fn process(&mut self, objs: &[DiffObject], cur: &DiffObject) {
        const SKILL_MULTIPLIER: f64 = 2.5;
        const REDUCED_DIFFICULTY_DURATION: f64 = 60_000.0;
        let decay = 0.8f64.powf(cur.delta_time / 1000.0);
        let mut d = evaluators::reading(objs, cur, self.hidden);
        if self.touch_device {
            d = d.powf(0.89);
        }
        if self.relax {
            d *= 0.4;
        }
        if self.autopilot {
            d *= 0.1;
        }
        d *= 0.825 + cur.overall_difficulty().max(0.0).powf(2.2) / 1125.0;
        self.current_strain = self.current_strain * decay + d * (1.0 - decay) * SKILL_MULTIPLIER;
        let reduced = *self.reduced_duration.get_or_insert(cur.start_time + REDUCED_DIFFICULTY_DURATION);
        if cur.start_time <= reduced {
            self.reduced_note_count += 1.0;
        }
        self.object_strains.push(self.current_strain);
    }

    pub fn difficulty_value(&mut self) -> f64 {
        let mut difficulties: Vec<f64> = self.object_strains.iter().copied().filter(|&v| v > 0.0).collect();
        let n = (difficulties.len() as f64).min(self.reduced_note_count) as usize;
        for (i, d) in difficulties.iter_mut().enumerate().take(n) {
            let scale = lerp(1.0, 10.0, (i as f64 / self.reduced_note_count).clamp(0.0, 1.0)).log10();
            *d *= lerp(0.0, 1.0, scale);
        }
        let (d, w) = harmonic_value(&difficulties, 1.0, 0.9);
        self.weight_sum = w;
        d
    }

    pub fn count_top_weighted_objects(&self, difficulty: f64) -> f64 {
        if self.object_strains.is_empty() || self.weight_sum == 0.0 {
            return 0.0;
        }
        let top = difficulty / self.weight_sum;
        if top == 0.0 {
            return 0.0;
        }
        count_top_weighted(&self.object_strains, top, 1.15, 5.0)
    }
}

// ---------------------------------------------------------------- Flashlight (StrainSkill)

pub struct Flashlight {
    hidden: bool,
    touch_device: bool,
    relax: bool,
    autopilot: bool,
    total_objects: usize,
    current_strain: f64,
    current_section_peak: f64,
    current_section_end: f64,
    strain_peaks: Vec<f64>,
    pub object_strains: Vec<f64>,
}

impl Flashlight {
    pub fn new(hidden: bool, touch_device: bool, relax: bool, autopilot: bool, total_objects: usize) -> Self {
        Flashlight { hidden, touch_device, relax, autopilot, total_objects, current_strain: 0.0, current_section_peak: 0.0, current_section_end: 0.0, strain_peaks: Vec::new(), object_strains: Vec::new() }
    }

    fn decay(ms: f64) -> f64 {
        0.15f64.powf(ms / 1000.0)
    }

    pub fn process(&mut self, objs: &[DiffObject], cur: &DiffObject) {
        const SECTION_LENGTH: f64 = 400.0;
        if cur.index == 0 {
            self.current_section_end = (cur.start_time / SECTION_LENGTH).ceil() * SECTION_LENGTH;
        }
        while cur.start_time > self.current_section_end {
            self.strain_peaks.push(self.current_section_peak);
            let prev_start = objs[cur.index - 1].start_time;
            self.current_section_peak = self.current_strain * Self::decay(self.current_section_end - prev_start);
            self.current_section_end += SECTION_LENGTH;
        }
        const SKILL_MULTIPLIER: f64 = 0.058;
        let mut d = evaluators::flashlight(objs, cur, self.hidden);
        if self.touch_device {
            d = d.powf(0.9);
        }
        if self.relax {
            d *= 0.7;
        }
        if self.autopilot {
            d *= 0.4;
        }
        d *= 0.985 + cur.overall_difficulty().max(0.0).powi(2) / 4000.0;
        self.current_strain = self.current_strain * Self::decay(cur.delta_time) + d * SKILL_MULTIPLIER;
        self.current_section_peak = self.current_section_peak.max(self.current_strain);
        self.object_strains.push(self.current_strain);
    }

    pub fn difficulty_value(&self) -> f64 {
        let mut sum: f64 = self.strain_peaks.iter().sum::<f64>() + self.current_section_peak;
        let n = self.total_objects as f64;
        sum *= 0.7 + 0.1 * (n / 200.0).min(1.0) + if n > 200.0 { 0.2 * ((n - 200.0) / 200.0).min(1.0) } else { 0.0 };
        sum
    }

    pub fn to_performance(difficulty: f64) -> f64 {
        25.0 * difficulty.powi(2)
    }
}

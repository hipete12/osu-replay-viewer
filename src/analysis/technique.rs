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

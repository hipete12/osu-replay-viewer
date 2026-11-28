//! Live replay rendering: hit objects, cursor, judgements and HUD overlays.

use super::app::Session;
use super::theme::{self, Palette, with_alpha};
use crate::analysis::judge::{ClickOutcome, Judgement, Key, cursor_at};
use crate::analysis::Analysis;
use crate::osu::beatmap::{NestedKind, ObjectKind, PlayableBeatmap};
use crate::osu::osr::Replay;
use crate::osu::vec2::Vec2 as OVec2;
use crate::settings::Settings;
use egui::{Align2, Color32, Pos2, Rect, Stroke, StrokeKind, Vec2, pos2, vec2};

/// Maps osu!pixels to screen space.
#[derive(Clone, Copy)]
pub struct View {
    pub origin: Pos2,
    pub scale: f32,
}

impl View {
    pub fn fit(rect: Rect, zoom: f32, pan: Vec2) -> Self {
        // Leave room around the 512x384 field so edge circles are fully visible.
        let base = (rect.width() / 600.0).min(rect.height() / 450.0);
        let scale = base * zoom;
        let centre = rect.center();
        let origin = centre - vec2(256.0, 192.0) * scale - pan * scale;
        Self { origin, scale }
    }
    pub fn p(&self, v: OVec2) -> Pos2 {
        self.origin + vec2(v.x, v.y) * self.scale
    }
    pub fn s(&self, len: f32) -> f32 {
        len * self.scale
    }
    pub fn to_osu(&self, p: Pos2) -> OVec2 {
        let v = (p - self.origin) / self.scale;
        OVec2::new(v.x, v.y)
    }
}

pub struct Ghost<'a> {
    pub replay: &'a Replay,
    pub colour: Color32,
    pub name: String,
}

pub struct PlayfieldInput<'a> {
    pub session: &'a Session,
    pub map: &'a PlayableBeatmap,
    pub analysis: &'a Analysis,
    pub time: f64,
    pub settings: &'a Settings,
    pub palette: &'a Palette,
    pub ghosts: Vec<Ghost<'a>>,
}

fn key_colour(k1: bool, k2: bool, base: Color32) -> Color32 {
    match (k1, k2) {
        (true, true) => theme::PURPLE,
        (true, false) => theme::PINK,
        (false, true) => theme::BLUE,
        _ => base,
    }
}

pub fn draw(painter: &egui::Painter, rect: Rect, view: View, inp: &PlayfieldInput) {
    let s = inp.settings;
    let p = inp.palette;
    let t = inp.time;
    let map = inp.map;
    let d = map.difficulty;
    let r = view.s(d.radius);
    let sim = &inp.analysis.sim;
    let frames = &inp.session.replay.frames;

    // Background.
    painter.rect_filled(rect, 0.0, Color32::from_rgb(8, 8, 10));
    if s.show_background
        && let Some(bg) = &inp.session.background {
            let size = bg.size_vec2();
            let scale = (rect.width() / size.x).max(rect.height() / size.y);
            let img = Rect::from_center_size(rect.center(), size * scale);
            let tint = Color32::from_gray(((1.0 - s.background_dim) * 255.0) as u8);
            painter.image(bg.id(), img, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), tint);
        }
    if s.show_playfield_border {
        let field = Rect::from_min_max(view.p(OVec2::new(0.0, 0.0)), view.p(OVec2::new(512.0, 384.0)));
        painter.rect_stroke(field, 4.0, Stroke::new(1.0, with_alpha(p.light4, 0.35)), StrokeKind::Outside);
    }

    // Visible objects (draw later objects first so earlier ones are on top).
    let first = map.objects.partition_point(|o| o.end_time < t - 800.0);
    let mut visible: Vec<usize> = Vec::new();
    for (i, o) in map.objects.iter().enumerate().skip(first) {
        if o.start_time - d.preempt > t {
            break;
        }
        visible.push(i);
    }

    // Follow points between consecutive objects of the same combo.
    if s.show_follow_points {
        for &i in &visible {
            if i == 0 {
                continue;
            }
            let (a, b) = (&map.objects[i - 1], &map.objects[i]);
            if b.new_combo || b.kind == ObjectKind::Spinner || a.kind == ObjectKind::Spinner || t > b.start_time {
                continue;
            }
            let (pa, pb) = (a.end_pos, b.pos);
            let dist = pa.distance(pb);
            if dist < d.radius * 3.0 {
                continue;
            }
            let dir = (pb - pa).normalized();
            let appear = a.end_time - d.preempt * 0.5;
            if t < appear {
                continue;
            }
            let mut x = d.radius * 1.5;
            while x < dist - d.radius * 1.5 {
                let q = pa + dir * x;
                painter.circle_filled(view.p(q), view.s(2.2).max(1.5), with_alpha(Color32::WHITE, 0.35));
                x += 32.0;
            }
        }
    }

    for &i in visible.iter().rev() {
        draw_object(painter, &view, inp, i, r);
    }

    // Judgement popups.
    if s.show_judgements {
        for res in sim.results.iter().skip(first.saturating_sub(4)).take_while(|res| res.judged_at <= t + 1.0 || map.objects[res.index].start_time - d.preempt <= t) {
            let age = t - res.judged_at;
            if !(0.0..700.0).contains(&age) {
                continue;
            }
            if res.judgement == Judgement::Great && !s.show_300s {
                continue;
            }
            let o = &map.objects[res.index];
            let pos = if o.kind == ObjectKind::Slider { o.end_pos } else { o.pos };
            let alpha = (1.0 - (age / 700.0) as f32).powf(0.7);
            let pop = 1.0 + 0.25 * (1.0 - (age / 120.0).min(1.0) as f32);
            let text = if res.judgement == Judgement::Miss { "✗".to_string() } else { res.judgement.label().to_string() };
            painter.text(
                view.p(pos) + vec2(0.0, -view.s(4.0) - (age as f32 * 0.02)),
                Align2::CENTER_CENTER,
                text,
                theme::bold((view.s(22.0) * pop).max(12.0)),
                with_alpha(theme::judgement_colour(res.judgement), alpha),
            );
        }
        // Slider breaks.
        for res in sim.results.iter().skip(first.saturating_sub(8)) {
            if map.objects[res.index].start_time - d.preempt > t {
                break;
            }
            let Some(sl) = &res.slider else { continue };
            for n in sl.nested.iter().filter(|n| !n.hit && n.kind != NestedKind::LegacyLastTick) {
                let age = t - n.time;
                if (0.0..600.0).contains(&age) {
                    let alpha = 1.0 - (age / 600.0) as f32;
                    painter.text(view.p(n.pos) + vec2(0.0, -r * 0.9), Align2::CENTER_BOTTOM, "slider break", theme::bold(view.s(11.0).max(10.0)), with_alpha(theme::ORANGE, alpha));
                    painter.circle_stroke(view.p(n.pos), view.s(6.0), Stroke::new(2.0, with_alpha(theme::ORANGE, alpha)));
                }
            }
        }
    }

    // Click markers.
    if s.show_click_markers {
        let start = sim.clicks.partition_point(|c| c.time < t - 450.0);
        for c in sim.clicks[start..].iter().take_while(|c| c.time <= t) {
            if !c.action_press {
                continue;
            }
            let age = ((t - c.time) / 450.0) as f32;
            let alpha = 1.0 - age;
            let (colour, label) = match c.outcome {
                ClickOutcome::Hit(i) => (sim.results[i].hit.map(|h| theme::judgement_colour(h.judgement)).unwrap_or(Color32::WHITE), None),
                ClickOutcome::Notelocked(_) => (theme::ORANGE, Some("notelock")),
                ClickOutcome::Shaken(_) => (theme::RED_LIGHT, Some("too early")),
                ClickOutcome::Nothing => (p.light3, None),
            };
            let pos = view.p(c.pos);
            painter.circle_stroke(pos, view.s(6.0 + 14.0 * age), Stroke::new(2.0, with_alpha(colour, alpha)));
            if let Some(l) = label {
                painter.text(pos + vec2(0.0, view.s(12.0)), Align2::CENTER_TOP, l, theme::semibold(11.0), with_alpha(colour, alpha));
            }
        }
    }

    // Ghost cursors from other replays of the same map.
    for g in &inp.ghosts {
        let (pos, b) = cursor_at(&g.replay.frames, t);
        let sp = view.p(pos);
        draw_trail(painter, &view, &g.replay.frames, t, s.cursor_trail_ms.min(80.0), g.colour, false);
        painter.circle_filled(sp, 6.0 * s.cursor_size, with_alpha(g.colour, if b.any() { 0.95 } else { 0.6 }));
        painter.text(sp + vec2(9.0, -9.0), Align2::LEFT_BOTTOM, &g.name, theme::semibold(11.0), with_alpha(g.colour, 0.9));
    }

    // Ideal path: straight lines from each note's end to the next note, for the notes around the play head.
    if s.show_ideal_path {
        let window = s.cursor_trail_ms.max(300.0);
        let objs = &map.objects;
        let first = objs.partition_point(|o| o.start_time < t - window).max(1);
        for k in first..objs.len() {
            let (prev, o) = (&objs[k - 1], &objs[k]);
            if o.start_time > t + 800.0 {
                break;
            }
            if o.kind == ObjectKind::Spinner || prev.kind == ObjectKind::Spinner {
                continue;
            }
            let (a, b) = (view.p(prev.end_pos), view.p(o.pos));
            let alpha = if o.start_time <= t { 0.75 } else { 0.4 };
            let dashes = egui::Shape::dashed_line(&[a, b], Stroke::new(1.5, with_alpha(Color32::WHITE, alpha)), view.s(6.0), view.s(4.0));
            painter.extend(dashes);
        }
    }

    // Cursor path into the future.
    if s.show_cursor_path && s.cursor_path_future_ms > 0.0 {
        let a = frames.partition_point(|f| f.time <= t);
        let mut last: Option<Pos2> = None;
        for f in frames[a..].iter().take_while(|f| f.time <= t + s.cursor_path_future_ms) {
            let q = view.p(OVec2::new(f.x, f.y));
            if let Some(l) = last {
                painter.line_segment([l, q], Stroke::new(1.2, with_alpha(p.light1, 0.35)));
            }
            last = Some(q);
        }
    }

    // Own cursor.
    let (pos, buttons) = cursor_at(frames, t);
    let base = Color32::from_rgb(s.cursor_colour[0], s.cursor_colour[1], s.cursor_colour[2]);
    let colour = if s.cursor_colour_by_key { key_colour(buttons.left(), buttons.right(), base) } else { base };
    draw_trail(painter, &view, frames, t, s.cursor_trail_ms, colour, s.show_frame_markers);
    let sp = view.p(pos);
    let cr = 9.0 * s.cursor_size;
    painter.circle_filled(sp, cr + 2.0, with_alpha(Color32::BLACK, 0.4));
    painter.circle_filled(sp, cr, colour);
    painter.circle_filled(sp, cr * 0.35, Color32::WHITE);

    // HUD.
    let (counts, combo) = sim.state_at(t);
    painter.text(rect.left_bottom() + vec2(14.0, -12.0), Align2::LEFT_BOTTOM, format!("{combo}x"), theme::bold(34.0), with_alpha(Color32::WHITE, 0.92));
    painter.text(rect.right_top() + vec2(-14.0, 10.0), Align2::RIGHT_TOP, format!("{:.2}%", counts.accuracy() * 100.0), theme::bold(24.0), Color32::WHITE);
    if s.show_key_overlay {
        draw_key_overlay(painter, rect, inp, buttons);
    }
    if let Some(hp) = hp_at(&inp.session.replay, t) {
        let bar = Rect::from_min_size(rect.left_top() + vec2(14.0, 14.0), vec2(rect.width() * 0.35, 8.0));
        painter.rect_filled(bar, 4.0, with_alpha(Color32::BLACK, 0.5));
        let mut fill = bar;
        fill.set_width(bar.width() * hp);
        painter.rect_filled(fill, 4.0, if hp < 0.25 { theme::RED_LIGHT } else { theme::lerp_colour(theme::PINK, Color32::WHITE, 0.15) });
    }
    if s.show_hit_error_bar {
        draw_hit_error_bar(painter, rect, inp);
    }
}

fn hp_at(replay: &Replay, t: f64) -> Option<f32> {
    let lb = &replay.life_bar;
    if lb.is_empty() {
        return None;
    }
    let i = lb.partition_point(|p| p.time <= t);
    if i == 0 {
        return Some(lb[0].hp);
    }
    if i >= lb.len() {
        return Some(lb[lb.len() - 1].hp);
    }
    let (a, b) = (lb[i - 1], lb[i]);
    let f = ((t - a.time) / (b.time - a.time).max(1.0)) as f32;
    Some(a.hp + (b.hp - a.hp) * f)
}

fn draw_trail(painter: &egui::Painter, view: &View, frames: &[crate::osu::osr::ReplayFrame], t: f64, trail_ms: f64, colour: Color32, markers: bool) {
    if trail_ms <= 0.0 && !markers {
        return;
    }
    let window = trail_ms.max(if markers { 250.0 } else { 0.0 });
    let a = frames.partition_point(|f| f.time < t - window);
    let b = frames.partition_point(|f| f.time <= t);
    let (cur, _) = cursor_at(frames, t);
    let mut pts: Vec<(f64, Pos2, bool)> = frames[a..b].iter().map(|f| (f.time, view.p(OVec2::new(f.x, f.y)), f.buttons.any())).collect();
    pts.push((t, view.p(cur), false));
    if trail_ms > 0.0 {
        for w in pts.windows(2) {
            let age = ((t - w[1].0) / trail_ms) as f32;
            if age > 1.0 {
                continue;
            }
            let alpha = (1.0 - age).powf(1.5) * 0.85;
            painter.line_segment([w[0].1, w[1].1], Stroke::new(3.0 * (1.0 - age * 0.6), with_alpha(colour, alpha)));
        }
    }
    if markers {
        for (i, (_, q, held)) in pts.iter().enumerate() {
            if i + 1 == pts.len() {
                break;
            }
            painter.circle_filled(*q, 2.4, if *held { theme::PINK_LIGHT } else { Color32::from_gray(220) });
        }
    }
}

fn object_alpha(inp: &PlayfieldInput, i: usize) -> (f32, f32) {
    // Returns (body alpha, approach alpha).
    let map = inp.map;
    let d = map.difficulty;
    let o = &map.objects[i];
    let t = inp.time;
    let appear = o.start_time - d.preempt;
    let fade_in = ((t - appear) / d.fade_in).clamp(0.0, 1.0) as f32;
    let res = &inp.analysis.sim.results[i];
    let mut alpha = fade_in;
    let mut approach = fade_in.min(0.9);
    let hidden = inp.session.replay.mods.hidden && inp.settings.hidden_visuals;
    if hidden {
        let fade_in_dur = d.preempt * 0.4;
        let fade_in_h = ((t - appear) / fade_in_dur).clamp(0.0, 1.0) as f32;
        let out_start = appear + fade_in_dur;
        let out_dur = match o.kind {
            ObjectKind::Slider => (o.end_time - out_start).max(1.0),
            _ => d.preempt * 0.3,
        };
        let fade_out = 1.0 - ((t - out_start) / out_dur).clamp(0.0, 1.0) as f32;
        alpha = fade_in_h * fade_out;
        approach = if i == 0 { fade_in_h } else { 0.0 };
    }
    // After the object is finished: fade out.
    let end = match o.kind {
        ObjectKind::Circle => res.judged_at.min(o.start_time + d.window_50 + 1.0),
        _ => o.end_time,
    };
    if t > end {
        let k = if res.judgement == Judgement::Miss { 120.0 } else { 180.0 };
        alpha *= 1.0 - ((t - end) / k).clamp(0.0, 1.0) as f32;
        approach = 0.0;
    }
    if o.kind == ObjectKind::Circle && t > res.judged_at && res.hit.is_some() {
        approach = 0.0;
    }
    if t >= o.start_time {
        approach = 0.0;
    }
    (alpha, approach)
}

fn draw_circle_body(painter: &egui::Painter, centre: Pos2, r: f32, colour: Color32, alpha: f32, number: Option<u32>, expand: f32) {
    let rr = r * expand;
    painter.circle_filled(centre, rr, with_alpha(theme::darken(colour, 0.55), 0.92 * alpha));
    painter.circle_stroke(centre, rr * 0.93, Stroke::new(rr * 0.12, with_alpha(Color32::WHITE, alpha)));
    painter.circle_filled(centre, rr * 0.72, with_alpha(colour, 0.85 * alpha));
    if let Some(n) = number {
        painter.text(centre, Align2::CENTER_CENTER, n.to_string(), theme::bold((r * 0.75).max(9.0)), with_alpha(Color32::WHITE, alpha));
    }
}

fn draw_object(painter: &egui::Painter, view: &View, inp: &PlayfieldInput, i: usize, r: f32) {
    let map = inp.map;
    let d = map.difficulty;
    let o = &map.objects[i];
    let t = inp.time;
    let s = inp.settings;
    let colour = {
        let c = map.combo_colours[o.colour_index % map.combo_colours.len().max(1)];
        Color32::from_rgb(c[0], c[1], c[2])
    };
    let (alpha, approach_alpha) = object_alpha(inp, i);
    if alpha <= 0.003 {
        return;
    }
    let res = &inp.analysis.sim.results[i];
    match o.kind {
        ObjectKind::Circle => {
            let hit = res.hit.filter(|h| h.judgement != Judgement::Miss && t >= h.time);
            let expand = hit.map(|h| 1.0 + ((t - h.time) / 180.0).clamp(0.0, 1.0) as f32 * 0.35).unwrap_or(1.0);
            draw_circle_body(painter, view.p(o.pos), r, colour, alpha, Some(o.combo_number), expand);
        }
        ObjectKind::Slider => {
            let sl = o.slider.as_ref().unwrap();
            let appear = o.start_time - d.preempt;
            let snake = if s.snaking_sliders { ((t - appear) / (d.preempt / 3.0)).clamp(0.0, 1.0) } else { 1.0 };
            let pts: Vec<Pos2> = sl.path.sub_path(0.0, snake).iter().map(|&q| view.p(o.pos + q)).collect();
            let pts = decimate(pts, 2.0);
            let outer = with_alpha(Color32::WHITE, 0.9 * alpha);
            let inner = with_alpha(theme::darken(colour, 0.32), 0.88 * alpha);
            if pts.len() >= 2 {
                painter.line(pts.clone(), Stroke::new(r * 2.0, outer));
                for q in &pts {
                    painter.circle_filled(*q, r, outer);
                }
                painter.line(pts.clone(), Stroke::new(r * 1.76, inner));
                for q in &pts {
                    painter.circle_filled(*q, r * 0.88, inner);
                }
            } else if let Some(q) = pts.first() {
                painter.circle_filled(*q, r, outer);
            }
            // Ticks not yet passed.
            for n in &sl.nested {
                if n.kind == NestedKind::Tick && n.time > t && n.progress <= snake {
                    let span_ok = (n.time - o.start_time) / sl.span_duration < (sl.span_count as f64);
                    if span_ok {
                        painter.circle_filled(view.p(o.pos + sl.path.position_at(n.progress)), (r * 0.12).max(2.0), with_alpha(Color32::WHITE, alpha));
                    }
                }
            }
            // Reverse arrows for remaining repeats.
            if let Some(n) = sl.nested.iter().find(|n| n.kind == NestedKind::Repeat && n.time > t) {
                let at = sl.path.position_at(n.progress);
                let towards = sl.path.position_at(if n.progress > 0.5 { n.progress - 0.03 } else { 0.03 });
                let dir = (towards - at).normalized();
                let c = view.p(o.pos + at);
                let dv = vec2(dir.x, dir.y) * r * 0.45;
                let pv = vec2(-dir.y, dir.x) * r * 0.35;
                painter.line(vec![c - dv * 0.3 + pv, c + dv, c - dv * 0.3 - pv], Stroke::new((r * 0.14).max(2.0), with_alpha(Color32::WHITE, alpha)));
            }
            // Head (until hit), and tail circle.
            let head_hit = res.slider.as_ref().is_some_and(|x| x.head_hit) && res.hit.is_some_and(|h| t >= h.time);
            let end_progress = if sl.span_count % 2 == 1 { 1.0 } else { 0.0 };
            if snake >= 1.0 {
                painter.circle_stroke(view.p(o.pos + sl.path.position_at(end_progress)), r * 0.93, Stroke::new(r * 0.1, with_alpha(Color32::WHITE, alpha * 0.8)));
            }
            if (t < o.start_time || !head_hit)
                && t < o.start_time + d.window_50 {
                    draw_circle_body(painter, view.p(o.pos), r, colour, alpha, Some(o.combo_number), 1.0);
                }
            // Ball + follow circle.
            if t >= o.start_time && t <= o.end_time {
                let ball = view.p(o.position_at(t));
                let tracking = res.slider.as_ref().is_some_and(|x| x.tracking.iter().any(|&(a, b)| t >= a && t <= b));
                if tracking {
                    painter.circle_stroke(ball, r * 2.4, Stroke::new(3.0, with_alpha(theme::lerp_colour(colour, Color32::WHITE, 0.4), 0.85)));
                } else {
                    painter.circle_stroke(ball, r * 2.4, Stroke::new(1.0, with_alpha(theme::RED_LIGHT, 0.35)));
                }
                painter.circle_filled(ball, r * 0.85, with_alpha(colour, 0.95));
                painter.circle_stroke(ball, r * 0.85, Stroke::new(2.0, Color32::WHITE));
            }
        }
        ObjectKind::Spinner => {
            let centre = view.p(o.pos);
            let big = view.s(170.0);
            let progress = if t < o.start_time {
                0.0
            } else if o.spins_required == 0 {
                1.0
            } else {
                (spinner_rotations_at(res, t, o.start_time) / o.spins_required as f64).max(0.0)
            };
            painter.circle_filled(centre, big, with_alpha(Color32::from_rgb(20, 20, 28), 0.75 * alpha));
            painter.circle_stroke(centre, big, Stroke::new(3.0, with_alpha(Color32::WHITE, 0.8 * alpha)));
            let fill = (progress.min(1.0)) as f32;
            painter.circle_filled(centre, big * fill, with_alpha(if progress >= 1.0 { theme::BLUE } else { theme::PINK }, 0.25 * alpha));
            // Shrinking approach ring.
            if t < o.end_time {
                let k = ((t - o.start_time) / (o.end_time - o.start_time)).clamp(0.0, 1.0) as f32;
                painter.circle_stroke(centre, big * (1.0 - k).max(0.02), Stroke::new(2.0, with_alpha(Color32::WHITE, 0.6 * alpha)));
            }
            let rpm = res.spinner.as_ref().and_then(|sp| sp.rpm.iter().rev().find(|(tt, _)| *tt <= t).map(|x| x.1)).unwrap_or(0.0) * map.difficulty.rate;
            painter.text(centre + vec2(0.0, big + 6.0), Align2::CENTER_TOP, format!("{:.0} RPM · {:.0}%", rpm, progress * 100.0), theme::bold(14.0), with_alpha(Color32::WHITE, alpha));
        }
    }
    // Approach circle.
    if inp.settings.show_approach_circles && approach_alpha > 0.0 && o.kind != ObjectKind::Spinner {
        let k = ((o.start_time - t) / d.preempt).clamp(0.0, 1.0) as f32;
        painter.circle_stroke(view.p(o.pos), r * (1.0 + 3.0 * k), Stroke::new((r * 0.08).max(1.5), with_alpha(colour, approach_alpha)));
    }
}

fn spinner_rotations_at(res: &crate::analysis::judge::ObjectResult, t: f64, start: f64) -> f64 {
    // Integrate the RPM samples up to t (approximation for display).
    let Some(sp) = &res.spinner else { return 0.0 };
    if sp.rpm.is_empty() {
        return 0.0;
    }
    let total_t = sp.rpm.last().unwrap().0 - start;
    if t >= sp.rpm.last().unwrap().0 || total_t <= 0.0 {
        return sp.rotations;
    }
    let mut acc = 0.0;
    let mut prev_t = start;
    for &(tt, rpm) in &sp.rpm {
        if tt > t {
            acc += rpm / 60000.0 * (t - prev_t);
            break;
        }
        acc += rpm / 60000.0 * (tt - prev_t);
        prev_t = tt;
    }
    acc.min(sp.rotations)
}

fn decimate(pts: Vec<Pos2>, min_dist: f32) -> Vec<Pos2> {
    let mut out: Vec<Pos2> = Vec::with_capacity(pts.len());
    let n = pts.len();
    for (i, q) in pts.into_iter().enumerate() {
        if out.last().is_none_or(|l: &Pos2| l.distance(q) >= min_dist) || i + 1 == n {
            out.push(q);
        }
    }
    out
}

fn draw_key_overlay(painter: &egui::Painter, rect: Rect, inp: &PlayfieldInput, buttons: crate::osu::osr::Buttons) {
    let p = inp.palette;
    let sim = &inp.analysis.sim;
    let t = inp.time;
    let size = vec2(54.0, 34.0);
    let x = rect.right() - size.x - 12.0;
    let mut y = rect.center().y - (size.y + 6.0) * 2.0;
    for key in Key::ALL {
        let held = key.held(buttons);
        let count = sim.clicks.iter().take_while(|c| c.time <= t).filter(|c| c.key == key).count();
        let r = Rect::from_min_size(pos2(x, y), size);
        let fill = if held {
            match key {
                Key::K1 | Key::M1 => theme::PINK,
                _ => theme::BLUE,
            }
        } else {
            with_alpha(p.background6, 0.75)
        };
        painter.rect_filled(r, 6.0, fill);
        painter.rect_stroke(r, 6.0, Stroke::new(1.0, with_alpha(Color32::WHITE, 0.25)), StrokeKind::Inside);
        let text_col = if held { Color32::BLACK } else { Color32::WHITE };
        painter.text(r.center() - vec2(0.0, 7.0), Align2::CENTER_CENTER, key.label(), theme::bold(12.0), text_col);
        painter.text(r.center() + vec2(0.0, 8.0), Align2::CENTER_CENTER, count.to_string(), theme::semibold(11.0), text_col);
        y += size.y + 6.0;
    }
}

fn draw_hit_error_bar(painter: &egui::Painter, rect: Rect, inp: &PlayfieldInput) {
    let d = inp.map.difficulty;
    let t = inp.time;
    let width = (rect.width() * 0.32).clamp(160.0, 420.0);
    let centre = pos2(rect.center().x, rect.bottom() - 26.0);
    let px = width / 2.0 / d.window_50 as f32;
    let band = |w: f64, c: Color32| {
        let r = Rect::from_center_size(centre, vec2(w as f32 * px * 2.0, 6.0));
        painter.rect_filled(r, 3.0, c);
    };
    band(d.window_50, with_alpha(theme::YELLOW, 0.8));
    band(d.window_100, with_alpha(theme::GREEN_LIGHT, 0.85));
    band(d.window_300, with_alpha(theme::BLUE, 0.9));
    painter.line_segment([centre - vec2(0.0, 10.0), centre + vec2(0.0, 10.0)], Stroke::new(2.0, Color32::WHITE));
    let hits = &inp.analysis.hits;
    let end = hits.partition_point(|h| h.hit_time <= t);
    let start = end.saturating_sub(inp.settings.scatter_history.max(5) * 2);
    let mut sum = 0.0;
    let mut n = 0;
    for (k, h) in hits[start..end].iter().enumerate() {
        let age = (end - start - k) as f32 / (end - start).max(1) as f32;
        let x = centre.x + (h.error as f32 * px).clamp(-width / 2.0, width / 2.0);
        let col = theme::judgement_colour(h.judgement);
        painter.line_segment([pos2(x, centre.y - 9.0), pos2(x, centre.y + 9.0)], Stroke::new(2.0, with_alpha(col, 1.0 - age * 0.85)));
        if t - h.hit_time < 10000.0 {
            sum += h.error;
            n += 1;
        }
    }
    if n > 0 {
        let x = centre.x + ((sum / n as f64) as f32 * px).clamp(-width / 2.0, width / 2.0);
        painter.add(egui::Shape::convex_polygon(vec![pos2(x, centre.y - 12.0), pos2(x - 5.0, centre.y - 19.0), pos2(x + 5.0, centre.y - 19.0)], Color32::WHITE, Stroke::NONE));
    }
}

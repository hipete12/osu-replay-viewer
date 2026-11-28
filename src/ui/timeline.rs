//! Seek bar (density graph + mistake markers) and transport controls.

use super::app::{App, KeyAction};
use super::theme::{self, with_alpha};
use crate::analysis::fmt_time;
use crate::analysis::stats::MistakeKind;
use egui::{Align2, Color32, Rect, RichText, Sense, Stroke, pos2, vec2};

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.palette;
    let Some(s) = app.active_session() else { return };
    let (Some(map), Some(analysis), Some(beatmap)) = (s.map.clone(), s.analysis.clone(), s.beatmap.clone()) else { return };
    let replay = s.replay.clone();
    let (start, end) = app.time_range();
    let span = (end - start).max(1.0);

    // ---- Seek bar ----
    let height = 58.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 6.0, p.background6);
    let x_of = |t: f64| rect.left() + ((t - start) / span) as f32 * rect.width();
    let t_of = |x: f32| start + ((x - rect.left()) / rect.width()) as f64 * span;

    for (a, b) in beatmap.kiai_sections() {
        let r = Rect::from_x_y_ranges(x_of(a)..=x_of(b), rect.y_range());
        painter.rect_filled(r, 0.0, with_alpha(theme::YELLOW, 0.06));
    }
    for &(a, b) in &beatmap.breaks {
        let r = Rect::from_x_y_ranges(x_of(a)..=x_of(b), rect.y_range());
        painter.rect_filled(r, 0.0, with_alpha(Color32::BLACK, 0.35));
    }
    // Density graph.
    let buckets = (rect.width() / 3.0).max(10.0) as usize;
    let mut density = vec![0u32; buckets];
    for o in &map.objects {
        let b = (((o.start_time - start) / span) * buckets as f64) as isize;
        if b >= 0 && (b as usize) < buckets {
            density[b as usize] += 1;
        }
    }
    let max_d = density.iter().copied().max().unwrap_or(1).max(1) as f32;
    let graph_h = height - 16.0;
    let now_x = x_of(app.clock.time);
    for (i, &c) in density.iter().enumerate() {
        if c == 0 {
            continue;
        }
        let x0 = rect.left() + i as f32 / buckets as f32 * rect.width();
        let h = (c as f32 / max_d).sqrt() * graph_h;
        let r = Rect::from_min_max(pos2(x0 + 0.5, rect.bottom() - 6.0 - h), pos2(x0 + rect.width() / buckets as f32 - 0.5, rect.bottom() - 6.0));
        painter.rect_filled(r, 1.0, if x0 < now_x { with_alpha(p.light2, 0.55) } else { with_alpha(p.dark1, 0.9) });
    }
    // Mistake markers.
    for m in &analysis.mistakes {
        let x = x_of(m.time);
        let (col, frac) = match m.kind {
            MistakeKind::Miss => (theme::RED, 1.0),
            MistakeKind::SliderBreak => (theme::ORANGE, 0.8),
            MistakeKind::Meh => (theme::YELLOW, 0.55),
            MistakeKind::Ok => (theme::GREEN_LIGHT, 0.4),
            MistakeKind::SliderEnd => (p.light3, 0.3),
        };
        painter.line_segment([pos2(x, rect.top() + 2.0), pos2(x, rect.top() + 2.0 + (height - 4.0) * frac)], Stroke::new(if m.kind == MistakeKind::Miss { 2.0 } else { 1.2 }, col));
    }
    // A/B loop region and handles.
    let handle_x = |t: Option<f64>| t.map(x_of);
    if let (Some(xa), Some(xb)) = (handle_x(app.loop_a), handle_x(app.loop_b)) {
        painter.rect_filled(Rect::from_x_y_ranges(xa..=xb, rect.y_range()), 0.0, with_alpha(p.highlight1, 0.12));
    }
    for (x, label) in [(handle_x(app.loop_a), "A"), (handle_x(app.loop_b), "B")] {
        let Some(x) = x else { continue };
        painter.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], Stroke::new(2.0, p.highlight1));
        let tab = Rect::from_center_size(pos2(x, rect.top() + 7.0), vec2(14.0, 14.0));
        painter.rect_filled(tab, 3.0, p.highlight1);
        painter.text(tab.center(), Align2::CENTER_CENTER, label, theme::bold(10.0), Color32::BLACK);
    }

    // Progress line.
    painter.rect_filled(Rect::from_min_max(pos2(rect.left(), rect.bottom() - 4.0), pos2(now_x, rect.bottom())), 2.0, p.highlight1);
    painter.line_segment([pos2(now_x, rect.top()), pos2(now_x, rect.bottom())], Stroke::new(2.0, Color32::WHITE));
    painter.circle_filled(pos2(now_x, rect.bottom() - 2.0), 5.0, Color32::WHITE);

    // Dragging near a loop handle moves it; anywhere else seeks.
    if resp.drag_started()
        && let Some(pos) = resp.interact_pointer_pos()
    {
        let near = |t: Option<f64>| t.is_some_and(|t| (x_of(t) - pos.x).abs() < 7.0);
        app.loop_drag = if near(app.loop_a) { Some(0) } else if near(app.loop_b) { Some(1) } else { None };
    }
    if resp.drag_stopped() {
        app.loop_drag = None;
    }
    if let Some(pos) = resp.interact_pointer_pos()
        && (resp.dragged() || resp.clicked())
    {
        let t = t_of(pos.x).clamp(start, end);
        match app.loop_drag {
            Some(h) => app.set_loop_point(h == 1, t),
            None => app.seek(t),
        }
    }
    if let Some(hover) = resp.hover_pos() {
        let ht = t_of(hover.x);
        let near = analysis.mistakes.iter().filter(|m| (x_of(m.time) - hover.x).abs() < 4.0).min_by(|a, b| (a.time - ht).abs().total_cmp(&(b.time - ht).abs()));
        let text = match near {
            Some(m) => format!("{} · {}: {}", fmt_time(m.time), m.kind.label(), m.detail),
            None => fmt_time(ht),
        };
        painter.line_segment([pos2(hover.x, rect.top()), pos2(hover.x, rect.bottom())], Stroke::new(1.0, with_alpha(Color32::WHITE, 0.35)));
        let galley_pos = pos2((hover.x + 8.0).min(rect.right() - 200.0), rect.top() + 4.0);
        painter.text(galley_pos, Align2::LEFT_TOP, text, theme::semibold(12.0), p.content1);
    }

    // ---- Controls ----
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let btn = |ui: &mut egui::Ui, label: &str, tip: &str| ui.add(egui::Button::new(RichText::new(label).size(15.0)).min_size(vec2(32.0, 28.0))).on_hover_text(tip).clicked();
        let mut action = None;
        if btn(ui, "⏮", "Previous mistake (,)") {
            action = Some(KeyAction::PrevMistake);
        }
        if btn(ui, "⏪", "Previous object (Shift+←)") {
            action = Some(KeyAction::PrevObject);
        }
        if btn(ui, "◀", "Previous frame (←)") {
            action = Some(KeyAction::PrevFrame);
        }
        let play_label = if app.clock.playing { "⏸" } else { "▶" };
        if ui.add(egui::Button::new(RichText::new(play_label).size(17.0).color(Color32::WHITE)).fill(p.colour3).min_size(vec2(44.0, 28.0))).on_hover_text("Play / pause (Space)").clicked() {
            action = Some(KeyAction::TogglePlay);
        }
        if btn(ui, "▶|", "Next frame (→)") {
            action = Some(KeyAction::NextFrame);
        }
        if btn(ui, "⏩", "Next object (Shift+→)") {
            action = Some(KeyAction::NextObject);
        }
        if btn(ui, "⏭", "Next mistake (.)") {
            action = Some(KeyAction::NextMistake);
        }
        ui.add_space(8.0);
        let looping = app.ab_loop().is_some();
        if btn(ui, "A", "Loop start (A)") {
            action = Some(KeyAction::LoopStart);
        }
        if btn(ui, "B", "Loop end (B)") {
            action = Some(KeyAction::LoopEnd);
        }
        let loop_btn = egui::Button::new(RichText::new("🔁").size(15.0).color(if looping { Color32::BLACK } else { p.content1 })).min_size(vec2(32.0, 28.0));
        let loop_btn = if looping { loop_btn.fill(p.highlight1) } else { loop_btn };
        if ui.add(loop_btn).on_hover_text(if looping { "Stop looping (L)" } else { "Loop the nearest mistake (L)" }).clicked() {
            action = Some(KeyAction::LoopMistake);
        }
        if let Some(a) = action {
            app.apply_key_action(a);
        }
        ui.add_space(8.0);
        let mod_rate = replay.mods.rate;
        egui::ComboBox::from_id_salt("speed").width(78.0).selected_text(format!("{:.2}x", app.speed)).show_ui(ui, |ui| {
            for sp in [0.1, 0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0] {
                ui.selectable_value(&mut app.speed, sp, format!("{sp:.2}x"));
            }
        })
        .response
        .on_hover_text("Playback speed ([ and ])");
        if (mod_rate - 1.0).abs() > 1e-6 && app.settings.apply_mod_rate {
            ui.label(theme::subtle(&p, format!("× {mod_rate:.2} mod rate")));
        }
        ui.add_space(8.0);
        let t = app.clock.time;
        ui.label(RichText::new(fmt_time(t)).font(theme::bold(15.0)).color(p.content1));
        ui.label(theme::subtle(&p, format!("/ {}", fmt_time(end))));
        let frames = &replay.frames;
        let fi = frames.partition_point(|f| f.time <= t).max(1) - 1;
        if let Some(f) = frames.get(fi) {
            let dt = frames.get(fi + 1).map(|n| n.time - f.time).unwrap_or(0.0);
            ui.separator();
            ui.label(theme::subtle(&p, format!("frame {}/{} · next +{:.0}ms · ({:.0}, {:.0})", fi + 1, frames.len(), dt, f.x, f.y)))
                .on_hover_text("Replay frame at the play head, time until the next recorded frame, and raw cursor position");
        }
    });
}

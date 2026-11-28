//! Live, time-dependent analysis panels shown next to the replay player.

use super::chart_style::{self, Chart, ChartDef};
use super::theme::{self, Palette, with_alpha};
use crate::analysis::Analysis;
use crate::analysis::judge::{ClickOutcome, Judgement, Key, MissReason};
use crate::analysis::stats::{HitSample, TimingStats};
use crate::osu::beatmap::{Beatmap, NestedKind, ObjectKind, PlayableBeatmap};
use crate::osu::osr::Replay;
use crate::settings::{PanelKind, Settings};
use egui::{Align2, Color32, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, pos2, vec2};

pub struct PanelCtx<'a> {
    pub map: &'a PlayableBeatmap,
    pub beatmap: &'a Beatmap,
    pub analysis: &'a Analysis,
    pub replay: &'a Replay,
    pub time: f64,
    pub palette: &'a Palette,
}

impl PanelCtx<'_> {
    /// Hits that happened at or before the current time.
    fn past_hits(&self) -> &[HitSample] {
        let end = self.analysis.hits.partition_point(|h| h.hit_time <= self.time);
        &self.analysis.hits[..end]
    }

    /// The object currently being played (latest started), or the next upcoming one.
    fn focus_object(&self) -> Option<usize> {
        let objs = &self.map.objects;
        if objs.is_empty() {
            return None;
        }
        let i = objs.partition_point(|o| o.start_time <= self.time + 40.0);
        if i == 0 { Some(0) } else { Some(i - 1) }
    }
}

pub fn panel_height(kind: PanelKind) -> f32 {
    match kind {
        PanelKind::LiveStats => 170.0,
        PanelKind::HitScatter => 300.0,
        PanelKind::TimingBar => 230.0,
        PanelKind::CurrentObject => 250.0,
        PanelKind::KeyTimeline => 190.0,
        PanelKind::CursorSpeed => 180.0,
        PanelKind::AimAnalysis => 240.0,
        PanelKind::TapRhythm => 200.0,
        PanelKind::Slider => 210.0,
    }
}

/// Style toolbox entries for the custom-drawn panels.
fn panel_style(kind: PanelKind) -> Option<ChartDef> {
    let judgements = |d: ChartDef, size: f32| d.points("300", theme::BLUE, size).points("100", theme::GREEN_LIGHT, size).points("50", theme::YELLOW, size);
    Some(match kind {
        PanelKind::HitScatter => judgements(ChartDef::panel("panel.scatter", kind.title()), 3.5).marker("mean", theme::PINK, 2.0),
        PanelKind::TimingBar => judgements(ChartDef::panel("panel.timing", kind.title()), 2.5).line("ticks", Color32::WHITE, 2.0).no_colour().marker("mean", theme::PINK, 6.0).line("trace", Color32::from_white_alpha(170), 1.5),
        PanelKind::KeyTimeline => ChartDef::panel("panel.keys", kind.title())
            .bars("K1 / M1", theme::PINK, 1.0)
            .bars("K2 / M2", theme::BLUE, 1.0)
            .bars("notelocked", theme::ORANGE, 1.0)
            .bars("shaken", theme::RED_LIGHT, 1.0)
            .points("notes", Color32::WHITE, 4.5)
            .no_colour(),
        PanelKind::CursorSpeed => ChartDef::panel("panel.speed", kind.title()).line("speed", theme::BLUE, 2.0).line("upcoming", with_alpha(theme::BLUE, 0.3), 1.2),
        PanelKind::AimAnalysis => judgements(ChartDef::panel("panel.aim", kind.title()), 4.0).marker("mean", theme::PINK, 5.0).bars("lead bars", Color32::WHITE, 1.0).no_colour(),
        PanelKind::TapRhythm => ChartDef::panel("panel.rhythm", kind.title()).bars("on time", theme::BLUE, 1.0).bars("late", theme::YELLOW, 1.0).bars("early", theme::PINK, 1.0),
        PanelKind::Slider => ChartDef::panel("panel.slider", kind.title())
            .line("distance", theme::BLUE, 1.8)
            .points("part hit", theme::GREEN_LIGHT, 4.0)
            .points("part missed", theme::RED, 4.0)
            .marker("follow circle", with_alpha(theme::YELLOW, 0.6), 1.0)
            .bars("tracking", with_alpha(theme::GREEN, 0.12), 1.0)
            .line("spinner RPM", theme::PINK, 2.0),
        PanelKind::LiveStats | PanelKind::CurrentObject => return None,
    })
}

/// Judgement colour as styled in this panel (misses keep the theme colour).
fn jcol(ch: &Chart, j: Judgement) -> Color32 {
    match j {
        Judgement::Great | Judgement::Ok | Judgement::Meh => ch.colour(j.label()),
        Judgement::Miss => theme::judgement_colour(j),
    }
}

fn jshown(ch: &Chart, j: Judgement) -> bool {
    j == Judgement::Miss || ch.shown(j.label())
}

pub fn show_panel(ui: &mut egui::Ui, kind: PanelKind, ctx: &PanelCtx, settings: &mut Settings, min_height: f32) {
    let p = ctx.palette;
    theme::card(p).show(ui, |ui| {
        let mut chart = None;
        ui.set_min_height(min_height.max(panel_height(kind)));
        ui.set_width(ui.available_width());
        egui::Sides::new().show(
            ui,
            |ui| {
                ui.label(RichText::new(kind.title()).font(theme::bold(14.5)).color(p.content1)).on_hover_text(kind.description());
            },
            |ui| {
                if let Some(def) = panel_style(kind) {
                    chart = Some(chart_style::button(ui, p, &mut settings.chart_styles, def));
                }
                match kind {
                PanelKind::HitScatter => {
                    ui.add(egui::DragValue::new(&mut settings.scatter_history).range(1..=500).prefix("last ")).on_hover_text("Number of recent hits shown");
                    ui.toggle_value(&mut settings.scatter_movement_frame, "⟳ travel").on_hover_text(
                        "Rotate each hit so the direction you were moving points up: dots above the centre are overshoots, below are undershoots",
                    );
                }
                PanelKind::TimingBar => {
                    ui.add(egui::DragValue::new(&mut settings.scatter_history).range(1..=500).prefix("last "));
                }
                PanelKind::KeyTimeline | PanelKind::CursorSpeed => {
                    ui.add(egui::DragValue::new(&mut settings.timeline_window_ms).range(250.0..=10000.0).speed(50.0).suffix(" ms")).on_hover_text("Time window shown");
                }
                _ => {}
                }
            },
        );
        let ch = chart.unwrap_or_else(|| chart_style::button_less(ChartDef::panel("panel.none", "")));
        ui.add_space(4.0);
        match kind {
            PanelKind::LiveStats => live_stats(ui, ctx),
            PanelKind::HitScatter => hit_scatter(ui, ctx, settings, &ch),
            PanelKind::TimingBar => timing(ui, ctx, settings, &ch),
            PanelKind::CurrentObject => current_object(ui, ctx),
            PanelKind::KeyTimeline => key_timeline(ui, ctx, settings, &ch),
            PanelKind::CursorSpeed => cursor_speed(ui, ctx, settings, &ch),
            PanelKind::AimAnalysis => aim_analysis(ui, ctx, settings, &ch),
            PanelKind::TapRhythm => tap_rhythm(ui, ctx, &ch),
            PanelKind::Slider => slider_spinner(ui, ctx, &ch),
        }
    });
}

fn kv(ui: &mut egui::Ui, p: &Palette, k: &str, v: impl Into<String>, colour: Color32) {
    ui.label(RichText::new(k).color(p.light3).font(theme::medium(12.5)));
    ui.label(RichText::new(v.into()).color(colour).font(theme::semibold(13.5)));
    ui.end_row();
}

fn live_stats(ui: &mut egui::Ui, ctx: &PanelCtx) {
    let p = ctx.palette;
    let (counts, combo) = ctx.analysis.sim.state_at(ctx.time);
    let hits = ctx.past_hits();
    let ts = TimingStats::from_errors(&hits.iter().map(|h| h.error).collect::<Vec<_>>());
    let breaks = ctx
        .analysis
        .sim
        .results
        .iter()
        .filter(|r| r.slider.as_ref().is_some_and(|s| s.broke_combo() && r.judgement != Judgement::Miss) && r.judged_at <= ctx.time)
        .count();
    let notelocks = ctx.analysis.sim.clicks.iter().take_while(|c| c.time <= ctx.time).filter(|c| matches!(c.outcome, ClickOutcome::Notelocked(_))).count();
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new(format!("{combo}x")).font(theme::bold(30.0)).color(Color32::WHITE));
            ui.label(theme::subtle(p, format!("max {}x / {}x", counts.max_combo, ctx.map.max_combo)));
        });
        ui.add_space(16.0);
        ui.vertical(|ui| {
            ui.label(RichText::new(format!("{:.2}%", counts.accuracy() * 100.0)).font(theme::bold(30.0)).color(p.content1));
            ui.horizontal(|ui| {
                for (n, j) in [(counts.n300, Judgement::Great), (counts.n100, Judgement::Ok), (counts.n50, Judgement::Meh), (counts.miss, Judgement::Miss)] {
                    ui.label(RichText::new(format!("{n}")).font(theme::bold(14.0)).color(theme::judgement_colour(j)));
                    ui.label(theme::subtle(p, j.label()));
                }
            });
        });
    });
    ui.add_space(6.0);
    egui::Grid::new("live-stats-grid").num_columns(4).spacing([14.0, 3.0]).show(ui, |ui| {
        ui.label(RichText::new("UR").color(p.light3));
        ui.label(RichText::new(format!("{:.1}", ts.ur)).font(theme::semibold(13.5)).color(p.content1));
        ui.label(RichText::new("Mean").color(p.light3));
        ui.label(RichText::new(format!("{:+.1}ms", ts.mean)).font(theme::semibold(13.5)).color(p.content1));
        ui.end_row();
        ui.label(RichText::new("Slider breaks").color(p.light3));
        ui.label(RichText::new(breaks.to_string()).font(theme::semibold(13.5)).color(if breaks > 0 { theme::ORANGE } else { p.content1 }));
        ui.label(RichText::new("Notelocks").color(p.light3));
        ui.label(RichText::new(notelocks.to_string()).font(theme::semibold(13.5)).color(if notelocks > 0 { theme::ORANGE } else { p.content1 }));
        ui.end_row();
        let kps = ctx.analysis.keys.kps.iter().rev().find(|(t, _)| *t <= ctx.time).map(|x| x.1).unwrap_or(0.0);
        let bpm = ctx.beatmap.timing_point_at(ctx.time).map(|t| 60000.0 / t.beat_length * ctx.replay.mods.rate).unwrap_or(0.0);
        ui.label(RichText::new("Taps/sec").color(p.light3));
        ui.label(RichText::new(format!("{kps:.0}")).font(theme::semibold(13.5)).color(p.content1));
        ui.label(RichText::new("BPM").color(p.light3));
        ui.label(RichText::new(format!("{bpm:.0}")).font(theme::semibold(13.5)).color(p.content1));
        ui.end_row();
    });
}

fn hit_scatter(ui: &mut egui::Ui, ctx: &PanelCtx, settings: &Settings, ch: &Chart) {
    let p = ctx.palette;
    let hits = ctx.past_hits();
    let n = settings.scatter_history.max(1);
    let recent = &hits[hits.len().saturating_sub(n)..];
    let size = (ui.available_width() * 0.55).clamp(120.0, 250.0);
    ui.horizontal(|ui| {
        let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
        let painter = ui.painter_at(rect);
        let c = rect.center();
        let rr = size * 0.36; // circle radius on screen
        painter.rect_filled(rect, 8.0, p.background5);
        painter.circle_filled(c, rr, with_alpha(p.dark2, 0.8));
        painter.circle_stroke(c, rr, Stroke::new(2.0, p.light4));
        painter.circle_stroke(c, rr * 0.5, Stroke::new(1.0, with_alpha(p.light4, 0.4)));
        painter.line_segment([c - vec2(rr * 1.3, 0.0), c + vec2(rr * 1.3, 0.0)], Stroke::new(1.0, with_alpha(p.light4, 0.25)));
        painter.line_segment([c - vec2(0.0, rr * 1.3), c + vec2(0.0, rr * 1.3)], Stroke::new(1.0, with_alpha(p.light4, 0.25)));
        if settings.scatter_movement_frame {
            painter.text(c - vec2(0.0, rr * 1.3), Align2::CENTER_BOTTOM, "overshoot ↑", theme::regular(10.5), p.light3);
            painter.text(c + vec2(0.0, rr * 1.3), Align2::CENTER_TOP, "undershoot ↓", theme::regular(10.5), p.light3);
        }
        let radius = ctx.map.difficulty.radius;
        let to_screen = |h: &HitSample| -> Pos2 {
            let (x, y) = if settings.scatter_movement_frame && (h.along != 0.0 || h.perp != 0.0) {
                // Direction of travel points up.
                (h.perp, -h.along)
            } else {
                (h.offset.x, h.offset.y)
            };
            let v = vec2(x, y) / radius * rr;
            let len = v.length();
            let max = size * 0.48;
            c + if len > max { v / len * max } else { v }
        };
        let mut hovered: Option<&HitSample> = None;
        for (k, h) in recent.iter().enumerate() {
            if !jshown(ch, h.judgement) {
                continue;
            }
            let age = (recent.len() - 1 - k) as f32 / recent.len().max(1) as f32;
            let pos = to_screen(h);
            let newest = k + 1 == recent.len();
            let col = jcol(ch, h.judgement);
            let size = if h.judgement == Judgement::Miss { 3.5 } else { ch.size(h.judgement.label()) };
            painter.circle_filled(pos, if newest { size * 1.7 } else { size }, with_alpha(col, 1.0 - age * 0.75));
            if newest {
                painter.circle_stroke(pos, 9.0, Stroke::new(1.5, Color32::WHITE));
            }
            if resp.hover_pos().is_some_and(|hp| hp.distance(pos) < 6.0) {
                hovered = Some(h);
            }
        }
        if !recent.is_empty() && ch.shown("mean") {
            let (sx, sy) = recent.iter().fold((0.0f32, 0.0f32), |(ax, ay), h| {
                let q = to_screen(h) - c;
                (ax + q.x, ay + q.y)
            });
            let m = c + vec2(sx, sy) / recent.len() as f32;
            let stroke = Stroke::new(ch.size("mean"), ch.colour("mean"));
            painter.line_segment([m - vec2(6.0, 0.0), m + vec2(6.0, 0.0)], stroke);
            painter.line_segment([m - vec2(0.0, 6.0), m + vec2(0.0, 6.0)], stroke);
        }
        if let Some(h) = hovered {
            resp.on_hover_text(format!("Object #{}\n{:+.1}ms · {:.1}px from centre\nalong {:+.1}px / across {:+.1}px", h.object + 1, h.error, h.offset.length(), h.along, h.perp));
        }
        ui.vertical(|ui| {
            if recent.is_empty() {
                ui.label(theme::subtle(p, "–"));
                return;
            }
            let n = recent.len() as f32;
            let mean_dist = recent.iter().map(|h| h.offset.length()).sum::<f32>() / n;
            let mean_along = recent.iter().map(|h| h.along).sum::<f32>() / n;
            let mean_x = recent.iter().map(|h| h.offset.x).sum::<f32>() / n;
            let mean_y = recent.iter().map(|h| h.offset.y).sum::<f32>() / n;
            egui::Grid::new("scatter-grid").num_columns(2).spacing([10.0, 3.0]).show(ui, |ui| {
                kv(ui, p, "Hits", format!("{}", recent.len()), p.content1);
                kv(ui, p, "Avg distance", format!("{:.1}px", mean_dist), p.content1);
                kv(ui, p, "", format!("{:.0}% of radius", mean_dist / radius * 100.0), p.light2);
                kv(ui, p, "Bias", format!("{:+.1}, {:+.1}px", mean_x, mean_y), p.content1);
                let col = if mean_along.abs() > radius * 0.12 { theme::YELLOW } else { p.content1 };
                kv(ui, p, "Along travel", format!("{:+.1}px", mean_along), col);
                if let Some(h) = recent.last() {
                    kv(ui, p, "Last hit", format!("{:.1}px", h.offset.length()), jcol(ch, h.judgement));
                }
            });
            ui.add_space(4.0);
        });
    });
}

fn timing(ui: &mut egui::Ui, ctx: &PanelCtx, settings: &Settings, ch: &Chart) {
    let p = ctx.palette;
    let d = ctx.map.difficulty;
    let hits = ctx.past_hits();
    let n = settings.scatter_history.max(1);
    let recent = &hits[hits.len().saturating_sub(n)..];
    let ts = TimingStats::from_errors(&recent.iter().map(|h| h.error).collect::<Vec<_>>());
    // Big hit error meter.
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
    let painter = ui.painter_at(rect);
    let c = rect.center();
    let px = rect.width() * 0.46 / d.window_50 as f32;
    for (w, col) in [(d.window_50, ch.colour("50")), (d.window_100, ch.colour("100")), (d.window_300, ch.colour("300"))] {
        painter.rect_filled(Rect::from_center_size(c, vec2(w as f32 * px * 2.0, 8.0)), 4.0, with_alpha(col, 0.75));
    }
    painter.text(rect.left_bottom() + vec2(4.0, -2.0), Align2::LEFT_BOTTOM, "early", theme::regular(10.5), p.light3);
    painter.text(rect.right_bottom() + vec2(-4.0, -2.0), Align2::RIGHT_BOTTOM, "late", theme::regular(10.5), p.light3);
    painter.line_segment([c - vec2(0.0, 18.0), c + vec2(0.0, 18.0)], Stroke::new(2.0, Color32::WHITE));
    for (k, h) in recent.iter().enumerate() {
        if !ch.shown("ticks") || !jshown(ch, h.judgement) {
            continue;
        }
        let age = (recent.len() - 1 - k) as f32 / recent.len().max(1) as f32;
        let x = c.x + (h.error as f32 * px).max(-rect.width() / 2.0 + 2.0).min((rect.width() / 2.0 - 2.0).max(0.0));
        let width = ch.size("ticks") * if k + 1 == recent.len() { 1.5 } else { 1.0 };
        painter.line_segment([pos2(x, c.y - 14.0), pos2(x, c.y + 14.0)], Stroke::new(width, with_alpha(jcol(ch, h.judgement), 1.0 - age * 0.8)));
    }
    if !recent.is_empty() && ch.shown("mean") {
        let x = c.x + ts.mean as f32 * px;
        let s = ch.size("mean");
        painter.add(egui::Shape::convex_polygon(vec![pos2(x, c.y - 16.0), pos2(x - s, c.y - 16.0 - s * 7.0 / 6.0), pos2(x + s, c.y - 16.0 - s * 7.0 / 6.0)], ch.colour("mean"), Stroke::NONE));
    }
    // Sparkline of errors.
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 90.0), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 6.0, p.background5);
    let mid = rect.center().y;
    let yscale = rect.height() * 0.45 / d.window_50 as f32;
    for (w, col) in [(d.window_100, ch.colour("100")), (d.window_300, ch.colour("300"))] {
        let band = Rect::from_x_y_ranges(rect.x_range(), (mid - w as f32 * yscale)..=(mid + w as f32 * yscale));
        painter.rect_filled(band, 0.0, with_alpha(col, 0.07));
    }
    painter.line_segment([pos2(rect.left(), mid), pos2(rect.right(), mid)], Stroke::new(1.0, with_alpha(p.light4, 0.6)));
    if recent.len() >= 2 {
        let step = rect.width() / (recent.len() - 1) as f32;
        let pts: Vec<Pos2> = recent.iter().enumerate().map(|(k, h)| pos2(rect.left() + k as f32 * step, mid + (h.error as f32 * yscale).max(-rect.height() / 2.0).min((rect.height() / 2.0).max(0.0)))).collect();
        if ch.shown("trace") {
            painter.line(pts.clone(), Stroke::new(ch.size("trace"), ch.colour("trace")));
        }
        for (q, h) in pts.iter().zip(recent) {
            if jshown(ch, h.judgement) {
                let size = if h.judgement == Judgement::Miss { 2.5 } else { ch.size(h.judgement.label()) };
                painter.circle_filled(*q, size, jcol(ch, h.judgement));
            }
        }
    }
    painter.text(rect.left_top() + vec2(4.0, 2.0), Align2::LEFT_TOP, "early ↑", theme::regular(10.0), p.light3);
    painter.text(rect.left_bottom() + vec2(4.0, -2.0), Align2::LEFT_BOTTOM, "late ↓", theme::regular(10.0), p.light3);
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        let last = recent.last().map(|h| format!("{:+.1}ms", h.error)).unwrap_or("–".into());
        ui.label(RichText::new(format!("Last {last}")).font(theme::semibold(13.0)).color(p.content1));
        ui.label(theme::subtle(p, format!("· mean {:+.1}ms · UR {:.0} · {} early / {} late", ts.mean, ts.ur, ts.early, ts.late)));
    });
}

fn current_object(ui: &mut egui::Ui, ctx: &PanelCtx) {
    let p = ctx.palette;
    let Some(i) = ctx.focus_object() else { return };
    let o = &ctx.map.objects[i];
    let res = &ctx.analysis.sim.results[i];
    let c = ctx.analysis.contexts[i];
    let judged = res.judged_at <= ctx.time;
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("#{}  {}", i + 1, o.kind.name())).font(theme::bold(18.0)).color(Color32::WHITE));
        if judged {
            theme::pill(ui, res.judgement.label(), theme::judgement_colour(res.judgement), Color32::BLACK);
        } else {
            theme::pill(ui, "upcoming", p.dark1, p.content1);
        }
        theme::pill(ui, c.pattern.label(), p.background2, p.content2);
    });
    egui::Grid::new("current-object").num_columns(4).spacing([12.0, 3.0]).show(ui, |ui| {
        let snap = if c.snap > 0.0 { snap_label(c.snap) } else { "–".into() };
        ui.label(RichText::new("Time").color(p.light3));
        ui.label(crate::analysis::fmt_time(o.start_time));
        ui.label(RichText::new("Snap").color(p.light3));
        ui.label(format!("{snap} ({:.0}ms)", if c.gap.is_finite() { c.gap } else { 0.0 }));
        ui.end_row();
        ui.label(RichText::new("Spacing").color(p.light3));
        ui.label(format!("{:.0}px ({:.1}× radius)", c.spacing, c.spacing / ctx.map.difficulty.radius));
        ui.label(RichText::new("Angle").color(p.light3));
        ui.label(c.angle.map(|a| format!("{a:.0}°")).unwrap_or("–".into()));
        ui.end_row();
        if judged
            && let Some(h) = res.hit {
                ui.label(RichText::new("Hit error").color(p.light3));
                ui.label(RichText::new(format!("{:+.1}ms", h.error)).color(theme::judgement_colour(h.judgement)).font(theme::semibold(13.5)));
                ui.label(RichText::new("Aim").color(p.light3));
                ui.label(format!("{:.1}px ({:.0}%)", h.offset.length(), h.offset.length() / ctx.map.difficulty.radius * 100.0));
                ui.end_row();
                ui.label(RichText::new("Key").color(p.light3));
                ui.label(h.key.label());
                let lead = ctx.analysis.hits.iter().find(|x| x.object == i).and_then(|x| x.arrival_lead);
                ui.label(RichText::new("Cursor arrived").color(p.light3));
                ui.label(lead.map(|l| format!("{l:.0}ms before click")).unwrap_or("–".into()));
                ui.end_row();
                if let Some(r) = ctx.analysis.reaction.get(i) {
                    ui.label(RichText::new("Reaction").color(p.light3)).on_hover_text("The note appeared after the previous one was done: time until the cursor started moving towards it");
                    ui.label(format!("{:.0}ms after it appeared", r.reaction));
                    ui.end_row();
                }
            }
    });
    if judged
        && let Some(reason) = &res.miss_reason {
            let text = match reason {
                MissReason::Aim { distance_from_edge, time_error } => format!("Aim: {distance_from_edge:.0} px outside ({time_error:+.0} ms)"),
                MissReason::TooEarly { time_error } => format!("Too early: {:.0} ms", -time_error),
                MissReason::Notelock { blocking_object } => format!("Notelocked by #{}", blocking_object + 1),
                MissReason::SpinnerIncomplete { progress } => format!("Spinner {:.0}%", progress * 100.0),
                MissReason::Skipped { by } => format!("Skipped: #{} hit first", by + 1),
                other => other.label().to_string(),
            };
            ui.add_space(4.0);
            ui.label(RichText::new(format!("⚠ {text}")).color(theme::RED_LIGHT).font(theme::semibold(13.0)));
        }
    if let Some(sl) = &res.slider {
        let dropped = sl.nested.iter().filter(|n| !n.hit && n.time <= ctx.time).count();
        ui.label(theme::subtle(p, format!("Slider {}/{} · {} dropped · {} ticks · {} repeats", sl.nested.iter().filter(|n| n.hit && n.time <= ctx.time).count() + sl.head_hit as usize, sl.total(), dropped, sl.nested.iter().filter(|n| n.kind == NestedKind::Tick).count(), o.slider.as_ref().map(|s| s.span_count - 1).unwrap_or(0))));
    }
}

pub fn snap_label(snap: f64) -> String {
    const DIVS: [(f64, &str); 9] = [(0.25, "4/1"), (0.5, "2/1"), (1.0, "1/1"), (1.5, "2/3"), (2.0, "1/2"), (3.0, "1/3"), (4.0, "1/4"), (6.0, "1/6"), (8.0, "1/8")];
    let best = DIVS.iter().min_by(|a, b| ((a.0 - snap).abs() / a.0).total_cmp(&((b.0 - snap).abs() / b.0))).unwrap();
    if (best.0 - snap).abs() / best.0 < 0.08 { best.1.to_string() } else { format!("1/{snap:.1}") }
}

fn key_timeline(ui: &mut egui::Ui, ctx: &PanelCtx, settings: &Settings, ch: &Chart) {
    let p = ctx.palette;
    let w = settings.timeline_window_ms;
    let (t0, t1) = (ctx.time - w * 0.6, ctx.time + w * 0.4);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 150.0), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 6.0, p.background5);
    let label_w = 42.0;
    let x_of = |t: f64| rect.left() + label_w + ((t - t0) / (t1 - t0)) as f32 * (rect.width() - label_w);
    let rows = ["Notes", "K1", "K2", "M1", "M2"];
    let row_h = rect.height() / rows.len() as f32;
    for (r, name) in rows.iter().enumerate() {
        let y = rect.top() + r as f32 * row_h;
        painter.text(pos2(rect.left() + 4.0, y + row_h / 2.0), Align2::LEFT_CENTER, *name, theme::semibold(10.5), p.light3);
        if r > 0 {
            painter.line_segment([pos2(rect.left() + label_w, y), pos2(rect.right(), y)], Stroke::new(0.5, with_alpha(p.light4, 0.3)));
        }
    }
    // Notes row: object durations + start markers coloured by result.
    for (i, o) in ctx.map.objects.iter().enumerate() {
        if o.end_time < t0 {
            continue;
        }
        if o.start_time > t1 {
            break;
        }
        let res = &ctx.analysis.sim.results[i];
        let col = if res.judged_at <= ctx.time { theme::judgement_colour(res.judgement) } else { p.light2 };
        let y = rect.top() + row_h / 2.0;
        if o.kind != ObjectKind::Circle {
            painter.rect_filled(Rect::from_min_max(pos2(x_of(o.start_time), y - 3.0), pos2(x_of(o.end_time), y + 3.0)), 3.0, with_alpha(col, 0.35));
        }
        if ch.shown("notes") {
            painter.circle_filled(pos2(x_of(o.start_time), y), ch.size("notes"), col);
        }
        // Faint guide line across key rows.
        painter.line_segment([pos2(x_of(o.start_time), rect.top() + row_h), pos2(x_of(o.start_time), rect.bottom())], Stroke::new(1.0, with_alpha(col, 0.18)));
    }
    // Key holds.
    for c in &ctx.analysis.sim.clicks {
        if c.release_time < t0 {
            continue;
        }
        if c.time > t1 {
            break;
        }
        let row = 1 + c.key.index();
        let y = rect.top() + row as f32 * row_h;
        let end = if c.release_time.is_finite() { c.release_time } else { ctx.time.max(c.time) };
        let end = if c.time <= ctx.time { end.min(ctx.time.max(c.time + 1.0)).max(c.time) } else { end };
        let series = match (c.outcome, c.key) {
            (ClickOutcome::Notelocked(_), _) => "notelocked",
            (ClickOutcome::Shaken(_), _) => "shaken",
            (_, Key::K1 | Key::M1) => "K1 / M1",
            _ => "K2 / M2",
        };
        if !ch.shown(series) {
            continue;
        }
        let alpha = if c.time > ctx.time { 0.3 } else { 0.9 };
        let pad = 4.0 + (row_h - 8.0) * (1.0 - ch.size(series)) / 2.0;
        painter.rect_filled(Rect::from_min_max(pos2(x_of(c.time), y + pad), pos2(x_of(end).max(x_of(c.time) + 2.0), y + row_h - pad)), 3.0, with_alpha(ch.colour(series), alpha));
    }
    let nx = x_of(ctx.time);
    painter.line_segment([pos2(nx, rect.top()), pos2(nx, rect.bottom())], Stroke::new(2.0, Color32::WHITE));
    if let Some(hp) = resp.hover_pos() {
        let ht = t0 + ((hp.x - rect.left() - label_w) / (rect.width() - label_w)) as f64 * (t1 - t0);
        resp.on_hover_text(format!("{:+.0}ms from now", ht - ctx.time));
    }
}

fn cursor_speed(ui: &mut egui::Ui, ctx: &PanelCtx, settings: &Settings, ch: &Chart) {
    let p = ctx.palette;
    let w = settings.timeline_window_ms;
    let (t0, t1) = (ctx.time - w * 0.6, ctx.time + w * 0.4);
    let speed = &ctx.analysis.cursor.speed;
    let a = speed.partition_point(|x| x.0 < t0);
    let b = speed.partition_point(|x| x.0 <= t1);
    let slice = &speed[a..b];
    let max = slice.iter().map(|x| x.1).fold(0.5f64, f64::max);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 130.0), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 6.0, p.background5);
    let x_of = |t: f64| rect.left() + ((t - t0) / (t1 - t0)) as f32 * rect.width();
    let y_of = |v: f64| rect.bottom() - 4.0 - (v / max) as f32 * (rect.height() - 10.0);
    for o in ctx.map.objects.iter().filter(|o| o.start_time >= t0 && o.start_time <= t1) {
        painter.line_segment([pos2(x_of(o.start_time), rect.top()), pos2(x_of(o.start_time), rect.bottom())], Stroke::new(1.0, with_alpha(p.light4, 0.35)));
    }
    let past: Vec<Pos2> = slice.iter().filter(|x| x.0 <= ctx.time).map(|x| pos2(x_of(x.0), y_of(x.1))).collect();
    let future: Vec<Pos2> = slice.iter().filter(|x| x.0 >= ctx.time).map(|x| pos2(x_of(x.0), y_of(x.1))).collect();
    if past.len() > 1 && ch.shown("speed") {
        painter.line(past, Stroke::new(ch.size("speed"), ch.colour("speed")));
    }
    if future.len() > 1 && ch.shown("upcoming") {
        painter.line(future, Stroke::new(ch.size("upcoming"), ch.colour("upcoming")));
    }
    let nx = x_of(ctx.time);
    painter.line_segment([pos2(nx, rect.top()), pos2(nx, rect.bottom())], Stroke::new(2.0, Color32::WHITE));
    let cur = speed.get(speed.partition_point(|x| x.0 <= ctx.time).saturating_sub(1)).map(|x| x.1).unwrap_or(0.0);
    painter.text(rect.left_top() + vec2(6.0, 4.0), Align2::LEFT_TOP, format!("{:.0} px/s", cur * 1000.0), theme::bold(14.0), Color32::WHITE);
    painter.text(rect.right_top() + vec2(-6.0, 4.0), Align2::RIGHT_TOP, format!("peak {:.0} px/s", max * 1000.0), theme::regular(11.0), p.light3);
    ui.label(theme::subtle(p, "px/s"));
}

fn aim_analysis(ui: &mut egui::Ui, ctx: &PanelCtx, settings: &Settings, ch: &Chart) {
    let p = ctx.palette;
    let radius = ctx.map.difficulty.radius;
    let hits = ctx.past_hits();
    let n = settings.scatter_history.max(1);
    let recent: Vec<&HitSample> = hits[hits.len().saturating_sub(n)..].iter().filter(|h| h.along != 0.0 || h.perp != 0.0).collect();
    // Overshoot strip.
    ui.label(RichText::new("Overshoot / undershoot (recent hits along the direction of travel)").color(p.light3).font(theme::medium(12.0)));
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 6.0, p.background5);
    let c = rect.center();
    let px = rect.width() * 0.45 / radius;
    painter.rect_filled(Rect::from_center_size(c, vec2(radius * px * 2.0, 6.0)), 3.0, with_alpha(p.light4, 0.35));
    painter.line_segment([c - vec2(0.0, 14.0), c + vec2(0.0, 14.0)], Stroke::new(1.5, Color32::WHITE));
    painter.text(rect.left_center() + vec2(4.0, 0.0), Align2::LEFT_CENTER, "short", theme::regular(10.0), p.light3);
    painter.text(rect.right_center() - vec2(4.0, 0.0), Align2::RIGHT_CENTER, "past", theme::regular(10.0), p.light3);
    for (k, h) in recent.iter().enumerate() {
        if !jshown(ch, h.judgement) {
            continue;
        }
        let age = (recent.len() - 1 - k) as f32 / recent.len().max(1) as f32;
        let x = c.x + (h.along * px).max(-rect.width() / 2.0 + 4.0).min((rect.width() / 2.0 - 4.0).max(0.0));
        let size = if h.judgement == Judgement::Miss { 4.0 } else { ch.size(h.judgement.label()) };
        painter.circle_filled(pos2(x, c.y), size, with_alpha(jcol(ch, h.judgement), 1.0 - age * 0.75));
    }
    if !recent.is_empty() && ch.shown("mean") {
        let m = recent.iter().map(|h| h.along).sum::<f32>() / recent.len() as f32;
        let x = c.x + m * px;
        let s = ch.size("mean");
        painter.add(egui::Shape::convex_polygon(vec![pos2(x, c.y - 9.0), pos2(x - s, c.y - 9.0 - s * 1.4), pos2(x + s, c.y - 9.0 - s * 1.4)], ch.colour("mean"), Stroke::NONE));
    }
    ui.add_space(6.0);
    // Arrival lead bars.
    ui.label(RichText::new("How long the cursor was on each note before you clicked").color(p.light3).font(theme::medium(12.0)));
    let leads: Vec<(f64, Judgement)> = hits[hits.len().saturating_sub(n)..].iter().map(|h| (h.arrival_lead.unwrap_or(0.0), h.judgement)).collect();
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 70.0), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 6.0, p.background5);
    if !leads.is_empty() && ch.shown("lead bars") {
        let max = leads.iter().map(|l| l.0).fold(50.0, f64::max).min(400.0);
        let bw = rect.width() / leads.len() as f32;
        let gap = bw * (1.0 - ch.size("lead bars")) / 2.0 + 1.0;
        for (k, (l, j)) in leads.iter().enumerate() {
            let h = ((l / max).min(1.0) as f32) * (rect.height() - 6.0);
            let r = Rect::from_min_max(pos2(rect.left() + k as f32 * bw + gap, rect.bottom() - 3.0 - h), pos2(rect.left() + (k + 1) as f32 * bw - gap, rect.bottom() - 3.0));
            painter.rect_filled(r, 2.0, with_alpha(jcol(ch, *j), 0.8));
        }
        painter.text(rect.right_top() + vec2(-4.0, 3.0), Align2::RIGHT_TOP, format!("max {max:.0}ms"), theme::regular(10.0), p.light3);
    }
    // Next object distance.
    if let Some(next) = ctx.map.objects.iter().find(|o| o.start_time > ctx.time && o.kind != ObjectKind::Spinner) {
        let (cursor, _) = crate::analysis::judge::cursor_at(&ctx.replay.frames, ctx.time);
        let dist = cursor.distance(next.pos);
        let dt = next.start_time - ctx.time;
        ui.label(theme::subtle(p, format!("next {dist:.0} px / {dt:.0} ms → {:.0} px/s", if dt > 0.0 { (dist - radius).max(0.0) as f64 / dt * 1000.0 } else { 0.0 })));
    }
}

fn tap_rhythm(ui: &mut egui::Ui, ctx: &PanelCtx, ch: &Chart) {
    let p = ctx.palette;
    // Consecutive hits on consecutive objects: actual interval vs. expected.
    let hits = ctx.past_hits();
    let mut pairs: Vec<(f64, f64, usize)> = Vec::new(); // (expected, actual, object)
    for w in hits.windows(2) {
        if w[1].object == w[0].object + 1 {
            let expected = ctx.map.objects[w[1].object].start_time - ctx.map.objects[w[0].object].start_time;
            if expected < 600.0 {
                pairs.push((expected, w[1].hit_time - w[0].hit_time, w[1].object));
            }
        }
    }
    let recent = &pairs[pairs.len().saturating_sub(24)..];
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 120.0), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 6.0, p.background5);
    let mid = rect.center().y;
    painter.line_segment([pos2(rect.left(), mid), pos2(rect.right(), mid)], Stroke::new(1.0, with_alpha(p.light4, 0.6)));
    painter.text(rect.left_top() + vec2(4.0, 2.0), Align2::LEFT_TOP, "dragging (late) ↑", theme::regular(10.0), p.light3);
    painter.text(rect.left_bottom() + vec2(4.0, -2.0), Align2::LEFT_BOTTOM, "rushing (early) ↓", theme::regular(10.0), p.light3);
    if !recent.is_empty() {
        let max = recent.iter().map(|(e, a, _)| (a - e).abs()).fold(10.0, f64::max).min(80.0);
        let bw = rect.width() / recent.len() as f32;
        for (k, (e, a, _)) in recent.iter().enumerate() {
            let dev = a - e;
            let h = ((dev / max).clamp(-1.0, 1.0) as f32) * (rect.height() / 2.0 - 12.0);
            let series = if dev.abs() < 5.0 { "on time" } else if dev > 0.0 { "late" } else { "early" };
            if !ch.shown(series) {
                continue;
            }
            let gap = (bw - 3.0) * (1.0 - ch.size(series)) / 2.0 + 1.5;
            let x0 = rect.left() + k as f32 * bw + gap;
            let x1 = rect.left() + (k + 1) as f32 * bw - gap;
            let r = if h > 0.0 { Rect::from_min_max(pos2(x0, mid - h), pos2(x1, mid)) } else { Rect::from_min_max(pos2(x0, mid), pos2(x1, mid - h)) };
            painter.rect_filled(r, 2.0, ch.colour(series));
        }
        painter.text(rect.right_top() + vec2(-4.0, 2.0), Align2::RIGHT_TOP, format!("±{max:.0}ms"), theme::regular(10.0), p.light3);
    }
    if let Some(&(e, a, _)) = recent.last() {
        let map_bpm = ctx.beatmap.timing_point_at(ctx.time).map(|t| 60000.0 / t.beat_length * ctx.replay.mods.rate).unwrap_or(0.0);
        // Your tempo relative to the map: the same rhythm played with your recent intervals.
        let n = recent.len().min(8);
        let (se, sa) = recent[recent.len() - n..].iter().fold((0.0, 0.0), |(x, y), (e, a, _)| (x + e, y + a));
        let yours = if sa > 0.0 { map_bpm * se / sa } else { 0.0 };
        ui.label(theme::subtle(p, format!("gap {a:.0} / {e:.0} ms · {yours:.0} vs {map_bpm:.0} BPM ({n})")));
    } else {
        ui.label(theme::subtle(p, "–"));
    }
}

fn slider_spinner(ui: &mut egui::Ui, ctx: &PanelCtx, ch: &Chart) {
    let p = ctx.palette;
    // Most recent slider/spinner that has started.
    let idx = ctx.map.objects.iter().enumerate().rev().find(|(_, o)| o.kind != ObjectKind::Circle && o.start_time <= ctx.time + 200.0).map(|(i, _)| i);
    let Some(i) = idx else {
        ui.label(theme::subtle(p, "–"));
        return;
    };
    let o = &ctx.map.objects[i];
    let res = &ctx.analysis.sim.results[i];
    ui.label(RichText::new(format!("#{} {}", i + 1, o.kind.name())).font(theme::semibold(14.0)).color(p.content1));
    if let (Some(sl), Some(sd)) = (&res.slider, &o.slider) {
        // Ball distance over the slider.
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 120.0), Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 6.0, p.background5);
        let (t0, t1) = (o.start_time - 50.0, o.end_time + 50.0);
        let x_of = |t: f64| rect.left() + ((t - t0) / (t1 - t0)) as f32 * rect.width();
        let r = ctx.map.difficulty.radius;
        let maxd = r * 4.0;
        let y_of = |d: f32| rect.bottom() - 4.0 - (d / maxd).min(1.0) * (rect.height() - 10.0);
        // Tracking intervals.
        if ch.shown("tracking") {
            for &(a, b) in &sl.tracking {
                painter.rect_filled(Rect::from_min_max(pos2(x_of(a), rect.top()), pos2(x_of(b), rect.bottom())), 0.0, ch.colour("tracking"));
            }
        }
        if ch.shown("follow circle") {
            let col = ch.colour("follow circle");
            painter.line_segment([pos2(rect.left(), y_of(r * 2.4)), pos2(rect.right(), y_of(r * 2.4))], Stroke::new(ch.size("follow circle"), col));
            painter.text(pos2(rect.left() + 4.0, y_of(r * 2.4) - 2.0), Align2::LEFT_BOTTOM, "follow circle", theme::regular(10.0), col);
        }
        painter.line_segment([pos2(rect.left(), y_of(r)), pos2(rect.right(), y_of(r))], Stroke::new(1.0, with_alpha(p.light2, 0.5)));
        let mut pts = Vec::new();
        let mut t = o.start_time;
        while t <= o.end_time {
            let (cur, _) = crate::analysis::judge::cursor_at(&ctx.replay.frames, t);
            pts.push(pos2(x_of(t), y_of(cur.distance(o.position_at(t)))));
            t += 8.0;
        }
        if pts.len() > 1 && ch.shown("distance") {
            painter.line(pts, Stroke::new(ch.size("distance"), ch.colour("distance")));
        }
        for n in &sl.nested {
            let series = if n.hit { "part hit" } else { "part missed" };
            if ch.shown(series) {
                painter.circle_filled(pos2(x_of(n.time), y_of(n.cursor_distance)), ch.size(series), ch.colour(series));
            }
        }
        let nx = x_of(ctx.time);
        if nx >= rect.left() && nx <= rect.right() {
            painter.line_segment([pos2(nx, rect.top()), pos2(nx, rect.bottom())], Stroke::new(2.0, Color32::WHITE));
        }
        ui.label(theme::subtle(
            p,
            format!(
                "{}/{} parts · {} span(s) · {:.0} ms",
                sl.hits(),
                sl.total(),
                sd.span_count,
                o.duration()
            ),
        ));
        if let Some(m) = ctx.analysis.sliders.get(i) {
            let left = m.left_early.map(|l| format!("left {l:.0} ms early · ")).unwrap_or_default();
            ui.label(theme::subtle(
                p,
                format!("{left}ball distance {:.0} px avg / {:.0} max · {:.0} px/s", m.mean_ball_distance, m.max_ball_distance, m.speed * 1000.0),
            ));
        }
    } else if let Some(sp) = &res.spinner {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 120.0), Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 6.0, p.background5);
        let rate = ctx.replay.mods.rate;
        let max = sp.rpm.iter().map(|x| x.1 * rate).fold(500.0, f64::max);
        let (t0, t1) = (o.start_time, o.end_time.max(o.start_time + 1.0));
        let x_of = |t: f64| rect.left() + ((t - t0) / (t1 - t0)) as f32 * rect.width();
        let y_of = |v: f64| rect.bottom() - 4.0 - (v / max) as f32 * (rect.height() - 10.0);
        let pts: Vec<Pos2> = sp.rpm.iter().map(|&(t, v)| pos2(x_of(t), y_of(v * rate))).collect();
        if pts.len() > 1 && ch.shown("spinner RPM") {
            painter.line(pts, Stroke::new(ch.size("spinner RPM"), ch.colour("spinner RPM")));
        }
        painter.line_segment([pos2(rect.left(), y_of(477.0)), pos2(rect.right(), y_of(477.0))], Stroke::new(1.0, with_alpha(p.light2, 0.5)));
        painter.text(pos2(rect.left() + 4.0, y_of(477.0) - 2.0), Align2::LEFT_BOTTOM, "477 RPM cap", theme::regular(10.0), p.light3);
        let nx = x_of(ctx.time);
        if nx >= rect.left() && nx <= rect.right() {
            painter.line_segment([pos2(nx, rect.top()), pos2(nx, rect.bottom())], Stroke::new(2.0, Color32::WHITE));
        }
        ui.label(theme::subtle(p, format!("{:.1} / {} spins · avg {:.0} · peak {:.0} RPM", sp.rotations, sp.required, sp.avg_rpm * rate, sp.max_rpm * rate)));
    }
    let _ = StrokeKind::Inside;
}

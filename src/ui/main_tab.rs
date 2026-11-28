//! "main" tab: live replay player (left) + live analysis panels (right).

use super::app::{App, SessionStatus, Tab};
use super::panels::{self, PanelCtx};
use super::playfield::{self, Ghost, PlayfieldInput, View};
use super::theme::{self, with_alpha};
use egui::{Align2, Color32, Rect, RichText, Sense, UiBuilder, vec2};

#[derive(Default)]
pub struct MainState {
    pub zoom: f32,
    pub pan: egui::Vec2,
}

impl MainState {
    pub fn reset_view(&mut self) {
        self.zoom = 1.0;
        self.pan = egui::Vec2::ZERO;
    }
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    if app.main_state.zoom == 0.0 {
        app.main_state.reset_view();
    }
    let p = app.palette;
    let Some(session) = app.active_session() else {
        welcome(app, ui);
        return;
    };
    if session.status != SessionStatus::Ready {
        status_screen(app, ui);
        return;
    }
    let (Some(map), Some(analysis), Some(beatmap)) = (session.map.clone(), session.analysis.clone(), session.beatmap.clone()) else { return };
    let replay = session.replay.clone();

    let full = ui.available_rect_before_wrap();
    let split = full.left() + full.width() * 0.5;
    let left = Rect::from_min_max(full.min, egui::pos2(split - 4.0, full.bottom()));
    let right = Rect::from_min_max(egui::pos2(split + 4.0, full.top()), full.max);

    // ---- Left: player ----
    ui.scope_builder(UiBuilder::new().max_rect(left.shrink2(vec2(8.0, 8.0))), |ui| {
        let controls_h = 104.0;
        let field_rect = Rect::from_min_max(ui.max_rect().min, egui::pos2(ui.max_rect().right(), ui.max_rect().bottom() - controls_h));
        let resp = ui.allocate_rect(field_rect, Sense::click_and_drag());
        // Zoom (scroll) and pan (drag) on the playfield.
        if resp.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll.abs() > 0.0 {
                let before = View::fit(field_rect, app.main_state.zoom, app.main_state.pan);
                let anchor = resp.hover_pos().map(|hp| before.to_osu(hp));
                app.main_state.zoom = (app.main_state.zoom * (1.0 + scroll * 0.0015)).clamp(0.5, 8.0);
                if let (Some(a), Some(hp)) = (anchor, resp.hover_pos()) {
                    let after = View::fit(field_rect, app.main_state.zoom, app.main_state.pan);
                    let moved = after.to_osu(hp);
                    app.main_state.pan += egui::vec2(a.x - moved.x, a.y - moved.y);
                }
            }
        }
        if resp.dragged() {
            let v = View::fit(field_rect, app.main_state.zoom, app.main_state.pan);
            app.main_state.pan -= resp.drag_delta() / v.scale;
        }
        if resp.double_clicked() {
            app.main_state.reset_view();
        } else if resp.clicked() {
            app.apply_key_action(super::app::KeyAction::TogglePlay);
        }
        let view = View::fit(field_rect, app.main_state.zoom, app.main_state.pan);
        let ghosts: Vec<Ghost> = app
            .sessions
            .iter()
            .enumerate()
            .filter(|(i, s)| *i != app.active && s.ghost && s.replay.beatmap_md5 == replay.beatmap_md5 && s.ready())
            .map(|(_, s)| Ghost { replay: &s.replay, colour: s.colour, name: s.replay.player.clone() })
            .collect();
        let session = app.active_session().unwrap();
        let input = PlayfieldInput { session, map: &map, analysis: &analysis, time: app.clock.time, settings: &app.settings, palette: &p, ghosts };
        let painter = ui.painter_at(field_rect);
        playfield::draw(&painter, field_rect, view, &input);
        if (app.main_state.zoom - 1.0).abs() > 0.01 {
            painter.text(field_rect.left_top() + vec2(14.0, 30.0), Align2::LEFT_TOP, format!("zoom {:.1}× (Z to reset)", app.main_state.zoom), theme::semibold(11.0), p.light2);
        }
        if let Some(hp) = resp.hover_pos() {
            let o = view.to_osu(hp);
            painter.text(field_rect.left_bottom() + vec2(14.0, -52.0), Align2::LEFT_BOTTOM, format!("({:.0}, {:.0})", o.x, o.y), theme::regular(11.0), with_alpha(p.light2, 0.8));
        }
        if session.track.is_none() && !session.audio_note.is_empty() {
            painter.text(field_rect.center_top() + vec2(0.0, 8.0), Align2::CENTER_TOP, format!("🔇 {}", session.audio_note), theme::regular(11.5), with_alpha(p.light2, 0.85));
        }
        ui.scope_builder(UiBuilder::new().max_rect(Rect::from_min_max(egui::pos2(field_rect.left(), field_rect.bottom() + 6.0), ui.max_rect().max)), |ui| {
            super::timeline::show(app, ui);
        });
    });

    // ---- Right: live panels ----
    ui.scope_builder(UiBuilder::new().max_rect(right.shrink2(vec2(6.0, 8.0))), |ui| {
        let mut sa = egui::ScrollArea::vertical().auto_shrink([false, false]);
        if let Some(off) = app.debug_scroll {
            sa = sa.vertical_scroll_offset(off);
        }
        sa.show(ui, |ui| {
            let ctx = PanelCtx { map: &map, beatmap: &beatmap, analysis: &analysis, replay: &replay, time: app.clock.time, palette: &p };
            let cols = app.settings.panel_columns.clamp(1, 3);
            let kinds = app.settings.panels.clone();
            let mut settings = app.settings.clone();
            let gap = 8.0;
            let avail = ui.available_width() - 4.0;
            let col_w = ((avail - gap * (cols as f32 - 1.0)) / cols as f32).max(200.0);
            for row in kinds.chunks(cols) {
                let row_h = row.iter().map(|k| panels::panel_height(*k)).fold(0.0, f32::max);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for k in row {
                        ui.vertical(|ui| {
                            ui.set_width(col_w);
                            panels::show_panel(ui, *k, &ctx, &mut settings, row_h);
                        });
                    }
                });
                ui.add_space(gap);
            }
            app.settings = settings;
        });
    });
}

fn welcome(app: &mut App, ui: &mut egui::Ui) {
    let p = app.palette;
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() * 0.22);
        ui.label(RichText::new("osu! replay viewer").font(theme::bold(40.0)).color(p.content1));
        ui.add_space(6.0);
        ui.label(RichText::new("Drop .osr replays here (plus .osz/.osu beatmaps if needed) to analyse them.").font(theme::regular(16.0)).color(p.light2));
        ui.add_space(20.0);
        ui.horizontal(|ui| {
            let w = 330.0;
            ui.add_space((ui.available_width() - w).max(0.0) / 2.0);
            if ui.add(egui::Button::new(RichText::new("📂  Open replay").font(theme::bold(16.0)).color(Color32::WHITE)).fill(p.colour3).min_size(vec2(160.0, 40.0))).clicked() {
                app.open_dialog();
            }
            if ui.add(egui::Button::new(RichText::new("▶  Try the demo").font(theme::bold(16.0))).min_size(vec2(160.0, 40.0))).clicked() {
                app.load_demo();
            }
        });
        ui.add_space(24.0);
        let hint = if app.library.is_empty() {
            "Tip: add your osu! Songs folder in settings so beatmaps and music are found automatically."
        } else {
            "Beatmaps are found automatically from your indexed Songs folders."
        };
        ui.label(theme::subtle(&p, hint));
    });
}

fn status_screen(app: &mut App, ui: &mut egui::Ui) {
    let p = app.palette;
    let Some(s) = app.active_session() else { return };
    let status = s.status.clone();
    let title = s.title();
    let md5 = s.replay.beatmap_md5.clone();
    let summary = s.replay.summary_line();
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() * 0.2);
        theme::card(&p).show(ui, |ui| {
            ui.set_max_width(640.0);
            ui.label(RichText::new(&title).font(theme::bold(20.0)).color(p.content1));
            ui.label(theme::subtle(&p, summary));
            ui.add_space(10.0);
            let (text, colour, busy) = match &status {
                SessionStatus::FindingBeatmap => ("Looking for the beatmap…".to_string(), p.content2, true),
                SessionStatus::LookingUpOnline => ("Looking up the beatmap on osu.ppy.sh…".to_string(), p.content2, true),
                SessionStatus::Downloading => ("Downloading the .osu file…".to_string(), p.content2, true),
                SessionStatus::Analysing => ("Simulating judgements and analysing…".to_string(), p.content2, true),
                SessionStatus::NeedBeatmap(m) => (m.clone(), theme::YELLOW, false),
                SessionStatus::Unsupported(m) => (m.clone(), theme::YELLOW, false),
                SessionStatus::Failed(m) => (format!("Something went wrong: {m}"), theme::RED_LIGHT, false),
                SessionStatus::Ready => (String::new(), p.content2, false),
            };
            ui.horizontal(|ui| {
                if busy {
                    ui.spinner();
                }
                ui.label(RichText::new(text).color(colour));
            });
            if matches!(status, SessionStatus::NeedBeatmap(_) | SessionStatus::Failed(_)) {
                ui.add_space(8.0);
                ui.label(theme::subtle(&p, format!("Beatmap MD5: {md5}")));
                ui.horizontal(|ui| {
                    if ui.button("📂 Locate .osu / .osz…").clicked()
                        && let Some(files) = rfd::FileDialog::new().add_filter("Beatmaps", &["osu", "osz"]).pick_files() {
                            app.open_paths(files);
                        }
                    if ui.button("⚙ Beatmap folders").clicked() {
                        app.tab = Tab::Settings;
                        app.settings_section = 4;
                    }
                    if ui.button("↻ Retry").clicked() {
                        let i = app.active;
                        app.resolve_beatmap(i);
                    }
                });
            }
        });
    });
    let _ = vec2(0.0, 0.0);
}

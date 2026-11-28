//! "history" tab: every replay seen so far, trends over time, and all attempts on one map.

use super::app::{App, Tab};
use super::theme::{self, with_alpha};
use crate::history::HistoryEntry;
use egui::RichText;
use super::chart_style::{self, ChartDef};
use egui_plot::{Line, PlotPoints, Points};

/// How many attempts "Compare" opens at most.
const MAX_COMPARE: usize = 8;

#[derive(Default)]
pub struct HistoryState {
    pub search: String,
    /// Beatmap MD5 of the selected map (same-map view).
    pub map: Option<String>,
    pub mods: Option<String>,
}

/// `YYYY-MM-DD` from unix seconds (proleptic Gregorian, UTC).
pub fn fmt_date(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (m <= 2) as i64;
    format!("{y:04}-{m:02}-{d:02}")
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.palette;
    let mut sa = egui::ScrollArea::vertical().auto_shrink([false, false]);
    if let Some(off) = app.debug_scroll {
        sa = sa.vertical_scroll_offset(off);
    }
    let mut open: Vec<std::path::PathBuf> = Vec::new();
    let mut compare = false;
    let mut remove = None;
    sa.show(ui, |ui| {
        egui::Frame::new().inner_margin(egui::Margin::same(16)).show(ui, |ui| {
            let st = &mut app.history_state;
            // ---- Filters ----
            ui.horizontal(|ui| {
                ui.label(RichText::new("History").font(theme::bold(22.0)).color(p.content1));
                ui.add_space(12.0);
                ui.add(egui::TextEdit::singleline(&mut st.search).hint_text("🔍 map / player").desired_width(220.0));
                let mut mods: Vec<String> = app.history.entries.values().map(|e| e.mods.clone()).collect();
                mods.sort();
                mods.dedup();
                egui::ComboBox::from_id_salt("history-mods").selected_text(st.mods.clone().unwrap_or_else(|| "All mods".into())).show_ui(ui, |ui| {
                    ui.selectable_value(&mut st.mods, None, "All mods");
                    for m in mods {
                        ui.selectable_value(&mut st.mods, Some(m.clone()), m);
                    }
                });
                if !app.settings.replay_folders.is_empty() && ui.button("⟳").on_hover_text("Scan replay folders").clicked() {
                    let known = app.history.paths();
                    app.importer.scan(&app.settings.replay_folders, &known);
                }
                let pending: Vec<_> = app.history.entries.values().filter(|e| e.stats.as_ref().is_none_or(|s| s.hits == 0)).map(|e| e.path.clone()).collect();
                if !pending.is_empty() && ui.button(format!("Analyse {}", pending.len())).on_hover_text("Analyse replays that are missing stats (beatmap now available, or saved by an older version)").clicked() {
                    app.importer.requeue(pending);
                }
                if ui.button("📁").on_hover_text("Replay folders (Settings → Beatmaps)").clicked() {
                    app.tab = Tab::Settings;
                    app.settings_section = 4;
                }
            });

            let search = st.search.to_lowercase();
            let mut rows: Vec<&HistoryEntry> = app
                .history
                .entries
                .values()
                .filter(|e| st.map.as_ref().is_none_or(|m| *m == e.beatmap_md5))
                .filter(|e| st.mods.as_ref().is_none_or(|m| *m == e.mods))
                .filter(|e| search.is_empty() || e.title().to_lowercase().contains(&search) || e.player.to_lowercase().contains(&search))
                .collect();
            rows.sort_by_key(|e| std::cmp::Reverse(e.played_at));

            if let Some(md5) = st.map.clone() {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let title = app.history.entries.values().find(|e| e.beatmap_md5 == md5).map(|e| e.title()).unwrap_or(md5.clone());
                    ui.label(RichText::new(title).font(theme::semibold(16.0)).color(p.content1));
                    ui.label(theme::subtle(&p, format!("{} attempts", rows.len())));
                    let n = rows.len().min(MAX_COMPARE);
                    if n >= 1 && ui.add(egui::Button::new(RichText::new(format!("Compare {n}")).color(egui::Color32::WHITE)).fill(p.colour3)).on_hover_text("Open in Compare with ghost cursors").clicked() {
                        compare = true;
                        open = rows.iter().take(n).map(|e| e.path.clone()).collect();
                    }
                    if ui.small_button("✖").clicked() {
                        st.map = None;
                    }
                });
            }

            if app.history.entries.is_empty() {
                ui.add_space(30.0);
                ui.vertical_centered(|ui| ui.label(theme::subtle(&p, "No replays yet")));
                return;
            }

            // ---- Trends ----
            let mut analysed: Vec<&HistoryEntry> = rows.iter().copied().filter(|e| e.stats.is_some()).collect();
            analysed.sort_by_key(|e| e.played_at);
            let timings: Vec<_> = analysed.iter().filter_map(|e| e.stats.as_ref()).map(|s| s.timing()).collect();
            if let Some(est) = crate::analysis::offset::combine(&timings) {
                ui.add_space(10.0);
                ui.horizontal(|ui| theme::offset_tile(ui, &p, Some(est)));
            }
            if analysed.len() >= 2 {
                ui.add_space(10.0);
                let x = |e: &HistoryEntry| e.played_at as f64 / 86_400.0;
                type Metric = (&'static str, &'static str, fn(&HistoryEntry) -> f64, egui::Color32);
                let metrics: [Metric; 5] = [
                    ("history.ur", "UR", |e| e.stats.as_ref().map_or(0.0, |s| s.ur), theme::BLUE),
                    ("history.mean", "Mean error (ms)", |e| e.stats.as_ref().map_or(0.0, |s| s.mean_error), theme::YELLOW),
                    ("history.aim", "Aim error (px)", |e| e.stats.as_ref().map_or(0.0, |s| s.aim_error), theme::PINK),
                    ("history.accuracy", "Accuracy (%)", |e| e.accuracy * 100.0, theme::GREEN_LIGHT),
                    ("history.misses", "Misses", |e| e.misses as f64, theme::RED),
                ];
                ui.columns(5, |cols| {
                    for (col, (id, name, f, colour)) in cols.iter_mut().zip(metrics) {
                        theme::card(&p).show(col, |ui| {
                            let ch = chart_style::title(ui, &p, &mut app.settings.chart_styles, ChartDef::new(id, name, 150.0).points("plays", colour, 3.0).line("trend", with_alpha(colour, 0.5), 1.2));
                            let pts: Vec<[f64; 2]> = analysed.iter().map(|e| [x(e), f(e)]).collect();
                            ch.plot(("history", name))
                                .allow_scroll(false)
                                .allow_drag(false)
                                .allow_zoom(false)
                                .x_axis_formatter(|m, _| fmt_date((m.value * 86_400.0) as i64))
                                .label_formatter(|h| match h {
                                    egui_plot::HoverPosition::NearDataPoint { position: v, .. } => Some(format!("{}\n{:.2}", fmt_date((v.x * 86_400.0) as i64), v.y)),
                                    egui_plot::HoverPosition::Elsewhere { .. } => None,
                                })
                                .show(ui, |pu| {
                                    // One line per segment: plays hours apart make near-vertical turns, which
                                    // egui's stroke joins would draw as long spikes.
                                    if ch.shown("trend") {
                                        for w in pts.windows(2) {
                                            pu.line(Line::new(name, PlotPoints::new(w.to_vec())).color(ch.colour("trend")).width(ch.size("trend")));
                                        }
                                    }
                                    if ch.shown("plays") {
                                        pu.points(Points::new(name, PlotPoints::new(pts)).color(ch.colour("plays")).radius(ch.size("plays")));
                                    }
                                });
                        });
                    }
                });
            }

            // ---- Table ----
            ui.add_space(10.0);
            theme::card(&p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::Grid::new("history-table").striped(true).num_columns(14).spacing([14.0, 5.0]).show(ui, |ui| {
                    for h in ["Date", "Map", "Player", "Mods", "", "★", "pp", "Acc", "Miss", "Combo", "UR", "Mean", "Aim", ""] {
                        ui.label(RichText::new(h).font(theme::semibold(12.0)).color(p.light3));
                    }
                    ui.end_row();
                    for e in rows.iter().take(500) {
                        ui.label(fmt_date(e.played_at));
                        let title = super::app::truncate(&e.title(), 52);
                        if ui.add(egui::Label::new(RichText::new(title).color(p.content1)).sense(egui::Sense::click())).on_hover_text("All attempts on this map").clicked() {
                            st.map = Some(e.beatmap_md5.clone());
                        }
                        ui.label(&e.player);
                        ui.label(&e.mods);
                        ui.label(RichText::new(&e.grade).font(theme::bold(13.0)).color(theme::rank_colour(&e.grade)));
                        match e.stats.as_ref().filter(|s| s.stars > 0.0) {
                            Some(s) => {
                                ui.label(format!("{:.2}", s.stars));
                                ui.label(RichText::new(format!("{:.0}", s.pp)).color(theme::PINK));
                            }
                            None => {
                                ui.label(RichText::new("–").color(p.light4));
                                ui.label(RichText::new("–").color(p.light4));
                            }
                        }
                        ui.label(format!("{:.2}%", e.accuracy * 100.0));
                        ui.label(e.misses.to_string());
                        ui.label(match e.map_max_combo {
                            Some(m) => format!("{}/{m}x", e.max_combo),
                            None => format!("{}x", e.max_combo),
                        });
                        match &e.stats {
                            Some(s) => {
                                ui.label(format!("{:.1}", s.ur));
                                ui.label(format!("{:+.1}", s.mean_error));
                                ui.label(format!("{:.1}", s.aim_error));
                            }
                            None => {
                                for _ in 0..3 {
                                    ui.label(RichText::new("–").color(p.light4));
                                }
                            }
                        }
                        ui.horizontal(|ui| {
                            if ui.small_button("▶").on_hover_text("Open").clicked() {
                                open = vec![e.path.clone()];
                            }
                            if ui.small_button("✖").on_hover_text("Remove from history").clicked() {
                                remove = Some(e.key.clone());
                            }
                        });
                        ui.end_row();
                    }
                });
            });
        });
    });
    if let Some(k) = remove {
        app.history.remove(&k);
    }
    if !open.is_empty() {
        let existing: Vec<_> = open.iter().filter(|p| p.is_file()).cloned().collect();
        if existing.len() < open.len() {
            app.toast("Replay file no longer exists", theme::YELLOW);
        }
        if compare {
            app.ghost_paths.extend(existing.iter().cloned());
            // Already-open replays just get their ghost enabled.
            for s in app.sessions.iter_mut() {
                if s.path.as_ref().is_some_and(|p| existing.contains(p)) {
                    s.ghost = true;
                }
            }
            app.tab = Tab::Compare;
        } else {
            app.tab = Tab::Main;
        }
        app.open_paths(existing);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn dates() {
        assert_eq!(super::fmt_date(0), "1970-01-01");
        assert_eq!(super::fmt_date(1_764_288_000), "2025-11-28");
        assert_eq!(super::fmt_date(951_782_400), "2000-02-29");
    }
}

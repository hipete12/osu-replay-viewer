//! "compare" tab: side-by-side statistics for every loaded replay and overlays for the same map.

use super::app::{App, SessionStatus, Tab};
use super::theme::{self, with_alpha};
use crate::analysis::insights::fmt_time;
use crate::analysis::stats::rolling_timing;
use egui::RichText;
use egui_plot::{Legend, Line, Plot, PlotPoints};

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.palette;
    {
    let mut sa = egui::ScrollArea::vertical().auto_shrink([false, false]);
    if let Some(off) = app.debug_scroll {
        sa = sa.vertical_scroll_offset(off);
    }
    sa
}
.show(ui, |ui| {
        egui::Frame::new().inner_margin(egui::Margin::same(16)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Compare replays").font(theme::bold(22.0)).color(p.content1));
                ui.add_space(12.0);
                if ui.button("📂 Add replays…").clicked() {
                    app.open_dialog();
                }
            });
            ui.label(theme::subtle(&p, "Load several replays (yours or others', same map or different) to compare them. Replays of the active map can be shown as ghost cursors in the player."));
            ui.add_space(10.0);
            if app.sessions.is_empty() {
                ui.label(theme::subtle(&p, "No replays loaded."));
                return;
            }
            let active_md5 = app.active_session().map(|s| s.replay.beatmap_md5.clone()).unwrap_or_default();
            let mut make_active = None;
            let mut close = None;
            theme::card(&p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::Grid::new("compare-table").striped(true).num_columns(14).spacing([12.0, 6.0]).show(ui, |ui| {
                    for h in ["", "Player", "Beatmap", "Mods", "Acc", "Misses", "Combo", "UR", "Mean", "Aim err", "Cursor lead", "Alt.", "Ghost", ""] {
                        ui.label(RichText::new(h).font(theme::semibold(12.0)).color(p.light3));
                    }
                    ui.end_row();
                    let active = app.active;
                    for (i, s) in app.sessions.iter_mut().enumerate() {
                        let (r, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                        ui.painter().circle_filled(r.center(), 5.0, s.colour);
                        let name = if i == active { RichText::new(&s.replay.player).font(theme::bold(13.5)).color(p.content1) } else { RichText::new(&s.replay.player).color(p.content2) };
                        if ui.add(egui::Label::new(name).sense(egui::Sense::click())).on_hover_text("Make this the active replay").clicked() {
                            make_active = Some(i);
                        }
                        let title = s.beatmap.as_ref().map(|b| format!("{} [{}]", b.metadata.title, b.metadata.version)).unwrap_or_else(|| "(beatmap missing)".into());
                        ui.label(super::app::truncate(&title, 38));
                        ui.label(s.replay.mods.display());
                        ui.label(format!("{:.2}%", s.replay.accuracy() * 100.0));
                        if let (Some(a), SessionStatus::Ready) = (&s.analysis, &s.status) {
                            ui.label(a.sim.counts.miss.to_string());
                            ui.label(format!("{}x", s.replay.max_combo));
                            ui.label(format!("{:.1}", a.timing.ur));
                            ui.label(format!("{:+.1}", a.timing.mean));
                            ui.label(format!("{:.1}px", a.mean_aim_error));
                            ui.label(a.mean_arrival_lead.map(|l| format!("{l:.0}ms")).unwrap_or("–".into()));
                            ui.label(a.keys.stream_alternation.map(|x| format!("{:.0}%", x * 100.0)).unwrap_or("–".into()));
                            if i != active && s.replay.beatmap_md5 == active_md5 {
                                ui.checkbox(&mut s.ghost, "").on_hover_text("Show this cursor in the player");
                            } else {
                                ui.label("");
                            }
                        } else {
                            for _ in 0..7 {
                                ui.label("–");
                            }
                            ui.label("");
                        }
                        if ui.small_button("✖").on_hover_text("Close").clicked() {
                            close = Some(i);
                        }
                        ui.end_row();
                    }
                });
            });
            if let Some(i) = make_active {
                app.set_active(i);
            }
            if let Some(i) = close {
                app.close_session(i);
                return;
            }
            ui.add_space(10.0);
            let ready: Vec<_> = app.sessions.iter().filter(|s| s.ready() && s.analysis.is_some()).collect();
            if ready.len() < 2 {
                ui.label(theme::subtle(&p, "Load at least two analysed replays to see the comparison charts."));
                return;
            }
            let mut jump = None;
            ui.columns(2, |cols| {
                theme::card(&p).show(&mut cols[0], |ui| {
                    theme::section_title(ui, &p, "Hit error distributions");
                    Plot::new("cmp-dist").height(240.0).allow_scroll(false).legend(Legend::default()).show(ui, |pu| {
                        for s in &ready {
                            let a = s.analysis.as_ref().unwrap();
                            let bin = 2.0;
                            let mut bins = std::collections::BTreeMap::<i64, u32>::new();
                            for h in &a.hits {
                                *bins.entry((h.error / bin).floor() as i64).or_default() += 1;
                            }
                            let n = a.hits.len().max(1) as f64;
                            let pts: Vec<[f64; 2]> = bins.iter().map(|(&b, &c)| [(b as f64 + 0.5) * bin, c as f64 / n * 100.0]).collect();
                            pu.line(Line::new(format!("{} ({})", s.replay.player, s.replay.mods.display()), PlotPoints::new(pts)).color(s.colour).width(2.0));
                        }
                    });
                    ui.label(theme::subtle(&p, "% of hits per 2ms bin"));
                });
                theme::card(&p).show(&mut cols[1], |ui| {
                    theme::section_title(ui, &p, "Rolling unstable rate");
                    let window = app.settings.rolling_window;
                    let resp = Plot::new("cmp-ur").height(240.0).allow_scroll(false).legend(Legend::default()).x_axis_formatter(|m, _| fmt_time(m.value)).show(ui, |pu| {
                        for s in &ready {
                            let a = s.analysis.as_ref().unwrap();
                            let pts: Vec<[f64; 2]> = rolling_timing(&a.hits, window).iter().map(|r| [r.0, r.2]).collect();
                            pu.line(Line::new(s.replay.player.clone(), PlotPoints::new(pts)).color(s.colour).width(1.6));
                        }
                        pu.pointer_coordinate()
                    });
                    if resp.response.clicked() {
                        jump = resp.inner.map(|c| c.x);
                    }
                    ui.label(theme::subtle(&p, format!("UR over the previous {window} hits (only meaningful between replays of the same map)")));
                });
            });
            // Per-object comparison for replays of the active map.
            let same: Vec<_> = ready.iter().filter(|s| s.replay.beatmap_md5 == active_md5).collect();
            if same.len() >= 2 {
                ui.add_space(10.0);
                theme::card(&p).show(ui, |ui| {
                    theme::section_title(ui, &p, "Same map: hit error per note");
                    ui.label(theme::subtle(&p, "Each line is one replay's timing on every note of the active map. Where the lines split apart, the players handled that part differently."));
                    let resp = Plot::new("cmp-objects").height(260.0).allow_scroll(false).legend(Legend::default()).x_axis_formatter(|m, _| fmt_time(m.value)).show(ui, |pu| {
                        for s in &same {
                            let a = s.analysis.as_ref().unwrap();
                            let pts: Vec<[f64; 2]> = a.hits.iter().map(|h| [h.time, h.error]).collect();
                            pu.line(Line::new(s.replay.player.clone(), PlotPoints::new(pts)).color(with_alpha(s.colour, 0.8)).width(1.2));
                        }
                        pu.pointer_coordinate()
                    });
                    if resp.response.clicked() {
                        jump = resp.inner.map(|c| c.x);
                    }
                });
            }
            if let Some(t) = jump {
                app.seek(t - 500.0);
                app.tab = Tab::Main;
            }
        });
    });
}

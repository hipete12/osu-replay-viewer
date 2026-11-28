//! "overview" tab: whole-replay summary, charts and tables.

use super::app::{App, SessionStatus, Tab};
use super::chart_style::{self, ChartDef};
use super::panels::snap_label;
use super::theme::{self, Palette, with_alpha};
use crate::analysis::Analysis;
use crate::analysis::fmt_time;
use crate::analysis::judge::{Judgement, MissReason};
use crate::analysis::stats::{BucketStats, MistakeKind, TimingStats, rolling_timing};
use crate::osu::beatmap::ObjectKind;
use egui::{Color32, RichText, vec2};
use egui_plot::{Bar, BarChart, HLine, Line, PlotPoints, Points, VLine};

#[derive(Default)]
pub struct OverviewState {
    pub mistake_filter: Option<MistakeKind>,
    pub aim_filter: AimFilter,
}

/// Which hits the aim charts show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AimFilter {
    #[default]
    All,
    Streams,
    Jumps,
    SharpAngles,
    AfterSliders,
}

impl AimFilter {
    const ALL: [AimFilter; 5] = [AimFilter::All, AimFilter::Streams, AimFilter::Jumps, AimFilter::SharpAngles, AimFilter::AfterSliders];

    fn label(self) -> &'static str {
        match self {
            AimFilter::All => "All notes",
            AimFilter::Streams => "Streams",
            AimFilter::Jumps => "Jumps",
            AimFilter::SharpAngles => "Sharp angles (≤ 60°)",
            AimFilter::AfterSliders => "After sliders",
        }
    }

    fn keep(self, h: &crate::analysis::stats::HitSample, a: &Analysis, map: &crate::osu::beatmap::PlayableBeatmap) -> bool {
        use crate::analysis::stats::Pattern;
        let ctx = &a.contexts[h.object];
        match self {
            AimFilter::All => true,
            AimFilter::Streams => matches!(ctx.pattern, Pattern::Stream | Pattern::Burst),
            AimFilter::Jumps => ctx.pattern == Pattern::Jump,
            // The angle at the previous note is the turn you make to reach this one.
            AimFilter::SharpAngles => h.object > 0 && a.contexts[h.object - 1].angle.is_some_and(|ang| ang <= 60.0),
            AimFilter::AfterSliders => h.object > 0 && map.objects[h.object - 1].kind == ObjectKind::Slider,
        }
    }
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.palette;
    let Some(s) = app.active_session() else {
        ui.centered_and_justified(|ui| ui.label(theme::subtle(&p, "No replay")));
        return;
    };
    if s.status != SessionStatus::Ready {
        ui.centered_and_justified(|ui| ui.label(theme::subtle(&p, "Not ready")));
        return;
    }
    let (Some(map), Some(a), Some(beatmap)) = (s.map.clone(), s.analysis.clone(), s.beatmap.clone()) else { return };
    let replay = s.replay.clone();
    let mut jump: Option<f64> = None;

    {
    let mut sa = egui::ScrollArea::vertical().auto_shrink([false, false]);
    if let Some(off) = app.debug_scroll {
        sa = sa.vertical_scroll_offset(off);
    }
    sa
}
.show(ui, |ui| {
        ui.add_space(10.0);
        egui::Frame::new().inner_margin(egui::Margin::symmetric(16, 0)).show(ui, |ui| {
            header(app, ui);
            ui.add_space(12.0);
            stat_tiles(ui, &p, &a, &replay, &map);
            ui.add_space(12.0);

            let rate = replay.mods.rate;
            let d = map.difficulty;
            // ---------- Timing charts ----------
            ui.columns(2, |cols| {
                theme::card(&p).show(&mut cols[0], |ui| {
                    let rolling = rolling_timing(&a.hits, app.settings.rolling_window);
                    let def = ChartDef::new("overview.errors-time", "Hit errors over time", 240.0)
                        .legend()
                        .points("300", theme::BLUE, 2.0)
                        .points("100", theme::GREEN_LIGHT, 2.0)
                        .points("50", theme::YELLOW, 2.0)
                        .line("rolling mean", theme::PINK, 2.0)
                        .marker("miss", with_alpha(theme::RED, 0.45), 1.0)
                        .marker("hit windows", Color32::WHITE, 1.0)
                        .no_colour();
                    let ch = chart_style::title(ui, &p, &mut app.settings.chart_styles, def);
                    let resp = ch.plot("errors-time").allow_scroll(false).link_axis(egui::Id::unique("timeline-x"), [true, false]).x_axis_formatter(|m, _| fmt_time(m.value)).show(ui, |pu| {
                        if ch.shown("hit windows") {
                            let alpha = 0.35;
                            for (w, c) in [(d.window_50, ch.colour("50")), (d.window_100, ch.colour("100")), (d.window_300, ch.colour("300"))] {
                                pu.hline(HLine::new("", w).color(with_alpha(c, alpha)).width(ch.size("hit windows")));
                                pu.hline(HLine::new("", -w).color(with_alpha(c, alpha)).width(ch.size("hit windows")));
                            }
                        }
                        for j in [Judgement::Great, Judgement::Ok, Judgement::Meh] {
                            if !ch.shown(j.label()) {
                                continue;
                            }
                            let pts: Vec<[f64; 2]> = a.hits.iter().filter(|h| h.judgement == j).map(|h| [h.time, h.error]).collect();
                            pu.points(Points::new(j.label(), PlotPoints::new(pts)).color(ch.colour(j.label())).radius(ch.size(j.label())));
                        }
                        if ch.shown("rolling mean") {
                            let mean: Vec<[f64; 2]> = rolling.iter().map(|r| [r.0, r.1]).collect();
                            pu.line(Line::new("rolling mean", PlotPoints::new(mean)).color(ch.colour("rolling mean")).width(ch.size("rolling mean")));
                        }
                        if ch.shown("miss") {
                            for r in a.sim.results.iter().filter(|r| r.judgement == Judgement::Miss) {
                                pu.vline(VLine::new("miss", map.objects[r.index].start_time).color(ch.colour("miss")).width(ch.size("miss")));
                            }
                        }
                        pu.pointer_coordinate()
                    });
                    if resp.response.clicked()
                        && let Some(c) = resp.inner {
                            jump = Some(c.x);
                        }
                });
                theme::card(&p).show(&mut cols[1], |ui| {
                    let def = ChartDef::new("overview.errors-hist", "Hit error distribution", 240.0)
                        .bars("300", theme::BLUE, 0.9)
                        .bars("100", theme::GREEN_LIGHT, 0.9)
                        .bars("50", theme::YELLOW, 0.9)
                        .marker("mean", theme::PINK, 2.0)
                        .marker("zero", Color32::WHITE, 1.0)
                        .line("normal fit", with_alpha(Color32::WHITE, 0.5), 1.0);
                    let ch = chart_style::title(ui, &p, &mut app.settings.chart_styles, def);
                    ui.label(theme::subtle(&p, format!("UR {:.1}{} · mean {:+.1}ms · median {:+.1}ms · {} early / {} late", a.timing.ur, if (rate - 1.0).abs() > 1e-6 { format!(" (cv. {:.1})", a.converted_ur) } else { String::new() }, a.timing.mean, a.timing.median, a.timing.early, a.timing.late)));
                    let bin = 2.0;
                    let lo = -d.window_50;
                    let nbins = ((2.0 * d.window_50) / bin).ceil() as usize + 1;
                    let mut counts = vec![0u32; nbins];
                    for h in &a.hits {
                        let b = ((h.error - lo) / bin).floor() as isize;
                        if b >= 0 && (b as usize) < nbins {
                            counts[b as usize] += 1;
                        }
                    }
                    let bars: Vec<Bar> = counts
                        .iter()
                        .enumerate()
                        .filter_map(|(i, &c)| {
                            let x = lo + (i as f64 + 0.5) * bin;
                            let band = if x.abs() <= d.window_300 { "300" } else if x.abs() <= d.window_100 { "100" } else { "50" };
                            ch.shown(band).then(|| Bar::new(x, c as f64).width(bin * ch.size(band) as f64).fill(ch.colour(band)))
                        })
                        .collect();
                    ch.plot("errors-hist").allow_scroll(false).allow_drag(false).allow_zoom(false).show(ui, |pu| {
                        pu.bar_chart(BarChart::new("hits", bars));
                        if ch.shown("zero") {
                            pu.vline(VLine::new("0", 0.0).color(ch.colour("zero")).width(ch.size("zero")));
                        }
                        if ch.shown("mean") {
                            pu.vline(VLine::new("mean", a.timing.mean).color(ch.colour("mean")).width(ch.size("mean")));
                        }
                        // Normal curve with the same mean/sd for reference.
                        if a.timing.stddev > 0.0 && ch.shown("normal fit") {
                            let n = a.hits.len() as f64;
                            let sd = a.timing.stddev;
                            let curve: Vec<[f64; 2]> = (0..=200)
                                .map(|i| {
                                    let x = lo + i as f64 / 200.0 * 2.0 * d.window_50;
                                    let y = n * bin / (sd * (std::f64::consts::TAU).sqrt()) * (-0.5 * ((x - a.timing.mean) / sd).powi(2)).exp();
                                    [x, y]
                                })
                                .collect();
                            pu.line(Line::new("normal fit", PlotPoints::new(curve)).color(ch.colour("normal fit")).width(ch.size("normal fit")));
                        }
                    });
                });
            });
            ui.add_space(10.0);
            // ---------- Strain (aligned with the hit errors above) / pp ----------
            ui.columns(2, |cols| {
                theme::card(&p).show(&mut cols[0], |ui| {
                    let st = &a.difficulty.strains;
                    let mut def = ChartDef::new("overview.strain", "Strain", 160.0).legend().line("aim", theme::PINK, 1.5).line("speed", theme::BLUE, 1.5).line("reading", theme::PURPLE, 1.5).off();
                    if !st.flashlight.is_empty() {
                        def = def.line("flashlight", theme::YELLOW, 1.5);
                    }
                    let def = def.marker("miss", with_alpha(theme::RED, 0.45), 1.0);
                    let ch = chart_style::title(ui, &p, &mut app.settings.chart_styles, def);
                    let series = |v: &[f64]| -> Vec<[f64; 2]> { st.times.iter().zip(v).map(|(&t, &y)| [t, y]).collect() };
                    let resp = ch
                        .plot("strain")
                        .allow_scroll(false)
                        .include_y(0.0)
                        .link_axis(egui::Id::unique("timeline-x"), [true, false])
                        .x_axis_formatter(|m, _| fmt_time(m.value))
                        .show(ui, |pu| {
                            // Reading is off by default (much smaller scale); the toolbox can turn it on.
                            for (name, values) in [("aim", &st.aim), ("speed", &st.speed), ("reading", &st.reading), ("flashlight", &st.flashlight)] {
                                if values.is_empty() || !ch.shown(name) {
                                    continue;
                                }
                                pu.line(Line::new(name, PlotPoints::new(series(values))).color(ch.colour(name)).width(ch.size(name)));
                            }
                            if ch.shown("miss") {
                                for r in a.sim.results.iter().filter(|r| r.judgement == Judgement::Miss) {
                                    pu.vline(VLine::new("miss", map.objects[r.index].start_time).color(ch.colour("miss")).width(ch.size("miss")));
                                }
                            }
                            pu.pointer_coordinate()
                        });
                    if resp.response.clicked()
                        && let Some(c) = resp.inner
                    {
                        jump = Some(c.x);
                    }
                });
                theme::card(&p).show(&mut cols[1], |ui| pp_card(ui, &p, &a));
            });
            ui.add_space(10.0);
            // ---------- Accuracy / combo / HP ----------
            ui.columns(2, |cols| {
                theme::card(&p).show(&mut cols[0], |ui| {
                    let def = ChartDef::new("overview.acc-combo", "Accuracy & combo", 200.0).legend().line("accuracy %", theme::BLUE, 2.0).line("combo (% of max)", theme::PINK, 1.5);
                    let ch = chart_style::title(ui, &p, &mut app.settings.chart_styles, def);
                    let resp = ch.plot("acc-combo").allow_scroll(false).x_axis_formatter(|m, _| fmt_time(m.value)).show(ui, |pu| {
                        if ch.shown("accuracy %") {
                            let acc: Vec<[f64; 2]> = a.accuracy_timeline.iter().map(|&(t, v)| [t, v * 100.0]).collect();
                            pu.line(Line::new("accuracy %", PlotPoints::new(acc)).color(ch.colour("accuracy %")).width(ch.size("accuracy %")));
                        }
                        if ch.shown("combo (% of max)") {
                            let max_combo = map.max_combo.max(1) as f64;
                            let combo: Vec<[f64; 2]> = a.combo_timeline.iter().map(|&(t, c)| [t, 100.0 * c as f64 / max_combo]).collect();
                            pu.line(Line::new("combo (% of max)", PlotPoints::new(combo)).color(ch.colour("combo (% of max)")).width(ch.size("combo (% of max)")));
                        }
                        pu.pointer_coordinate()
                    });
                    if resp.response.clicked()
                        && let Some(c) = resp.inner {
                            jump = Some(c.x);
                        }
                });
                theme::card(&p).show(&mut cols[1], |ui| {
                    let ch = chart_style::title(ui, &p, &mut app.settings.chart_styles, ChartDef::new("overview.hp", "Health", 200.0).line("HP %", theme::GREEN_LIGHT, 2.0));
                    if replay.life_bar.is_empty() {
                        ui.label(theme::subtle(&p, "No life bar data"));
                    } else {
                        ch.plot("hp").allow_scroll(false).include_y(0.0).include_y(100.0).x_axis_formatter(|m, _| fmt_time(m.value)).show(ui, |pu| {
                            if ch.shown("HP %") {
                                let hp: Vec<[f64; 2]> = replay.life_bar.iter().map(|l| [l.time, l.hp as f64 * 100.0]).collect();
                                pu.line(Line::new("HP %", PlotPoints::new(hp)).color(ch.colour("HP %")).width(ch.size("HP %")).fill(0.0).fill_alpha(0.15));
                            }
                        });
                    }
                });
            });
            ui.add_space(10.0);
            // ---------- Aim ----------
            ui.columns(2, |cols| {
                theme::card(&p).show(&mut cols[0], |ui| {
                    let def = ChartDef::new("overview.aim-scatter", "Where your hits land", 280.0)
                        .points("300", with_alpha(theme::BLUE, 0.7), 1.8)
                        .points("100", with_alpha(theme::GREEN_LIGHT, 0.7), 1.8)
                        .points("50", with_alpha(theme::YELLOW, 0.7), 1.8)
                        .points("mean", theme::PINK, 5.0)
                        .line("circle", p.light2, 1.0);
                    let ch = chart_style::title(ui, &p, &mut app.settings.chart_styles, def);
                    let filter = &mut app.overview_state.aim_filter;
                    let hits: Vec<&crate::analysis::stats::HitSample> = a.hits.iter().filter(|h| filter.keep(h, &a, &map)).collect();
                    let n = hits.len().max(1) as f32;
                    let mean = hits.iter().fold(crate::osu::vec2::Vec2::ZERO, |acc, h| acc + h.offset) / n;
                    let avg = hits.iter().map(|h| h.offset.length()).sum::<f32>() / n;
                    ui.horizontal(|ui| {
                        egui::ComboBox::from_id_salt("aim-filter").selected_text(filter.label()).show_ui(ui, |ui| {
                            for f in AimFilter::ALL {
                                ui.selectable_value(filter, f, f.label());
                            }
                        });
                        ui.label(theme::subtle(&p, format!("{} hits · mean ({:+.1}, {:+.1}) px · avg {:.1} px", hits.len(), mean.x, mean.y, avg)));
                    });
                    let r = d.radius as f64;
                    ch.plot("aim-scatter").data_aspect(1.0).allow_scroll(false).include_x(-r * 1.3).include_x(r * 1.3).include_y(-r * 1.3).include_y(r * 1.3).show(ui, |pu| {
                        let circle: Vec<[f64; 2]> = (0..=72).map(|i| {
                            let t = i as f64 / 72.0 * std::f64::consts::TAU;
                            [t.cos() * r, t.sin() * r]
                        }).collect();
                        if ch.shown("circle") {
                            pu.line(Line::new("circle", PlotPoints::new(circle)).color(ch.colour("circle")).width(ch.size("circle")));
                        }
                        for j in [Judgement::Great, Judgement::Ok, Judgement::Meh] {
                            if !ch.shown(j.label()) {
                                continue;
                            }
                            // Plot y is up, osu! y is down: flip so it matches the screen.
                            let pts: Vec<[f64; 2]> = hits.iter().filter(|h| h.judgement == j).map(|h| [h.offset.x as f64, -h.offset.y as f64]).collect();
                            pu.points(Points::new(j.label(), PlotPoints::new(pts)).color(ch.colour(j.label())).radius(ch.size(j.label())));
                        }
                        if ch.shown("mean") {
                            pu.points(Points::new("mean", PlotPoints::new(vec![[mean.x as f64, -mean.y as f64]])).color(ch.colour("mean")).radius(ch.size("mean")));
                        }
                    });
                });
                theme::card(&p).show(&mut cols[1], |ui| {
                    let def = ChartDef::new("overview.overshoot", "Overshoot vs jump distance", 280.0)
                        .points("hits", with_alpha(theme::BLUE, 0.6), 2.0)
                        .marker("centre", Color32::WHITE, 1.0)
                        .marker("radius", with_alpha(theme::YELLOW, 0.5), 1.0);
                    let ch = chart_style::title(ui, &p, &mut app.settings.chart_styles, def);
                    let filter = app.overview_state.aim_filter;
                    let moving: Vec<&crate::analysis::stats::HitSample> = a.hits.iter().filter(|h| h.along != 0.0 && filter.keep(h, &a, &map)).collect();
                    let n = moving.len().max(1) as f32;
                    ui.label(theme::subtle(&p, format!("{} · {:+.1} px along · {:+.1} px across", filter.label(), moving.iter().map(|h| h.along).sum::<f32>() / n, moving.iter().map(|h| h.perp).sum::<f32>() / n)));
                    ch.plot("overshoot").allow_scroll(false).show(ui, |pu| {
                        if ch.shown("hits") {
                            let pts: Vec<[f64; 2]> = moving.iter().map(|h| [a.contexts[h.object].spacing as f64, h.along as f64]).collect();
                            pu.points(Points::new("hits", PlotPoints::new(pts)).color(ch.colour("hits")).radius(ch.size("hits")));
                        }
                        if ch.shown("centre") {
                            pu.hline(HLine::new("centre", 0.0).color(ch.colour("centre")).width(ch.size("centre")));
                        }
                        if ch.shown("radius") {
                            for y in [d.radius as f64, -(d.radius as f64)] {
                                pu.hline(HLine::new("radius", y).color(ch.colour("radius")).width(ch.size("radius")));
                            }
                        }
                    });
                });
            });
            ui.add_space(10.0);
            // ---------- Motion / tapping ----------
            ui.columns(2, |cols| {
                theme::card(&p).show(&mut cols[0], |ui| {
                    let ch = chart_style::title(ui, &p, &mut app.settings.chart_styles, ChartDef::new("overview.speed", "Cursor speed", 180.0).line("px/s", theme::BLUE, 1.0));
                    ui.label(theme::subtle(&p, format!("Avg {:.0} px/s · peak {:.0} px/s · travelled {:.0}px ({:.1} screens)", a.cursor.mean_speed * 1000.0, a.cursor.max_speed * 1000.0, a.cursor.total_distance, a.cursor.total_distance / 512.0)));
                    let step = (a.cursor.speed.len() / 3000).max(1);
                    ch.plot("speed").allow_scroll(false).x_axis_formatter(|m, _| fmt_time(m.value)).show(ui, |pu| {
                        if ch.shown("px/s") {
                            let pts: Vec<[f64; 2]> = a.cursor.speed.iter().step_by(step).map(|&(t, v)| [t, v * 1000.0]).collect();
                            pu.line(Line::new("px/s", PlotPoints::new(pts)).color(ch.colour("px/s")).width(ch.size("px/s")));
                        }
                    });
                });
                theme::card(&p).show(&mut cols[1], |ui| {
                    let ch = chart_style::title(ui, &p, &mut app.settings.chart_styles, ChartDef::new("overview.kps", "Taps per second", 180.0).line("taps/s", theme::PINK, 1.0));
                    ui.label(theme::subtle(&p, format!("peak {:.0} taps/s (≈ {:.0} BPM)", a.keys.max_kps, a.keys.max_kps * 15.0)));
                    ch.plot("kps").allow_scroll(false).x_axis_formatter(|m, _| fmt_time(m.value)).show(ui, |pu| {
                        if ch.shown("taps/s") {
                            let pts: Vec<[f64; 2]> = a.keys.kps.iter().map(|&(t, v)| [t, v]).collect();
                            pu.line(Line::new("taps/s", PlotPoints::new(pts)).color(ch.colour("taps/s")).width(ch.size("taps/s")).fill(0.0).fill_alpha(0.2));
                        }
                    });
                });
            });
            ui.add_space(10.0);
            // ---------- Technique ----------
            ui.columns(2, |cols| {
                theme::card(&p).show(&mut cols[0], |ui| slider_card(ui, &p, &a, map.difficulty.radius, &mut app.settings.chart_styles));
                theme::card(&p).show(&mut cols[1], |ui| reaction_card(ui, &p, &a, &mut app.settings.chart_styles, &mut jump));
            });
            ui.add_space(10.0);
            ui.columns(2, |cols| {
                theme::card(&p).show(&mut cols[0], |ui| rhythm_card(ui, &p, &a));
                theme::card(&p).show(&mut cols[1], |ui| tapping_card(ui, &p, &a));
            });
            ui.add_space(10.0);
            // ---------- Tables ----------
            ui.columns(2, |cols| {
                theme::card(&p).show(&mut cols[0], |ui| {
                    theme::section_title(ui, &p, "By pattern");
                    egui::Grid::new("patterns").striped(true).num_columns(7).spacing([12.0, 4.0]).show(ui, |ui| {
                        for h in ["Pattern", "Notes", "Acc", "Miss", "UR", "Mean", "Aim err"] {
                            ui.label(RichText::new(h).font(theme::semibold(12.0)).color(p.light3));
                        }
                        ui.end_row();
                        for ps in a.patterns.iter().filter(|ps| ps.objects > 0) {
                            let pat = ps.pattern.unwrap();
                            ui.label(RichText::new(pat.label()).color(p.content1)).on_hover_text(pat.description());
                            ui.label(ps.objects.to_string());
                            ui.label(format!("{:.2}%", ps.accuracy() * 100.0));
                            ui.label(RichText::new(ps.misses.to_string()).color(if ps.misses > 0 { theme::RED_LIGHT } else { p.content2 }));
                            ui.label(if ps.timing.count > 1 { format!("{:.0}", ps.timing.ur) } else { "–".into() });
                            ui.label(if ps.timing.count > 0 { format!("{:+.1}", ps.timing.mean) } else { "–".into() });
                            ui.label(if ps.timing.count > 0 { format!("{:.1}px", ps.mean_aim_error) } else { "–".into() });
                            ui.end_row();
                        }
                    });
                    ui.add_space(8.0);
                    theme::section_title(ui, &p, "Fatigue (by quarter)");
                    egui::Grid::new("sections").striped(true).num_columns(5).spacing([12.0, 4.0]).show(ui, |ui| {
                        for h in ["Section", "Acc", "Misses", "UR", "Aim err"] {
                            ui.label(RichText::new(h).font(theme::semibold(12.0)).color(p.light3));
                        }
                        ui.end_row();
                        for s in &a.sections {
                            if ui.link(format!("{}–{}", fmt_time(s.start), fmt_time(s.end))).clicked() {
                                jump = Some(s.start);
                            }
                            ui.label(format!("{:.2}%", s.accuracy * 100.0));
                            ui.label(s.misses.to_string());
                            ui.label(format!("{:.0}", s.timing.ur));
                            ui.label(format!("{:.1}px", s.mean_aim_error));
                            ui.end_row();
                        }
                    });
                });
                theme::card(&p).show(&mut cols[1], |ui| {
                    bucket_table(ui, &p, "Jumps by distance", "dist", &a.distance_buckets);
                    ui.add_space(8.0);
                    bucket_table(ui, &p, "Jumps by angle (180° = straight line)", "angle", &a.angle_buckets);
                });
            });
            ui.add_space(10.0);
            ui.columns(2, |cols| {
                theme::card(&p).show(&mut cols[0], |ui| keys_card(ui, &p, &a, &mut app.settings.chart_styles));
                theme::card(&p).show(&mut cols[1], |ui| sim_card(ui, &p, &a, &replay, &map));
            });
            ui.add_space(10.0);
            theme::card(&p).show(ui, |ui| {
                mistakes_table(ui, &p, &a, &map, &mut app.overview_state, &mut jump);
            });
            ui.add_space(10.0);
            let _ = &beatmap;
        });
    });
    if let Some(t) = jump {
        app.seek(t - 500.0);
        app.clock.playing = false;
        app.tab = Tab::Main;
    }
}

fn header(app: &App, ui: &mut egui::Ui) {
    let p = app.palette;
    let s = app.active_session().unwrap();
    let b = s.beatmap.as_ref().unwrap();
    let r = &s.replay;
    let map = s.map.as_ref().unwrap();
    // Reserve a background slot, lay out the content, then paint the banner behind it.
    let bg_slot = ui.painter().add(egui::Shape::Noop);
    let frame = egui::Frame::new().inner_margin(egui::Margin::same(18)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_min_height(134.0);
        ui.horizontal(|ui| {
            // Grade.
            let grade = r.grade();
            ui.label(RichText::new(grade.replace('H', "")).font(theme::bold(64.0)).color(theme::rank_colour(grade)));
            ui.add_space(12.0);
            ui.vertical(|ui| {
                ui.label(RichText::new(format!("{} - {}", b.metadata.artist, b.metadata.title)).font(theme::bold(22.0)).color(Color32::WHITE));
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("[{}]", b.metadata.version)).font(theme::semibold(15.0)).color(p.content2));
                    ui.label(RichText::new(format!("mapped by {}", b.metadata.creator)).color(p.light2));
                    let stars = s.analysis.as_ref().map(|a| a.difficulty.attributes.star_rating).or(s.online_beatmap.as_ref().map(|o| o.star_rating));
                    if let Some(st) = stars {
                        theme::pill(ui, &format!("★ {st:.2}"), theme::star_colour(st), if st < 6.5 { Color32::BLACK } else { theme::YELLOW });
                    }
                    if let Some(o) = &s.online_beatmap
                        && !o.status.is_empty() {
                            theme::pill(ui, &o.status, p.background2, p.content1);
                        }
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{}", r.score)).font(theme::bold(18.0)).color(Color32::WHITE));
                    ui.label(RichText::new(format!("{:.2}%", r.accuracy() * 100.0)).font(theme::bold(18.0)).color(Color32::WHITE));
                    ui.label(RichText::new(format!("{}x / {}x", r.max_combo, map.max_combo)).font(theme::bold(18.0)).color(Color32::WHITE));
                    if let Some(a) = &s.analysis {
                        ui.label(RichText::new(format!("{:.0}pp", a.pp.total)).font(theme::bold(18.0)).color(theme::PINK));
                    }
                    for m in &r.mods.acronyms {
                        theme::pill(ui, m, theme::mod_colour(m), Color32::BLACK);
                    }
                });
                ui.add_space(2.0);
                let d = map.difficulty;
                ui.label(RichText::new(format!(
                    "CS {:.1} · AR {:.1}{} · OD {:.1}{} · HP {:.1} · {} objects · {}",
                    d.cs,
                    d.ar,
                    if (d.rate - 1.0).abs() > 1e-6 { format!(" ({:.1})", d.effective_ar()) } else { String::new() },
                    d.od,
                    if (d.rate - 1.0).abs() > 1e-6 { format!(" ({:.1})", d.effective_od()) } else { String::new() },
                    d.hp,
                    map.objects.len(),
                    fmt_date(r.timestamp)
                )).color(p.light2));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                if let Some(av) = &s.avatar {
                    ui.add(egui::Image::new(av).fit_to_exact_size(vec2(72.0, 72.0)).corner_radius(10));
                }
                ui.vertical(|ui| {
                    ui.with_layout(egui::Layout::top_down(egui::Align::RIGHT), |ui| {
                        ui.label(RichText::new(&r.player).font(theme::bold(20.0)).color(Color32::WHITE));
                        if let Some(u) = &s.online_user {
                            if let Some(rank) = u.global_rank {
                                ui.label(RichText::new(format!("#{rank} global · {:.0}pp", u.pp)).color(p.content2));
                            }
                            if !u.country_code.is_empty() {
                                ui.label(RichText::new(format!("{} · {:.2}% acc", u.country_code, u.accuracy)).color(p.light2));
                            }
                        }
                        ui.label(RichText::new(if r.is_lazer { "osu!lazer replay" } else { "osu!stable replay" }).color(p.light3));
                    });
                });
            });
        });
    });
    let rect = frame.response.rect;
    let mut shapes = vec![egui::Shape::rect_filled(rect, 12.0, p.background4)];
    if let Some(tex) = s.cover.as_ref().or(s.background.as_ref()) {
        let size = tex.size_vec2();
        let scale = (rect.width() / size.x).max(rect.height() / size.y);
        let shown = vec2(rect.width() / (size.x * scale), rect.height() / (size.y * scale));
        let uv = egui::Rect::from_center_size(egui::pos2(0.5, 0.5), shown);
        shapes.push(egui::Shape::Rect(egui::epaint::RectShape::filled(rect, 12, Color32::from_gray(90)).with_texture(tex.id(), uv)));
    }
    // Darken for legibility.
    shapes.push(egui::Shape::rect_filled(rect, 12.0, with_alpha(Color32::BLACK, 0.55)));
    ui.painter().set(bg_slot, egui::Shape::Vec(shapes));
}

fn fmt_date(ts: i64) -> String {
    if ts <= 0 {
        return "unknown date".into();
    }
    // Civil date from unix days (Howard Hinnant's algorithm).
    let days = ts.div_euclid(86400);
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    let secs = ts.rem_euclid(86400);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02} UTC", secs / 3600, (secs % 3600) / 60)
}

fn stat_tiles(ui: &mut egui::Ui, p: &Palette, a: &Analysis, replay: &crate::osu::osr::Replay, map: &crate::osu::beatmap::PlayableBeatmap) {
    let c = a.sim.counts;
    let aim = a.sim.results.iter().filter(|r| r.judgement == Judgement::Miss && matches!(r.miss_reason, Some(MissReason::Aim { .. }))).count();
    let timing_m = a.sim.results.iter().filter(|r| matches!(r.miss_reason, Some(MissReason::TooEarly { .. }) | Some(MissReason::Notelock { .. }))).count();
    ui.horizontal_wrapped(|ui| {
        theme::stat_tile(ui, p, "Accuracy", &format!("{:.2}%", c.accuracy() * 100.0), p.content1, "Re-simulated accuracy");
        let ur_text = if (replay.mods.rate - 1.0).abs() > 1e-6 { format!("{:.1} ({:.1})", a.timing.ur, a.converted_ur) } else { format!("{:.1}", a.timing.ur) };
        theme::stat_tile(ui, p, "Unstable rate", &ur_text, theme::BLUE, "10 × standard deviation of hit errors (lower is more consistent). With rate mods, the converted value is in brackets.");
        theme::stat_tile(ui, p, "Mean error", &format!("{:+.1}ms", a.timing.mean), if a.timing.mean.abs() > 5.0 { theme::YELLOW } else { p.content1 }, "Average hit error: negative = early, positive = late");
        theme::stat_tile(ui, p, "Max combo", &format!("{}x", c.max_combo), theme::PINK, &format!("Map max combo: {}x", map.max_combo));
        theme::stat_tile(ui, p, "Misses", &c.miss.to_string(), if c.miss > 0 { theme::RED_LIGHT } else { p.content1 }, &format!("{aim} aim · {timing_m} timing/notelock · {} other", c.miss as usize - aim.min(c.miss as usize) - timing_m.min(c.miss as usize - aim.min(c.miss as usize))));
        theme::stat_tile(ui, p, "Slider breaks", &c.slider_breaks.to_string(), if c.slider_breaks > 0 { theme::ORANGE } else { p.content1 }, "Combo breaks inside sliders that still counted as hits");
        theme::stat_tile(ui, p, "Notelocks", &c.notelocks.to_string(), if c.notelocks > 0 { theme::ORANGE } else { p.content1 }, "Clicks ignored because an earlier note was still pending");
        theme::stat_tile(ui, p, "Stray clicks", &a.keys.stray_clicks.to_string(), p.content1, "Taps that didn't land on any note (outside breaks and spinners)");
        let lead = a.mean_arrival_lead.map(|l| format!("{l:.0}ms")).unwrap_or("–".into());
        theme::stat_tile(ui, p, "Cursor lead", &lead, p.content1, "Average time your cursor was already on the note before you clicked");
        let hz = if a.cursor.median_frame_interval > 0.0 { 1000.0 / a.cursor.median_frame_interval } else { 0.0 };
        theme::stat_tile(ui, p, "Replay frames", &format!("{:.0} Hz", hz), p.content1, &format!("{} frames, median interval {:.1}ms", replay.frames.len(), a.cursor.median_frame_interval));
    });
}

fn slider_card(ui: &mut egui::Ui, p: &Palette, a: &Analysis, radius: f32, styles: &mut std::collections::BTreeMap<String, crate::settings::ChartStyle>) {
    let st = &a.sliders;
    let def = ChartDef::new("overview.slider-leave", "Slider technique", 130.0).bars("left early", theme::BLUE, 0.9).marker("36 ms", with_alpha(theme::YELLOW, 0.6), 1.0);
    let ch = chart_style::title(ui, p, styles, def);
    if st.sliders.is_empty() {
        ui.label(theme::subtle(p, "No sliders"));
        return;
    }
    let pct = |m: u32, t: u32| if t > 0 { format!("{m}/{t} ({:.0}%)", m as f64 / t as f64 * 100.0) } else { "–".into() };
    egui::Grid::new("slider-tech").num_columns(2).spacing([16.0, 3.0]).show(ui, |ui| {
        let row = |ui: &mut egui::Ui, k: &str, v: String, tip: &str| {
            ui.label(RichText::new(k).color(p.light2)).on_hover_text(tip);
            ui.label(RichText::new(v).color(p.content1));
            ui.end_row();
        };
        row(ui, "Followed to the end", st.share_to_end().map(|v| format!("{:.0}%", v * 100.0)).unwrap_or("–".into()), "Sliders (head hit) tracked until their end");
        row(ui, "Left early (median)", st.median_left_early().map(|v| format!("{v:.0} ms")).unwrap_or("–".into()), "Of the other sliders: time between the cursor last following the ball and the slider end");
        row(ui, "Left > 36 ms early", st.share_left_early(36.0).map(|v| format!("{:.0}%", v * 100.0)).unwrap_or("–".into()), "36 ms is lazer's slider end leniency");
        row(
            ui,
            "Ball distance (long)",
            st.long_ball_distance().map(|v| format!("{v:.0} px ({:.0}% of radius)", v / radius * 100.0)).unwrap_or("–".into()),
            "Average cursor-to-ball distance while following long sliders (corner cutting)",
        );
        let (fm, ft) = st.tick_drops(true);
        let (om, ot) = st.tick_drops(false);
        row(ui, "Tick drops, fastest 25%", pct(fm, ft), &format!("Missed ticks and repeats on sliders moving at {:.0} px/s or faster", st.fast_speed() * 1000.0));
        row(ui, "Tick drops, other", pct(om, ot), "Missed ticks and repeats on the other sliders");
    });
    // Histogram of how early sliders were left (10 ms bins up to 200 ms), without the ones followed to the end.
    let mut bins = [0u32; 21];
    for v in st.sliders.iter().filter_map(|s| s.left_early).filter(|&v| v > 0.5) {
        bins[((v / 10.0) as usize).min(20)] += 1;
    }
    let bars: Vec<Bar> = bins.iter().enumerate().map(|(i, &c)| Bar::new(i as f64 * 10.0 + 5.0, c as f64).width(10.0 * ch.size("left early") as f64).fill(ch.colour("left early"))).collect();
    ch.plot("slider-leave").allow_scroll(false).allow_drag(false).allow_zoom(false).x_axis_formatter(|m, _| format!("{:.0} ms", m.value)).show(ui, |pu| {
        if ch.shown("left early") {
            pu.bar_chart(BarChart::new("left early", bars));
        }
        if ch.shown("36 ms") {
            pu.vline(VLine::new("36 ms", 36.0).color(ch.colour("36 ms")).width(ch.size("36 ms")));
        }
    });
}

fn reaction_card(ui: &mut egui::Ui, p: &Palette, a: &Analysis, styles: &mut std::collections::BTreeMap<String, crate::settings::ChartStyle>, jump: &mut Option<f64>) {
    let r = &a.reaction;
    let def = ChartDef::new("overview.reaction", "Reaction", 130.0).bars("notes", theme::PINK, 0.9).marker("hit time", with_alpha(theme::YELLOW, 0.6), 1.0);
    let ch = chart_style::title(ui, p, styles, def);
    ui.label(theme::subtle(p, "Notes appearing after the previous one was done")).on_hover_text("Time from the note appearing until the cursor started moving towards it. Other notes are skipped: the cursor is still busy when they appear.");
    if r.samples.is_empty() {
        ui.label(theme::subtle(p, "None in this replay"));
        return;
    }
    let fmt = |m: Option<(f64, usize)>| m.map(|(v, n)| format!("{v:.0} ms ({n})")).unwrap_or("–".into());
    ui.columns(2, |c| {
        egui::Grid::new("reaction-grid").num_columns(2).spacing([16.0, 3.0]).show(&mut c[0], |ui| {
            let row = |ui: &mut egui::Ui, k: &str, v: String| {
                ui.label(RichText::new(k).color(p.light2));
                ui.label(RichText::new(v).color(p.content1));
                ui.end_row();
            };
            row(ui, "Median", fmt(r.median(f64::MIN, f64::MAX)));
            let mut v: Vec<f64> = r.samples.iter().map(|s| s.reaction).collect();
            v.sort_by(f64::total_cmp);
            row(ui, "Fastest 10%", format!("{:.0} ms", v[v.len() / 10]));
            row(ui, "Approach time", format!("{:.0} ms", r.preempt));
        });
        egui::Grid::new("reaction-sections").num_columns(2).spacing([16.0, 3.0]).show(&mut c[1], |ui| {
            for sec in &a.sections {
                if ui.link(format!("{}–{}", fmt_time(sec.start), fmt_time(sec.end))).clicked() {
                    *jump = Some(sec.start);
                }
                ui.label(fmt(r.median(sec.start, sec.end)));
                ui.end_row();
            }
        });
    });
    // Histogram, 20 ms bins over the approach time.
    let bin = 20.0;
    let nb = (r.preempt / bin).ceil() as usize + 1;
    let mut counts = vec![0u32; nb];
    for s in &r.samples {
        counts[((s.reaction / bin).max(0.0) as usize).min(nb - 1)] += 1;
    }
    let bars: Vec<Bar> = counts.iter().enumerate().map(|(i, &c)| Bar::new(i as f64 * bin + bin / 2.0, c as f64).width(bin * ch.size("notes") as f64).fill(ch.colour("notes"))).collect();
    ch.plot("reaction-hist").allow_scroll(false).allow_drag(false).allow_zoom(false).x_axis_formatter(|m, _| format!("{:.0} ms", m.value)).show(ui, |pu| {
        if ch.shown("notes") {
            pu.bar_chart(BarChart::new("notes", bars));
        }
        if ch.shown("hit time") {
            pu.vline(VLine::new("hit time", r.preempt).color(ch.colour("hit time")).width(ch.size("hit time")));
        }
    });
}

fn rhythm_card(ui: &mut egui::Ui, p: &Palette, a: &Analysis) {
    theme::section_title(ui, p, "Rhythm changes");
    if a.rhythm.is_empty() {
        ui.label(theme::subtle(p, "–"));
        return;
    }
    let steady = a.rhythm.iter().find(|r| r.kind == crate::analysis::technique::Transition::Steady).map(|r| r.timing.mean);
    egui::Grid::new("rhythm-grid").striped(true).num_columns(6).spacing([14.0, 4.0]).show(ui, |ui| {
        for (h, tip) in [("", ""), ("Notes", ""), ("Mean", "Mean hit error (negative = early)"), ("vs. steady", "Mean minus the steady-rhythm mean (negative = rushing)"), ("UR", ""), ("Early / late", "")] {
            ui.label(RichText::new(h).font(theme::semibold(12.0)).color(p.light3)).on_hover_text(tip);
        }
        ui.end_row();
        for r in &a.rhythm {
            let t = &r.timing;
            ui.label(RichText::new(r.kind.label()).color(p.content1)).on_hover_text(r.kind.description());
            ui.label(t.count.to_string());
            ui.label(format!("{:+.1} ms", t.mean));
            match steady.filter(|_| r.kind != crate::analysis::technique::Transition::Steady) {
                Some(s) => {
                    let d = t.mean - s;
                    let col = if d.abs() >= 5.0 && t.count >= 5 { theme::YELLOW } else { p.content2 };
                    ui.label(RichText::new(format!("{d:+.1} ms")).color(col));
                }
                None => {
                    ui.label("");
                }
            }
            ui.label(if t.count > 1 { format!("{:.0}", t.ur) } else { "–".into() });
            ui.label(format!("{} / {}", t.early, t.late));
            ui.end_row();
        }
    });
}

fn tapping_card(ui: &mut egui::Ui, p: &Palette, a: &Analysis) {
    use crate::analysis::judge::Key;
    let t = &a.tapping;
    theme::section_title(ui, p, "Tapping & cursor");
    egui::Grid::new("tapping-grid").striped(true).num_columns(4).spacing([14.0, 4.0]).show(ui, |ui| {
        for (h, tip) in [("", ""), ("Circles", ""), ("Hold", "Mean ± standard deviation of how long the key was held on circles"), ("Variation", "Standard deviation ÷ mean (lower = more consistent)")] {
            ui.label(RichText::new(h).font(theme::semibold(12.0)).color(p.light3)).on_hover_text(tip);
        }
        ui.end_row();
        for k in Key::ALL {
            let Some(s) = t.holds[k.index()] else { continue };
            ui.label(RichText::new(k.label()).color(p.content1));
            ui.label(s.count.to_string());
            ui.label(format!("{:.0} ± {:.0} ms", s.mean, s.sd));
            ui.label(if s.mean > 0.0 { format!("{:.0}%", s.sd / s.mean * 100.0) } else { "–".into() });
            ui.end_row();
        }
    });
    ui.add_space(6.0);
    egui::Grid::new("tapping-grid-2").num_columns(2).spacing([16.0, 3.0]).show(ui, |ui| {
        let row = |ui: &mut egui::Ui, k: &str, v: String, tip: &str| {
            ui.label(RichText::new(k).color(p.light2)).on_hover_text(tip);
            ui.label(RichText::new(v).color(p.content1));
            ui.end_row();
        };
        row(
            ui,
            "Stream tap intervals",
            t.stream_intervals.map(|s| format!("±{:.1} ms (mean {:+.1} ms, {} taps)", s.sd, s.mean, s.count)).unwrap_or("–".into()),
            "Spread of the interval between consecutive stream taps around the map's interval; negative mean = rushing",
        );
        let jitter = |v: Option<f64>| v.map(|j| format!("{j:.2} px/frame")).unwrap_or("–".into());
        row(ui, "Cursor jitter, low spacing", jitter(t.jitter_low_spacing), "Average frame-to-frame wobble of the cursor path (second difference) while hitting notes within a radius of each other");
        row(ui, "Cursor jitter, whole replay", jitter(t.jitter_all), "The same over the whole replay, for comparison");
    });
}

fn pp_card(ui: &mut egui::Ui, p: &Palette, a: &Analysis) {
    let attrs = &a.difficulty.attributes;
    theme::section_title(ui, p, &format!("★ {:.2}", attrs.star_rating));
    let (pp, fc) = (&a.pp, &a.pp_fc);
    egui::Grid::new("pp-grid").num_columns(4).spacing([18.0, 4.0]).show(ui, |ui| {
        for h in ["", "★", "pp", "if FC"] {
            ui.label(RichText::new(h).font(theme::semibold(12.0)).color(p.light3));
        }
        ui.end_row();
        let mut row = |name: &str, stars: Option<f64>, v: f64, f: f64| {
            ui.label(name);
            ui.label(stars.map(|s| format!("{s:.2}")).unwrap_or_default());
            ui.label(format!("{v:.1}"));
            ui.label(RichText::new(format!("{f:.1}")).color(p.light2));
            ui.end_row();
        };
        row("Aim", Some(attrs.aim), pp.aim, fc.aim);
        row("Speed", Some(attrs.speed), pp.speed, fc.speed);
        row("Accuracy", None, pp.accuracy, fc.accuracy);
        row("Reading", Some(attrs.reading), pp.reading, fc.reading);
        if let Some(fl) = attrs.flashlight {
            row("Flashlight", Some(fl), pp.flashlight, fc.flashlight);
        }
        ui.label(RichText::new("Total").font(theme::bold(14.0)));
        ui.label("");
        ui.label(RichText::new(format!("{:.1}", pp.total)).font(theme::bold(14.0)).color(theme::PINK));
        ui.label(RichText::new(format!("{:.1}", fc.total)).font(theme::bold(14.0)).color(p.light2));
        ui.end_row();
    });
}

fn bucket_table(ui: &mut egui::Ui, p: &Palette, title: &str, id: &str, buckets: &[BucketStats]) {
    theme::section_title(ui, p, title);
    egui::Grid::new(id).striped(true).num_columns(6).spacing([12.0, 4.0]).show(ui, |ui| {
        for h in ["Range", "Hits", "Misses", "Aim err", "Along", "UR"] {
            ui.label(RichText::new(h).font(theme::semibold(12.0)).color(p.light3));
        }
        ui.end_row();
        for b in buckets.iter().filter(|b| b.hits + b.misses > 0) {
            ui.label(RichText::new(&b.label).color(p.content1));
            ui.label(b.hits.to_string());
            ui.label(RichText::new(b.misses.to_string()).color(if b.misses > 0 { theme::RED_LIGHT } else { p.content2 }));
            ui.label(format!("{:.1}px", b.mean_aim_error));
            ui.label(format!("{:+.1}px", b.mean_along));
            ui.label(if b.timing.count > 1 { format!("{:.0}", b.timing.ur) } else { "–".into() });
            ui.end_row();
        }
    });
}

fn keys_card(ui: &mut egui::Ui, p: &Palette, a: &Analysis, styles: &mut std::collections::BTreeMap<String, crate::settings::ChartStyle>) {
    theme::section_title(ui, p, "Keys");
    let k = &a.keys;
    let total: usize = k.presses.iter().sum::<usize>().max(1);
    egui::Grid::new("keys").striped(true).num_columns(4).spacing([16.0, 4.0]).show(ui, |ui| {
        for h in ["Key", "Presses", "Share", "Avg hold"] {
            ui.label(RichText::new(h).font(theme::semibold(12.0)).color(p.light3));
        }
        ui.end_row();
        for (i, name) in ["K1", "K2", "M1", "M2"].iter().enumerate() {
            if k.presses[i] == 0 {
                continue;
            }
            let holds = &k.holds[i];
            let avg = if holds.is_empty() { 0.0 } else { holds.iter().sum::<f64>() / holds.len() as f64 };
            ui.label(RichText::new(*name).font(theme::bold(13.0)).color(if i % 2 == 0 { theme::PINK } else { theme::BLUE }));
            ui.label(k.presses[i].to_string());
            ui.label(format!("{:.0}%", k.presses[i] as f64 / total as f64 * 100.0));
            ui.label(format!("{avg:.0}ms"));
            ui.end_row();
        }
    });
    ui.add_space(6.0);
    if let Some(alt) = k.stream_alternation {
        ui.label(format!("Stream alternation {:.0}%", alt * 100.0));
    }
    if !k.stream_rhythm_errors.is_empty() {
        let s = TimingStats::from_errors(&k.stream_rhythm_errors);
        ui.label(format!("Stream interval vs map {:+.1} ms (σ {:.1})", s.mean, s.stddev));
    }
    // Hold duration histogram (circles).
    let holds: Vec<f64> = k.holds.iter().flatten().copied().filter(|h| *h < 400.0).collect();
    if !holds.is_empty() {
        let mut bins = [0u32; 40];
        for h in &holds {
            bins[((h / 10.0) as usize).min(39)] += 1;
        }
        let ch = chart_style::title(ui, p, styles, ChartDef::new("overview.holds", "Hold duration (ms)", 110.0).bars("holds", theme::PURPLE, 0.9));
        let bars: Vec<Bar> = bins.iter().enumerate().map(|(i, &c)| Bar::new(i as f64 * 10.0 + 5.0, c as f64).width(10.0 * ch.size("holds") as f64).fill(ch.colour("holds"))).collect();
        ch.plot("holds").allow_scroll(false).allow_drag(false).allow_zoom(false).show(ui, |pu| {
            if ch.shown("holds") {
                pu.bar_chart(BarChart::new("holds", bars));
            }
        });
    }
}

fn sim_card(ui: &mut egui::Ui, p: &Palette, a: &Analysis, replay: &crate::osu::osr::Replay, map: &crate::osu::beatmap::PlayableBeatmap) {
    theme::section_title(ui, p, &format!("Replay vs. simulation ({})", a.sim.ruleset.label()));
    let c = a.sim.counts;
    let lazer_stat = |key: &str| -> Option<u32> { replay.lazer_info.as_ref()?.get("statistics")?.get(key).map(|v| v.as_u64().unwrap_or(0) as u32) };
    let mut rows = vec![
        ("300", Some(replay.count_300 as u32), c.n300, theme::BLUE),
        ("100", Some(replay.count_100 as u32), c.n100, theme::GREEN_LIGHT),
        ("50", Some(replay.count_50 as u32), c.n50, theme::YELLOW),
        ("Miss", Some(replay.count_miss as u32), c.miss, theme::RED_LIGHT),
        ("Max combo", Some(replay.max_combo as u32), c.max_combo, theme::PINK),
    ];
    if replay.lazer_info.is_some() {
        // Missing keys mean zero in lazer's statistics.
        let stat = |k: &str| lazer_stat(k).or(Some(0));
        rows.push(("Ticks", stat("large_tick_hit"), c.tick_hits, p.content2));
        rows.push(("Slider ends", stat("slider_tail_hit"), c.tail_hits, p.content2));
        rows.push(("Spinner ticks", stat("small_bonus"), c.bonus_small, p.content2));
        rows.push(("Spinner bonus", stat("large_bonus"), c.bonus_large, p.content2));
    }
    egui::Grid::new("simcheck").striped(true).num_columns(3).spacing([18.0, 4.0]).show(ui, |ui| {
        ui.label("");
        ui.label(RichText::new("Replay").font(theme::semibold(12.0)).color(p.light3));
        ui.label(RichText::new("Simulated").font(theme::semibold(12.0)).color(p.light3));
        ui.end_row();
        for (name, rv, sv, col) in rows {
            let rv = rv.unwrap_or(0);
            ui.label(RichText::new(name).color(col));
            ui.label(rv.to_string());
            ui.label(RichText::new(sv.to_string()).color(if rv == sv { p.content1 } else { theme::YELLOW }));
            ui.end_row();
        }
    });
    ui.label(if a.sim_matches_replay { RichText::new("✔ matches").color(theme::GREEN_LIGHT) } else { RichText::new("≈ differs").color(theme::YELLOW) });
    let d = map.difficulty;
    ui.label(theme::subtle(p, format!("±{:.1} / ±{:.1} / ±{:.1} ms · r {:.1} px · preempt {:.0} ms", d.window_300, d.window_100, d.window_50, d.radius, d.preempt)));
}

fn mistakes_table(ui: &mut egui::Ui, p: &Palette, a: &Analysis, map: &crate::osu::beatmap::PlayableBeatmap, state: &mut OverviewState, jump: &mut Option<f64>) {
    ui.horizontal(|ui| {
        theme::section_title(ui, p, &format!("Mistakes ({})", a.mistakes.len()));
        ui.add_space(12.0);
        ui.selectable_value(&mut state.mistake_filter, None, "All");
        for k in [MistakeKind::Miss, MistakeKind::SliderBreak, MistakeKind::Meh, MistakeKind::Ok, MistakeKind::SliderEnd] {
            let n = a.mistakes.iter().filter(|m| m.kind == k).count();
            if n > 0 {
                ui.selectable_value(&mut state.mistake_filter, Some(k), format!("{} ({n})", k.label()));
            }
        }
    });
    let rows: Vec<_> = a.mistakes.iter().filter(|m| state.mistake_filter.is_none_or(|f| f == m.kind)).collect();
    egui::ScrollArea::vertical().max_height(360.0).min_scrolled_height(360.0).id_salt("mistakes-scroll").show(ui, |ui| {
        egui::Grid::new("mistakes").striped(true).num_columns(7).spacing([14.0, 4.0]).show(ui, |ui| {
            for h in ["", "Time", "Object", "Result", "Pattern", "Snap", "Details"] {
                ui.label(RichText::new(h).font(theme::semibold(12.0)).color(p.light3));
            }
            ui.end_row();
            for m in rows {
                if ui.small_button("▶").on_hover_text("Watch in the player").clicked() {
                    *jump = Some(m.time);
                }
                ui.label(fmt_time(m.time));
                let o = &map.objects[m.object];
                ui.label(format!("#{} {}", m.object + 1, if o.kind == ObjectKind::Circle { "" } else { o.kind.name() }));
                let col = match m.kind {
                    MistakeKind::Miss => theme::RED_LIGHT,
                    MistakeKind::SliderBreak => theme::ORANGE,
                    MistakeKind::Meh => theme::YELLOW,
                    MistakeKind::Ok => theme::GREEN_LIGHT,
                    MistakeKind::SliderEnd => p.light2,
                };
                ui.label(RichText::new(m.kind.label()).color(col).font(theme::semibold(13.0)));
                ui.label(m.pattern.label());
                let c = a.contexts[m.object];
                ui.label(if c.snap > 0.0 { snap_label(c.snap) } else { "–".into() });
                ui.label(RichText::new(&m.detail).color(p.light1));
                ui.end_row();
            }
        });
    });
}

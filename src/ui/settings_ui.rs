//! "settings" tab, laid out like osu!lazer's settings overlay (section sidebar + form rows).

use super::app::{App, SHORTCUTS};
use super::theme::{self, Palette, with_alpha};
use crate::api::{ApiClient, ApiRequest, ApiStatus, CredentialSource};
use crate::settings::{PanelKind, Settings};
use egui::{Color32, RichText};
use std::sync::atomic::Ordering;

const SECTIONS: [(&str, &str); 8] = [
    ("⚙", "General"),
    ("🔊", "Audio"),
    ("🎯", "Playfield"),
    ("📊", "Analysis"),
    ("📁", "Beatmaps"),
    ("🌐", "Online"),
    ("⌨", "Shortcuts"),
    ("ℹ", "About"),
];

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.palette;
    egui::Panel::left("settings-nav").exact_size(210.0).resizable(false).frame(egui::Frame::new().fill(p.background6).inner_margin(egui::Margin::symmetric(10, 16))).show(ui, |ui| {
        ui.label(RichText::new("settings").font(theme::bold(24.0)).color(p.content1));
        ui.add_space(14.0);
        for (i, (icon, name)) in SECTIONS.iter().enumerate() {
            let active = app.settings_section == i;
            let text = RichText::new(format!("{icon}   {name}")).font(if active { theme::bold(15.0) } else { theme::medium(15.0) }).color(if active { Color32::WHITE } else { p.light2 });
            let btn = egui::Button::new(text).fill(if active { p.background3 } else { Color32::TRANSPARENT }).min_size(egui::vec2(190.0, 34.0));
            if ui.add(btn).clicked() {
                app.settings_section = i;
            }
        }
    });
    egui::CentralPanel::no_frame().show(ui, |ui| {
        {
    let mut sa = egui::ScrollArea::vertical().auto_shrink([false, false]);
    if let Some(off) = app.debug_scroll {
        sa = sa.vertical_scroll_offset(off);
    }
    sa
}
.show(ui, |ui| {
            egui::Frame::new().inner_margin(egui::Margin::symmetric(28, 18)).show(ui, |ui| {
                ui.set_max_width(820.0);
                let (icon, name) = SECTIONS[app.settings_section];
                ui.label(RichText::new(format!("{icon}  {name}")).font(theme::bold(26.0)).color(p.highlight1));
                ui.add_space(10.0);
                match app.settings_section {
                    0 => general(app, ui),
                    1 => audio(app, ui),
                    2 => playfield(app, ui),
                    3 => analysis(app, ui),
                    4 => beatmaps(app, ui),
                    5 => online(app, ui),
                    6 => shortcuts(&p, ui),
                    _ => about(&p, ui),
                }
                ui.add_space(20.0);
                if ui.button("Reset this section to defaults").clicked() {
                    reset_section(&mut app.settings, app.settings_section);
                }
            });
        });
    });
}

fn group(ui: &mut egui::Ui, p: &Palette, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.label(RichText::new(title.to_uppercase()).font(theme::bold(13.0)).color(p.light3));
    ui.add_space(2.0);
    theme::card(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::Grid::new(title).num_columns(2).spacing([24.0, 10.0]).min_col_width(240.0).show(ui, add);
    });
    ui.add_space(14.0);
}

fn row(ui: &mut egui::Ui, p: &Palette, label: &str, hint: &str, control: impl FnOnce(&mut egui::Ui)) {
    let l = ui.label(RichText::new(label).font(theme::medium(14.0)).color(p.content1));
    if !hint.is_empty() {
        l.on_hover_text(hint);
    }
    ui.horizontal_top(control);
    ui.end_row();
}

fn general(app: &mut App, ui: &mut egui::Ui) {
    let p = app.palette;
    let s = &mut app.settings;
    group(ui, &p, "Appearance", |ui| {
        row(ui, &p, "UI scale", "Scales the whole interface", |ui| {
            ui.add(egui::Slider::new(&mut s.ui_scale, 0.7..=1.6).step_by(0.05).suffix("×"));
        });
        row(ui, &p, "Colour scheme", "Overlay hue, like lazer's colour schemes", |ui| {
            for (name, hue) in [("Purple", 255), ("Blue", 200), ("Pink", 333), ("Plum", 320), ("Aqua", 160), ("Green", 125), ("Lime", 90), ("Orange", 45), ("Red", 0)] {
                let (r, resp) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::click());
                ui.painter().circle_filled(r.center(), 9.0, theme::hsl(hue as f32, 1.0, 0.7));
                if s.hue == hue {
                    ui.painter().circle_stroke(r.center(), 11.0, egui::Stroke::new(2.0, Color32::WHITE));
                }
                if resp.on_hover_text(name).clicked() {
                    s.hue = hue;
                }
            }
        });
        row(ui, &p, "Custom font", "Path to a .ttf/.otf, e.g. your own copy of Torus (lazer's UI font isn't freely redistributable, so Inter is bundled)", |ui| {
            ui.add(egui::TextEdit::singleline(&mut s.custom_font_path).desired_width(260.0).hint_text("(Inter)"));
            if ui.button("Browse…").clicked()
                && let Some(f) = rfd::FileDialog::new().add_filter("Fonts", &["ttf", "otf"]).pick_file() {
                    s.custom_font_path = f.to_string_lossy().to_string();
                }
        });
    });
    if let Some(e) = &app.font_error {
        ui.label(RichText::new(e).color(theme::RED_LIGHT));
    }
    let s = &mut app.settings;
    group(ui, &p, "Main tab layout", |ui| {
        row(ui, &p, "Panel columns", "How many columns of live panels to show next to the player", |ui| {
            ui.add(egui::Slider::new(&mut s.panel_columns, 1..=3));
        });
    });
    ui.label(RichText::new("VISIBLE PANELS").font(theme::bold(13.0)).color(p.light3));
    ui.add_space(2.0);
    let s = &mut app.settings;
    theme::card(&p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let mut move_up = None;
        for kind in PanelKind::ALL {
            let mut on = s.panels.contains(&kind);
            ui.horizontal(|ui| {
                if ui.checkbox(&mut on, RichText::new(kind.title()).font(theme::medium(14.0))).on_hover_text(kind.description()).changed() {
                    if on {
                        s.panels.push(kind);
                    } else {
                        s.panels.retain(|k| *k != kind);
                    }
                }
                if on && s.panels.first() != Some(&kind) && ui.small_button("▲").on_hover_text("Move up").clicked() {
                    move_up = Some(kind);
                }
            });
        }
        if let Some(k) = move_up {
            if let Some(i) = s.panels.iter().position(|x| *x == k) {
                s.panels.swap(i, i - 1);
            }
        }
    });
    ui.add_space(14.0);
}

fn audio(app: &mut App, ui: &mut egui::Ui) {
    let p = app.palette;
    let available = app.audio.available();
    let err = app.audio.error.clone();
    let s = &mut app.settings;
    group(ui, &p, "Volume", |ui| {
        row(ui, &p, "Master", "", |ui| {
            ui.add(egui::Slider::new(&mut s.master_volume, 0.0..=1.0).show_value(true));
        });
        row(ui, &p, "Music", "", |ui| {
            ui.add(egui::Slider::new(&mut s.music_volume, 0.0..=1.0));
        });
        row(ui, &p, "Hit sounds", "A short click when a note is hit in the replay", |ui| {
            ui.checkbox(&mut s.hit_sounds, "");
            ui.add_enabled(s.hit_sounds, egui::Slider::new(&mut s.hit_sound_volume, 0.0..=1.0));
        });
    });
    group(ui, &p, "Offset & speed", |ui| {
        row(ui, &p, "Music offset", "Shifts the music relative to the replay. Positive = music later. Use it if the audio sounds out of sync with the notes on your setup.", |ui| {
            ui.add(egui::Slider::new(&mut s.music_offset_ms, -300.0..=300.0).step_by(1.0).suffix(" ms"));
            if ui.small_button("0").clicked() {
                s.music_offset_ms = 0.0;
            }
        });
        row(ui, &p, "Play rate mods at their speed", "DT/NC play at 1.5×, HT at 0.75×, on top of the speed selector", |ui| {
            ui.checkbox(&mut s.apply_mod_rate, "");
        });
    });
    if !available {
        ui.label(RichText::new(format!("Audio output unavailable: {}", err.unwrap_or_default())).color(theme::YELLOW));
    }
}

fn playfield(app: &mut App, ui: &mut egui::Ui) {
    let p = app.palette;
    let s = &mut app.settings;
    group(ui, &p, "Cursor", |ui| {
        row(ui, &p, "Cursor size", "", |ui| {
            ui.add(egui::Slider::new(&mut s.cursor_size, 0.3..=3.0).step_by(0.05).suffix("×"));
        });
        row(ui, &p, "Cursor colour", "", |ui| {
            ui.color_edit_button_srgb(&mut s.cursor_colour);
            ui.checkbox(&mut s.cursor_colour_by_key, "tint by key (pink = left, blue = right)");
        });
        row(ui, &p, "Trail length", "How much of the recent cursor path to draw", |ui| {
            ui.add(egui::Slider::new(&mut s.cursor_trail_ms, 0.0..=1000.0).step_by(10.0).suffix(" ms"));
        });
        row(ui, &p, "Future path", "Preview where the cursor is going next", |ui| {
            ui.checkbox(&mut s.show_cursor_path, "");
            ui.add_enabled(s.show_cursor_path, egui::Slider::new(&mut s.cursor_path_future_ms, 0.0..=1000.0).step_by(10.0).suffix(" ms"));
        });
        row(ui, &p, "Ideal path", "Straight lines between consecutive notes around the play head, to compare with the cursor path", |ui| {
            ui.checkbox(&mut s.show_ideal_path, "");
        });
        row(ui, &p, "Replay frame markers", "Draw a dot at every recorded replay frame on the trail (great with frame stepping)", |ui| {
            ui.checkbox(&mut s.show_frame_markers, "");
        });
        row(ui, &p, "Click markers", "Rings where you clicked, coloured by outcome (orange = notelock, red = too early, grey = nothing)", |ui| {
            ui.checkbox(&mut s.show_click_markers, "");
        });
    });
    group(ui, &p, "Objects", |ui| {
        row(ui, &p, "Approach circles", "", |ui| {
            ui.checkbox(&mut s.show_approach_circles, "");
        });
        row(ui, &p, "Hidden mod visuals", "Fade notes like the HD mod when the replay used it", |ui| {
            ui.checkbox(&mut s.hidden_visuals, "");
        });
        row(ui, &p, "Snaking sliders", "", |ui| {
            ui.checkbox(&mut s.snaking_sliders, "");
        });
        row(ui, &p, "Follow points", "", |ui| {
            ui.checkbox(&mut s.show_follow_points, "");
        });
        row(ui, &p, "Judgements", "Show 100/50/miss pop-ups (optionally 300s too)", |ui| {
            ui.checkbox(&mut s.show_judgements, "");
            ui.add_enabled(s.show_judgements, egui::Checkbox::new(&mut s.show_300s, "include 300s"));
        });
    });
    group(ui, &p, "Overlays", |ui| {
        row(ui, &p, "Beatmap background", "", |ui| {
            ui.checkbox(&mut s.show_background, "");
            ui.add_enabled(s.show_background, egui::Slider::new(&mut s.background_dim, 0.0..=1.0).text("dim"));
        });
        row(ui, &p, "Hit error bar", "", |ui| {
            ui.checkbox(&mut s.show_hit_error_bar, "");
        });
        row(ui, &p, "Key overlay", "", |ui| {
            ui.checkbox(&mut s.show_key_overlay, "");
        });
        row(ui, &p, "Playfield border", "", |ui| {
            ui.checkbox(&mut s.show_playfield_border, "");
        });
    });
}

fn analysis(app: &mut App, ui: &mut egui::Ui) {
    let p = app.palette;
    let s = &mut app.settings;
    group(ui, &p, "Live panels", |ui| {
        row(ui, &p, "Recent hits shown", "Used by the hit scatter, timing and aim panels", |ui| {
            ui.add(egui::Slider::new(&mut s.scatter_history, 1..=200));
        });
        row(ui, &p, "Scatter relative to travel direction", "Rotate hits so 'up' is the direction you were moving (shows overshoot/undershoot)", |ui| {
            ui.checkbox(&mut s.scatter_movement_frame, "");
        });
        row(ui, &p, "Timeline window", "Time span of the key and cursor speed panels", |ui| {
            ui.add(egui::Slider::new(&mut s.timeline_window_ms, 250.0..=10000.0).step_by(50.0).suffix(" ms"));
        });
    });
    group(ui, &p, "Charts", |ui| {
        row(ui, &p, "Rolling window", "Number of hits for the rolling mean / UR lines", |ui| {
            ui.add(egui::Slider::new(&mut s.rolling_window, 5..=200));
        });
    });
}

fn beatmaps(app: &mut App, ui: &mut egui::Ui) {
    let p = app.palette;
    let progress = app.library.progress.clone();
    let running = progress.running.load(Ordering::Relaxed);
    let mut rescan = false;
    {
        let s = &mut app.settings;
        group(ui, &p, "Where to find beatmaps", |ui| {
            row(ui, &p, "osu!stable Songs folders", "Beatmaps and their music are matched to replays by MD5", |ui| {
                ui.vertical(|ui| {
                    let mut remove = None;
                    for (i, f) in s.songs_folders.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(f).color(p.content2));
                            if ui.small_button("✖").clicked() {
                                remove = Some(i);
                            }
                        });
                    }
                    if let Some(i) = remove {
                        s.songs_folders.remove(i);
                    }
                    if ui.button("➕ Add folder…").clicked()
                        && let Some(d) = rfd::FileDialog::new().set_title("Choose an osu! Songs folder").pick_folder() {
                            s.songs_folders.push(d.to_string_lossy().to_string());
                            rescan = true;
                        }
                });
            });
            row(ui, &p, "osu!lazer data folder", "Lazer stores beatmaps by hash; they can be found, but their music can't be matched without lazer's database", |ui| {
                ui.add(egui::TextEdit::singleline(&mut s.lazer_folder).desired_width(260.0).hint_text("~/.local/share/osu"));
                if ui.button("Browse…").clicked()
                    && let Some(d) = rfd::FileDialog::new().pick_folder() {
                        s.lazer_folder = d.to_string_lossy().to_string();
                        rescan = true;
                    }
            });
        });
        group(ui, &p, "Replay history", |ui| {
            row(ui, &p, "Replay folders", "Replays here are added to the history tab (analysed with local beatmaps only)", |ui| {
                ui.vertical(|ui| {
                    let mut remove = None;
                    for (i, f) in s.replay_folders.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(f).color(p.content2));
                            if ui.small_button("✖").clicked() {
                                remove = Some(i);
                            }
                        });
                    }
                    if let Some(i) = remove {
                        s.replay_folders.remove(i);
                    }
                    if ui.button("➕ Add folder…").clicked()
                        && let Some(d) = rfd::FileDialog::new().set_title("Choose a replay folder").pick_folder()
                    {
                        s.replay_folders.push(d.to_string_lossy().to_string());
                    }
                });
            });
            row(ui, &p, "Watch for new replays", "Checks the folders every 10 seconds", |ui| {
                ui.checkbox(&mut s.watch_replays, "");
            });
        });
    }
    theme::card(&p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            if running {
                ui.spinner();
                ui.label(format!("{} — {} found", progress.message.lock(), progress.found.load(Ordering::Relaxed)));
            } else {
                ui.label(format!("{} beatmaps indexed. {}", app.library.len(), progress.message.lock()));
                if ui.button("↻ Rescan").clicked() {
                    rescan = true;
                }
            }
        });
    });
    if rescan {
        app.library.scan(app.settings.songs_folders.clone(), app.settings.lazer_folder.clone());
    }
}

fn online(app: &mut App, ui: &mut egui::Ui) {
    let p = app.palette;
    let stats = app.api.stats.clone();
    let s = &mut app.settings;
    group(ui, &p, "osu! API", |ui| {
        row(ui, &p, "Use the osu! API", "Looks up beatmap info, star ratings, player profiles and missing .osu files", |ui| {
            ui.checkbox(&mut s.online_lookup, "");
        });
        row(ui, &p, "Download missing .osu files", "Fetches the beatmap from osu.ppy.sh when it isn't found locally (music is never downloaded)", |ui| {
            ui.add_enabled(s.online_lookup, egui::Checkbox::new(&mut s.download_osu_files, ""));
        });
        row(ui, &p, "Fetch covers & avatars", "", |ui| {
            ui.add_enabled(s.online_lookup, egui::Checkbox::new(&mut s.fetch_images, ""));
        });
    });
    theme::card(&p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let status = stats.status.lock().clone();
        let (text, col) = match &status {
            ApiStatus::Ready => ("Connected".to_string(), theme::GREEN_LIGHT),
            ApiStatus::Unknown => ("Idle".to_string(), p.content2),
            ApiStatus::NoCredentials => ("No credentials".to_string(), theme::YELLOW),
            ApiStatus::AuthFailed(e) => (format!("Authentication failed ({e})"), theme::RED_LIGHT),
            ApiStatus::Backoff(e) => (format!("Paused: {e}"), theme::YELLOW),
        };
        ui.label(RichText::new(text).color(col));
        let source = crate::api::credentials().map(|c| c.2);
        egui::Grid::new("api-creds").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            if source == Some(CredentialSource::Environment) {
                ui.label("Credentials");
                ui.label(RichText::new("OSU_CLIENT_ID / OSU_CLIENT_SECRET").color(p.light2));
                ui.end_row();
            } else {
                let (id, secret) = &mut app.credential_edit;
                ui.label("Client ID");
                ui.add(egui::TextEdit::singleline(id).desired_width(220.0).hint_text(if source.is_some() { "saved" } else { "" }));
                ui.end_row();
                ui.label("Client secret");
                ui.add(egui::TextEdit::singleline(secret).password(true).desired_width(220.0).hint_text(if source.is_some() { "saved" } else { "" }));
                ui.end_row();
            }
        })
        .response
        .on_hover_text("OAuth app from osu.ppy.sh/home/account/edit. Environment variables take precedence.");
        ui.horizontal(|ui| {
            if source != Some(CredentialSource::Environment) {
                let (id, secret) = &app.credential_edit;
                let can_save = !id.trim().is_empty() && !secret.trim().is_empty();
                if ui.add_enabled(can_save, egui::Button::new("Save")).clicked() {
                    match crate::api::save_credentials(id, secret) {
                        Ok(()) => {
                            app.credential_edit = Default::default();
                            app.api.credentials_changed();
                            app.api_test = None;
                        }
                        Err(e) => app.api_test = Some(Err(format!("{e:#}"))),
                    }
                }
                if source == Some(CredentialSource::File) && ui.button("Forget").clicked() {
                    let _ = crate::api::save_credentials("", "");
                    app.api.credentials_changed();
                    app.api_test = None;
                }
            }
            let busy = app.api.is_pending(&ApiRequest::TestConnection);
            if ui.add_enabled(source.is_some() && !busy, egui::Button::new("Test connection")).on_hover_text("Requests one fresh token").clicked() {
                app.api_test = None;
                app.api.request(ApiRequest::TestConnection);
            }
            if busy {
                ui.spinner();
            }
            match &app.api_test {
                Some(Ok(())) => {
                    ui.label(RichText::new("✔ OK").color(theme::GREEN_LIGHT));
                }
                Some(Err(e)) => {
                    ui.label(RichText::new(format!("✖ {e}")).color(theme::RED_LIGHT));
                }
                None => {}
            }
        });
        ui.add_space(4.0);
        ui.label(theme::subtle(
            &p,
            format!(
                "{} requests · {} cached · {:.1} MB",
                stats.network_requests.load(Ordering::Relaxed),
                stats.cache_hits.load(Ordering::Relaxed),
                ApiClient::cache_size_bytes() as f64 / 1_048_576.0
            ),
        ));
        if ui.button("Clear API cache").clicked() {
            let _ = ApiClient::clear_cache();
        }
    });
}

fn shortcuts(p: &Palette, ui: &mut egui::Ui) {
    theme::card(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::Grid::new("shortcuts").num_columns(2).striped(true).spacing([30.0, 8.0]).show(ui, |ui| {
            for (k, v) in SHORTCUTS {
                ui.label(RichText::new(*k).font(theme::bold(14.0)).color(p.highlight1));
                ui.label(*v);
                ui.end_row();
            }
        });
    });
}

fn about(p: &Palette, ui: &mut egui::Ui) {
    theme::card(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(format!("osu! replay viewer v{}", env!("CARGO_PKG_VERSION"))).font(theme::bold(16.0)).color(p.content1));
        ui.label("Replays are re-simulated with osu!stable judgement rules (hit windows, notelock, slider follow area, legacy slider end) to explain every hit and miss.");
        ui.add_space(6.0);
        ui.label(theme::subtle(p, "Not affiliated with ppy Pty Ltd. Font: Inter (OFL)."));
        let _ = with_alpha(p.light1, 1.0);
    });
}

fn reset_section(s: &mut Settings, section: usize) {
    let d = Settings::default();
    match section {
        0 => {
            s.ui_scale = d.ui_scale;
            s.hue = d.hue;
            s.custom_font_path = d.custom_font_path;
            s.panels = d.panels;
            s.panel_columns = d.panel_columns;
        }
        1 => {
            s.master_volume = d.master_volume;
            s.music_volume = d.music_volume;
            s.hit_sound_volume = d.hit_sound_volume;
            s.hit_sounds = d.hit_sounds;
            s.music_offset_ms = d.music_offset_ms;
            s.apply_mod_rate = d.apply_mod_rate;
        }
        2 => {
            s.cursor_size = d.cursor_size;
            s.cursor_trail_ms = d.cursor_trail_ms;
            s.cursor_colour = d.cursor_colour;
            s.cursor_colour_by_key = d.cursor_colour_by_key;
            s.show_cursor_path = d.show_cursor_path;
            s.cursor_path_future_ms = d.cursor_path_future_ms;
            s.show_frame_markers = d.show_frame_markers;
            s.show_ideal_path = d.show_ideal_path;
            s.show_click_markers = d.show_click_markers;
            s.show_approach_circles = d.show_approach_circles;
            s.hidden_visuals = d.hidden_visuals;
            s.snaking_sliders = d.snaking_sliders;
            s.show_follow_points = d.show_follow_points;
            s.show_judgements = d.show_judgements;
            s.show_300s = d.show_300s;
            s.show_background = d.show_background;
            s.background_dim = d.background_dim;
            s.show_hit_error_bar = d.show_hit_error_bar;
            s.show_key_overlay = d.show_key_overlay;
            s.show_playfield_border = d.show_playfield_border;
        }
        3 => {
            s.scatter_history = d.scatter_history;
            s.scatter_movement_frame = d.scatter_movement_frame;
            s.timeline_window_ms = d.timeline_window_ms;
            s.rolling_window = d.rolling_window;
        }
        5 => {
            s.online_lookup = d.online_lookup;
            s.download_osu_files = d.download_osu_files;
            s.fetch_images = d.fetch_images;
        }
        _ => {}
    }
}

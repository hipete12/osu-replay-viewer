//! Persistent user settings (TOML in the platform config directory).

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub fn project_dirs() -> Option<directories::ProjectDirs> {
    directories::ProjectDirs::from("dev", "osu-replay-viewer", "osu-replay-viewer")
}

pub fn config_dir() -> PathBuf {
    project_dirs().map(|d| d.config_dir().to_path_buf()).unwrap_or_else(|| PathBuf::from(".osu-replay-viewer"))
}

pub fn cache_dir() -> PathBuf {
    project_dirs().map(|d| d.cache_dir().to_path_buf()).unwrap_or_else(|| PathBuf::from(".osu-replay-viewer/cache"))
}

pub fn data_dir() -> PathBuf {
    project_dirs().map(|d| d.data_dir().to_path_buf()).unwrap_or_else(|| PathBuf::from(".osu-replay-viewer/data"))
}

/// Which live panels are shown on the right side of the Main tab, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PanelKind {
    LiveStats,
    HitScatter,
    TimingBar,
    CurrentObject,
    KeyTimeline,
    CursorSpeed,
    AimAnalysis,
    TapRhythm,
    Slider,
}

impl PanelKind {
    pub const ALL: [PanelKind; 9] = [
        PanelKind::LiveStats,
        PanelKind::HitScatter,
        PanelKind::TimingBar,
        PanelKind::CurrentObject,
        PanelKind::KeyTimeline,
        PanelKind::CursorSpeed,
        PanelKind::AimAnalysis,
        PanelKind::TapRhythm,
        PanelKind::Slider,
    ];

    pub fn title(self) -> &'static str {
        match self {
            PanelKind::LiveStats => "Live stats",
            PanelKind::HitScatter => "Hit scatter",
            PanelKind::TimingBar => "Timing",
            PanelKind::CurrentObject => "Current object",
            PanelKind::KeyTimeline => "Key presses",
            PanelKind::CursorSpeed => "Cursor speed",
            PanelKind::AimAnalysis => "Aim & reading",
            PanelKind::TapRhythm => "Tap rhythm",
            PanelKind::Slider => "Slider & spinner",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            PanelKind::LiveStats => "Combo, accuracy, judgement counts and UR up to the current time",
            PanelKind::HitScatter => "Where your recent clicks landed relative to the circle centre",
            PanelKind::TimingBar => "Hit error meter of recent hits plus a rolling timing graph",
            PanelKind::CurrentObject => "Details of the object being played: timing, spacing, snap and result",
            PanelKind::KeyTimeline => "Piano-roll of K1/K2/M1/M2 around the current time against note timings",
            PanelKind::CursorSpeed => "Cursor velocity around the current time with note markers",
            PanelKind::AimAnalysis => "Overshoot/undershoot and how early the cursor reached each note",
            PanelKind::TapRhythm => "Your tap intervals compared with the map's rhythm",
            PanelKind::Slider => "Follow-circle tracking and spinner RPM for the current object",
        }
    }
}

/// Overrides for one chart; `None` / `false` keep the built-in default.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChartStyle {
    pub height: Option<f32>,
    pub hide_legend: bool,
    pub hide_grid: bool,
    pub series: std::collections::BTreeMap<String, SeriesStyle>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SeriesStyle {
    /// sRGBA.
    pub colour: Option<[u8; 4]>,
    /// Point radius, line width or bar width, depending on the series.
    pub size: Option<f32>,
    /// `None` = the chart's default.
    pub visible: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    // General
    pub ui_scale: f32,
    pub hue: u16,
    pub custom_font_path: String,
    pub reduce_motion: bool,

    // Audio
    pub master_volume: f32,
    pub music_volume: f32,
    pub hit_sound_volume: f32,
    pub hit_sounds: bool,
    /// Positive values make the music play later relative to the replay.
    pub music_offset_ms: f64,
    /// Play at the mod's rate (DT 1.5x etc.) when the speed multiplier is 1.0.
    pub apply_mod_rate: bool,

    // Playfield
    pub cursor_size: f32,
    pub cursor_trail_ms: f64,
    pub cursor_colour: [u8; 3],
    pub cursor_colour_by_key: bool,
    pub show_cursor_path: bool,
    pub cursor_path_future_ms: f64,
    pub show_frame_markers: bool,
    /// Straight lines between consecutive notes around the play head (to compare with the cursor path).
    pub show_ideal_path: bool,
    pub show_approach_circles: bool,
    pub hidden_visuals: bool,
    pub show_background: bool,
    pub background_dim: f32,
    pub show_follow_points: bool,
    pub show_judgements: bool,
    pub show_300s: bool,
    pub show_hit_error_bar: bool,
    pub show_key_overlay: bool,
    pub show_playfield_border: bool,
    pub show_click_markers: bool,
    pub snaking_sliders: bool,

    // Analysis
    pub scatter_history: usize,
    pub scatter_movement_frame: bool,
    pub rolling_window: usize,
    pub timeline_window_ms: f64,
    pub panels: Vec<PanelKind>,
    pub panel_columns: usize,

    // Beatmaps & online
    pub songs_folders: Vec<String>,
    pub lazer_folder: String,
    pub online_lookup: bool,
    pub download_osu_files: bool,
    pub fetch_images: bool,

    // History
    /// Replay folders imported into the history automatically (opt-in).
    pub replay_folders: Vec<String>,
    pub watch_replays: bool,

    /// Per-chart appearance overrides (chart id → style), edited with each chart's ⚙ button.
    pub chart_styles: std::collections::BTreeMap<String, ChartStyle>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            ui_scale: 1.0,
            hue: 255,
            custom_font_path: String::new(),
            reduce_motion: false,
            master_volume: 0.8,
            music_volume: 0.7,
            hit_sound_volume: 0.4,
            hit_sounds: true,
            music_offset_ms: 0.0,
            apply_mod_rate: true,
            cursor_size: 1.0,
            cursor_trail_ms: 120.0,
            cursor_colour: [255, 220, 120],
            cursor_colour_by_key: true,
            show_cursor_path: true,
            cursor_path_future_ms: 0.0,
            show_frame_markers: false,
            show_ideal_path: false,
            show_approach_circles: true,
            hidden_visuals: true,
            show_background: true,
            background_dim: 0.8,
            show_follow_points: true,
            show_judgements: true,
            show_300s: false,
            show_hit_error_bar: true,
            show_key_overlay: true,
            show_playfield_border: true,
            show_click_markers: true,
            snaking_sliders: true,
            scatter_history: 20,
            scatter_movement_frame: false,
            rolling_window: 30,
            timeline_window_ms: 2000.0,
            panels: vec![
                PanelKind::LiveStats,
                PanelKind::HitScatter,
                PanelKind::TimingBar,
                PanelKind::CurrentObject,
                PanelKind::KeyTimeline,
                PanelKind::AimAnalysis,
                PanelKind::CursorSpeed,
                PanelKind::TapRhythm,
                PanelKind::Slider,
            ],
            panel_columns: 2,
            songs_folders: default_songs_folders(),
            lazer_folder: default_lazer_folder(),
            online_lookup: true,
            download_osu_files: true,
            fetch_images: true,
            replay_folders: Vec::new(),
            watch_replays: false,
            chart_styles: Default::default(),
        }
    }
}

fn default_songs_folders() -> Vec<String> {
    let mut out = Vec::new();
    if let Some(home) = directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf()) {
        for candidate in [
            ".local/share/osu-wine/osu!/Songs",
            ".local/share/osu-wine/OSU/Songs",
            "osu!/Songs",
            ".wine/drive_c/osu!/Songs",
        ] {
            let p = home.join(candidate);
            if p.is_dir() {
                out.push(p.to_string_lossy().to_string());
            }
        }
    }
    out
}

fn default_lazer_folder() -> String {
    directories::BaseDirs::new()
        .map(|b| b.data_dir().join("osu"))
        .filter(|p| p.join("files").is_dir())
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default()
}

impl Settings {
    fn path() -> PathBuf {
        config_dir().join("settings.toml")
    }

    pub fn load() -> Self {
        std::fs::read_to_string(Self::path()).ok().and_then(|s| toml::from_str(&s).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        let path = Self::path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        match toml::to_string_pretty(self) {
            Ok(s) => {
                if let Err(e) = std::fs::write(&path, s) {
                    log::warn!("could not save settings: {e}");
                }
            }
            Err(e) => log::warn!("could not serialise settings: {e}"),
        }
    }
}

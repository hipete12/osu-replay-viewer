//! Application state, loading pipeline, top bar and keyboard handling.

use super::theme::{self, Palette};
use crate::analysis::judge::{EventKind, Judgement};
use crate::analysis::synth;
use crate::analysis::{Analysis, analyse};
use crate::api::{ApiClient, ApiPayload, ApiRequest, OnlineBeatmap, OnlineUser};
use crate::audio::{self, AudioEngine, Track};
use crate::library::{Library, downloaded_beatmap_path};
use crate::osu::beatmap::{Beatmap, EARLY_VERSION_TIMING_OFFSET, NestedKind, ObjectKind, PlayableBeatmap};
use crate::osu::mods::LegacyMods;
use crate::osu::osr::Replay;
use crate::settings::{Settings, cache_dir};
use crossbeam_channel::{Receiver, Sender, unbounded};
use egui::{Color32, RichText, TextureHandle};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Main,
    Overview,
    Compare,
    History,
    Settings,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SessionStatus {
    FindingBeatmap,
    LookingUpOnline,
    Downloading,
    Analysing,
    Ready,
    NeedBeatmap(String),
    Unsupported(String),
    Failed(String),
}

pub struct Session {
    pub id: u64,
    pub path: Option<PathBuf>,
    pub replay: Arc<Replay>,
    pub status: SessionStatus,
    pub beatmap: Option<Arc<Beatmap>>,
    pub map: Option<Arc<PlayableBeatmap>>,
    pub analysis: Option<Arc<Analysis>>,
    pub track: Option<Arc<Track>>,
    pub audio_note: String,
    pub background: Option<TextureHandle>,
    pub online_beatmap: Option<OnlineBeatmap>,
    pub online_user: Option<OnlineUser>,
    pub cover: Option<TextureHandle>,
    pub avatar: Option<TextureHandle>,
    pub colour: Color32,
    pub is_demo: bool,
    pub ghost: bool,
}

impl Session {
    pub fn title(&self) -> String {
        match &self.beatmap {
            Some(b) => format!("{} — {}", self.replay.player, b.display_title()),
            None => match &self.online_beatmap {
                Some(o) => format!("{} — {} - {} [{}]", self.replay.player, o.artist, o.title, o.version),
                None => format!("{} — {}", self.replay.player, self.replay.beatmap_md5),
            },
        }
    }

    pub fn ready(&self) -> bool {
        self.status == SessionStatus::Ready
    }
}

enum Job {
    Analysed { id: u64, beatmap: Arc<Beatmap>, map: Arc<PlayableBeatmap>, analysis: Arc<Analysis>, replay: Arc<Replay> },
    Audio { id: u64, track: Result<Arc<Track>, String> },
    Background { id: u64, image: egui::ColorImage },
    Failed { id: u64, message: String },
}

#[derive(Clone)]
pub struct Toast {
    pub text: String,
    pub colour: Color32,
    pub until: Instant,
}

/// Replay playback clock in map time.
pub struct Clock {
    pub time: f64,
    pub playing: bool,
    last: Option<Instant>,
}

impl Clock {
    fn tick(&mut self, rate: f64, end: f64) -> f64 {
        let now = Instant::now();
        let mut advanced = 0.0;
        if self.playing
            && let Some(last) = self.last {
                let dt = now.duration_since(last).as_secs_f64() * 1000.0;
                advanced = dt.min(250.0) * rate;
                self.time += advanced;
                if self.time >= end {
                    self.time = end;
                    self.playing = false;
                }
            }
        self.last = Some(now);
        advanced
    }
}

pub struct App {
    pub settings: Settings,
    pub palette: Palette,
    settings_saved: Settings,
    settings_changed_at: Option<Instant>,
    pub api: ApiClient,
    pub library: Library,
    pub audio: AudioEngine,
    pub sessions: Vec<Session>,
    pub active: usize,
    next_id: u64,
    pub tab: Tab,
    pub settings_section: usize,
    pub clock: Clock,
    /// User speed multiplier (on top of the mod rate).
    pub speed: f64,
    jobs_tx: Sender<Job>,
    jobs_rx: Receiver<Job>,
    pub toasts: Vec<Toast>,
    last_hitsound_time: f64,
    /// A/B loop points (map time). The loop is active when both are set.
    pub loop_a: Option<f64>,
    pub loop_b: Option<f64>,
    /// Which loop handle is being dragged on the seek bar (0 = A, 1 = B).
    pub loop_drag: Option<u8>,
    pub font_error: Option<String>,
    pub main_state: super::main_tab::MainState,
    pub overview_state: super::overview::OverviewState,
    pub show_help: bool,
    applied_hue: u16,
    applied_scale: f32,
    applied_font: String,
    debug_frames: u32,
    debug_requested: bool,
    /// Forced vertical scroll offset for the current page (screenshot hook only).
    pub debug_scroll: Option<f32>,
    debug_done: Arc<std::sync::atomic::AtomicBool>,
    /// Result of the last Settings → Online "Test connection".
    pub api_test: Option<Result<(), String>>,
    /// Credential fields being edited in Settings → Online.
    pub credential_edit: (String, String),
    pub history: crate::history::History,
    pub importer: crate::history::Importer,
    last_history_scan: Option<Instant>,
    last_history_save: Instant,
    /// Replay paths that should open with their ghost cursor enabled.
    pub ghost_paths: std::collections::HashSet<PathBuf>,
    pub history_state: super::history_tab::HistoryState,
}

const SESSION_COLOURS: [Color32; 6] = [theme::PINK, theme::BLUE, theme::YELLOW, theme::GREEN_LIGHT, theme::ORANGE, theme::PURPLE];

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, initial_paths: Vec<PathBuf>) -> Self {
        let settings = Settings::load();
        let palette = Palette::new(settings.hue as f32);
        let font_error = theme::install_fonts(&cc.egui_ctx, &settings.custom_font_path);
        theme::apply_style(&cc.egui_ctx, &palette, settings.ui_scale);
        let (jobs_tx, jobs_rx) = unbounded();
        let library = Library::load();
        let mut app = Self {
            library: library.clone(),
            settings_saved: settings.clone(),
            applied_hue: settings.hue,
            applied_scale: settings.ui_scale,
            applied_font: settings.custom_font_path.clone(),
            settings,
            palette,
            settings_changed_at: None,
            api: ApiClient::new(),
            audio: AudioEngine::new(),
            sessions: Vec::new(),
            active: 0,
            next_id: 1,
            tab: Tab::Main,
            settings_section: 0,
            clock: Clock { time: 0.0, playing: false, last: None },
            speed: 1.0,
            jobs_tx,
            jobs_rx,
            toasts: Vec::new(),
            last_hitsound_time: f64::NEG_INFINITY,
            loop_a: None,
            loop_b: None,
            loop_drag: None,
            font_error,
            main_state: Default::default(),
            overview_state: Default::default(),
            show_help: false,
            debug_frames: 0,
            debug_requested: false,
            debug_scroll: None,
            debug_done: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            api_test: None,
            credential_edit: Default::default(),
            history: crate::history::History::load(),
            importer: crate::history::Importer::new(library.clone()),
            last_history_scan: None,
            last_history_save: Instant::now(),
            ghost_paths: Default::default(),
            history_state: Default::default(),
        };
        // Refresh the beatmap index in the background (incremental, cheap when nothing changed).
        app.library.scan(app.settings.songs_folders.clone(), app.settings.lazer_folder.clone());
        if initial_paths.is_empty() {
            app.load_demo();
        } else {
            app.open_paths(initial_paths);
        }
        app
    }

    pub fn toast(&mut self, text: impl Into<String>, colour: Color32) {
        self.toasts.push(Toast { text: text.into(), colour, until: Instant::now() + Duration::from_secs(5) });
    }

    pub fn active_session(&self) -> Option<&Session> {
        self.sessions.get(self.active)
    }

    /// Effective playback rate (map ms per real ms).
    pub fn playback_rate(&self) -> f64 {
        let mod_rate = if self.settings.apply_mod_rate { self.active_session().map(|s| s.replay.mods.rate).unwrap_or(1.0) } else { 1.0 };
        self.speed * mod_rate
    }

    pub fn time_range(&self) -> (f64, f64) {
        match self.active_session() {
            Some(s) => {
                let first_frame = s.replay.frames.first().map(|f| f.time).unwrap_or(0.0);
                let last_frame = s.replay.frames.last().map(|f| f.time).unwrap_or(0.0);
                match &s.map {
                    Some(m) => ((m.first_time() - 2000.0).max(first_frame.min(0.0)), (m.last_time() + 1500.0).max(last_frame).max(m.first_time())),
                    None => (first_frame, last_frame),
                }
            }
            None => (0.0, 1000.0),
        }
    }

    pub fn seek(&mut self, time: f64) {
        let (a, b) = self.time_range();
        self.clock.time = time.clamp(a, b);
        self.last_hitsound_time = self.clock.time;
    }

    /// The active A/B loop, if both points are set.
    pub fn ab_loop(&self) -> Option<(f64, f64)> {
        match (self.loop_a, self.loop_b) {
            (Some(a), Some(b)) if b > a => Some((a, b)),
            _ => None,
        }
    }

    pub fn clear_loop(&mut self) {
        self.loop_a = None;
        self.loop_b = None;
        self.loop_drag = None;
    }

    /// Sets loop point A (`end == false`) or B at `time`, keeping A before B.
    pub fn set_loop_point(&mut self, end: bool, time: f64) {
        if end {
            self.loop_b = Some(time);
        } else {
            self.loop_a = Some(time);
        }
        if let (Some(a), Some(b)) = (self.loop_a, self.loop_b)
            && b < a
        {
            self.loop_a = Some(b);
            self.loop_b = Some(a);
        }
    }

    /// Loops around the mistake nearest to the play head (from just before it appears to shortly after).
    fn loop_nearest_mistake(&mut self) {
        let Some(s) = self.active_session() else { return };
        let (Some(an), Some(map)) = (s.analysis.as_ref(), s.map.as_ref()) else { return };
        let t = self.clock.time;
        let Some(m) = an.mistakes.iter().min_by(|a, b| (a.time - t).abs().total_cmp(&(b.time - t).abs())) else { return };
        let (a, b) = (m.time - map.difficulty.preempt - 300.0, m.time + 500.0);
        self.loop_a = Some(a);
        self.loop_b = Some(b);
        self.seek(a);
        self.clock.playing = true;
    }

    pub fn set_active(&mut self, idx: usize) {
        if idx >= self.sessions.len() {
            return;
        }
        self.active = idx;
        self.clock.playing = false;
        self.clear_loop();
        let track = self.sessions[idx].track.clone();
        self.audio.set_track(track);
        let start = self.sessions[idx].map.as_ref().map(|m| m.first_time() - 1500.0).unwrap_or(0.0);
        self.seek(start);
        self.main_state.reset_view();
    }

    // ------------------------------------------------------------------------------------------
    // Loading
    // ------------------------------------------------------------------------------------------

    pub fn open_dialog(&mut self) {
        let files = rfd::FileDialog::new()
            .add_filter("osu! files", &["osr", "osz", "osu"])
            .add_filter("Replays", &["osr"])
            .set_title("Open replays, beatmaps or .osz archives")
            .pick_files();
        if let Some(files) = files {
            self.open_paths(files);
        }
    }

    pub fn open_paths(&mut self, paths: Vec<PathBuf>) {
        let mut new_beatmaps = false;
        let mut first_new = None;
        // Beatmaps/archives first so replays opened together can find them.
        let mut sorted = paths;
        sorted.sort_by_key(|p| ext_of(p) == "osr");
        for path in sorted {
            match ext_of(&path).as_str() {
                "osr" => match Replay::load(&path) {
                    Ok(replay) => {
                        if self.sessions.iter().any(|s| s.replay.replay_md5 == replay.replay_md5 && !replay.replay_md5.is_empty()) {
                            self.toast("That replay is already open", theme::YELLOW);
                            continue;
                        }
                        let idx = self.add_session(replay, Some(path), false);
                        first_new.get_or_insert(idx);
                    }
                    Err(e) => self.toast(format!("Could not open replay: {e:#}"), theme::RED_LIGHT),
                },
                "osz" => match self.library.import_osz(&path) {
                    Ok(_) => {
                        new_beatmaps = true;
                        self.toast(format!("Imported {}", file_name(&path)), theme::GREEN_LIGHT);
                    }
                    Err(e) => self.toast(format!("Could not import .osz: {e:#}"), theme::RED_LIGHT),
                },
                "osu" => match self.library.add_file(&path) {
                    Ok(_) => {
                        new_beatmaps = true;
                        self.toast(format!("Added beatmap {}", file_name(&path)), theme::GREEN_LIGHT);
                    }
                    Err(e) => self.toast(format!("Could not read beatmap: {e:#}"), theme::RED_LIGHT),
                },
                other => self.toast(format!("Unsupported file type: .{other}"), theme::YELLOW),
            }
        }
        if new_beatmaps {
            let waiting: Vec<usize> = (0..self.sessions.len())
                .filter(|&i| matches!(self.sessions[i].status, SessionStatus::NeedBeatmap(_) | SessionStatus::Failed(_)))
                .collect();
            for i in waiting {
                self.resolve_beatmap(i);
            }
            // A newly added beatmap may also provide audio for a session loaded from the download cache.
            let no_audio: Vec<usize> = (0..self.sessions.len()).filter(|&i| self.sessions[i].ready() && self.sessions[i].track.is_none() && !self.sessions[i].is_demo).collect();
            for i in no_audio {
                if let Some(entry) = self.library.find(&self.sessions[i].replay.beatmap_md5) {
                    self.sessions[i].status = SessionStatus::Analysing;
                    self.spawn_analysis(i, entry.path);
                }
            }
        }
        if let Some(idx) = first_new {
            self.set_active(idx);
            self.tab = Tab::Main;
        }
    }

    fn add_session(&mut self, replay: Replay, path: Option<PathBuf>, is_demo: bool) -> usize {
        let id = self.next_id;
        self.next_id += 1;
        let colour = SESSION_COLOURS[(id as usize - 1) % SESSION_COLOURS.len()];
        let replay = Arc::new(replay);
        let ghost = path.as_ref().is_some_and(|p| self.ghost_paths.remove(p));
        self.sessions.push(Session {
            id,
            path,
            replay,
            status: SessionStatus::FindingBeatmap,
            beatmap: None,
            map: None,
            analysis: None,
            track: None,
            audio_note: String::new(),
            background: None,
            online_beatmap: None,
            online_user: None,
            cover: None,
            avatar: None,
            colour,
            is_demo,
            ghost,
        });
        let idx = self.sessions.len() - 1;
        if !is_demo {
            self.request_online_metadata(idx);
            self.resolve_beatmap(idx);
        }
        idx
    }

    fn online_allowed(&self) -> bool {
        self.settings.online_lookup && ApiClient::has_credentials()
    }

    fn request_online_metadata(&mut self, idx: usize) {
        if !self.online_allowed() {
            return;
        }
        let r = self.sessions[idx].replay.clone();
        if r.mode == 0 {
            self.api.request(ApiRequest::BeatmapByChecksum(r.beatmap_md5.clone()));
        }
        if !r.player.is_empty() {
            self.api.request(ApiRequest::User { id: r.lazer_user_id, name: r.player.clone() });
        }
    }

    pub fn resolve_beatmap(&mut self, idx: usize) {
        let s = &self.sessions[idx];
        if s.replay.mode != 0 {
            let mode = s.replay.mode_name().to_string();
            self.sessions[idx].status = SessionStatus::Unsupported(format!("{mode} replays aren't supported yet — only osu!standard."));
            return;
        }
        let md5 = s.replay.beatmap_md5.clone();
        if let Some(entry) = self.library.find(&md5) {
            self.sessions[idx].status = SessionStatus::Analysing;
            self.spawn_analysis(idx, entry.path);
            return;
        }
        let cached = downloaded_beatmap_path(&md5);
        if cached.is_file() {
            self.sessions[idx].status = SessionStatus::Analysing;
            self.spawn_analysis(idx, cached);
            return;
        }
        if self.online_allowed() && self.settings.download_osu_files {
            self.sessions[idx].status = SessionStatus::LookingUpOnline;
            if let Some(o) = self.sessions[idx].online_beatmap.clone() {
                self.sessions[idx].status = SessionStatus::Downloading;
                self.api.request(ApiRequest::OsuFile { beatmap_id: o.id, md5 });
            } else {
                self.api.request(ApiRequest::BeatmapByChecksum(md5));
            }
            return;
        }
        let why = if !ApiClient::has_credentials() {
            "Beatmap not found. Add a Songs folder, drop the .osz/.osu, or add API credentials (Settings → Online)."
        } else {
            "Beatmap not found. Add a Songs folder or drop the .osz/.osu."
        };
        self.sessions[idx].status = SessionStatus::NeedBeatmap(why.into());
    }

    /// Collects background imports, rescans watched folders every 10 s and saves the history.
    fn update_history(&mut self) {
        while let Ok(entry) = self.importer.rx.try_recv() {
            self.history.insert(entry);
        }
        if self.settings.watch_replays && self.last_history_scan.is_none_or(|t| t.elapsed() > Duration::from_secs(10)) {
            self.last_history_scan = Some(Instant::now());
            let known = self.history.paths();
            self.importer.scan(&self.settings.replay_folders, &known);
        }
        if self.last_history_save.elapsed() > Duration::from_secs(3) {
            self.last_history_save = Instant::now();
            self.history.save_if_dirty();
        }
    }

    fn spawn_analysis(&mut self, idx: usize, beatmap_path: PathBuf) {
        let s = &self.sessions[idx];
        let id = s.id;
        let replay = s.replay.clone();
        let tx = self.jobs_tx.clone();
        let want_audio = s.track.is_none();
        std::thread::spawn(move || {
            let mut beatmap = match Beatmap::load(&beatmap_path) {
                Ok(b) => b,
                Err(e) => {
                    let _ = tx.send(Job::Failed { id, message: format!("{e:#}") });
                    return;
                }
            };
            if !beatmap.md5.eq_ignore_ascii_case(&replay.beatmap_md5) {
                let _ = tx.send(Job::Failed { id, message: "The beatmap file doesn't match the replay (it was probably updated).".into() });
                return;
            }
            // Beatmaps in the lazer store find their audio/background through lazer's database.
            let mut lazer_error = None;
            match crate::lazer::beatmap_files(&beatmap_path) {
                Some(Ok(files)) => beatmap.files = Some(files),
                Some(Err(e)) => {
                    log::warn!("lazer files for {}: {e:#}", beatmap_path.display());
                    lazer_error = Some(format!("{e:#}"));
                }
                None => {}
            }
            let mut replay_owned = (*replay).clone();
            if beatmap.format_version < 5 {
                replay_owned.shift_frames(EARLY_VERSION_TIMING_OFFSET);
            }
            let map = PlayableBeatmap::new(&beatmap, &replay_owned.mods);
            let analysis = analyse(&beatmap, &map, &replay_owned);
            let beatmap = Arc::new(beatmap);
            let _ = tx.send(Job::Analysed {
                id,
                beatmap: beatmap.clone(),
                map: Arc::new(map),
                analysis: Arc::new(analysis),
                replay: Arc::new(replay_owned),
            });
            if let Some(bg) = beatmap.background_path()
                && let Ok(img) = load_color_image(&std::fs::read(&bg).unwrap_or_default(), 1600) {
                    let _ = tx.send(Job::Background { id, image: img });
                }
            if want_audio {
                let track = match beatmap.audio_path() {
                    Some(p) => audio::decode_file(&p).map(Arc::new).map_err(|e| format!("{e:#}")),
                    None => Err(if beatmap.audio_filename.is_empty() {
                        String::new()
                    } else if let Some(e) = &lazer_error {
                        format!("Audio not found: couldn't read lazer's database ({e})")
                    } else if beatmap.files.is_some() {
                        format!("Audio file \"{}\" not found in lazer's files", beatmap.audio_filename)
                    } else {
                        format!("Audio file \"{}\" not found next to the beatmap", beatmap.audio_filename)
                    }),
                };
                let _ = tx.send(Job::Audio { id, track });
            }
        });
    }

    pub fn load_demo(&mut self) {
        let text = synth::demo_beatmap_text();
        let path = cache_dir().join("demo").join("demo.osu");
        let _ = std::fs::create_dir_all(path.parent().unwrap());
        let _ = std::fs::write(&path, &text);
        let beatmap = match Beatmap::load(&path) {
            Ok(b) => b,
            Err(e) => {
                self.toast(format!("Demo failed: {e:#}"), theme::RED_LIGHT);
                return;
            }
        };
        let map = PlayableBeatmap::new(&beatmap, &crate::osu::mods::ModSet::from_legacy(LegacyMods(0)));
        let replay = synth::synth_replay(&map, &beatmap.md5, &synth::SynthParams::default());
        let analysis = analyse(&beatmap, &map, &replay);
        let idx = self.add_session(replay, None, true);
        let duration = map.last_time() + 3000.0;
        let track = Arc::new(audio::synth_demo_track(duration, 180.0, map.first_time()));
        let s = &mut self.sessions[idx];
        s.beatmap = Some(Arc::new(beatmap));
        s.map = Some(Arc::new(map));
        s.analysis = Some(Arc::new(analysis));
        s.track = Some(track);
        s.status = SessionStatus::Ready;
        s.audio_note = "Generated drum loop".into();
        self.set_active(idx);
    }

    pub fn close_session(&mut self, idx: usize) {
        if idx >= self.sessions.len() {
            return;
        }
        self.sessions.remove(idx);
        if self.sessions.is_empty() {
            self.active = 0;
            self.audio.set_track(None);
        } else {
            let new_active = if self.active >= self.sessions.len() { self.sessions.len() - 1 } else { self.active.min(self.sessions.len() - 1) };
            self.set_active(new_active);
        }
    }

    fn handle_jobs(&mut self, ctx: &egui::Context) {
        while let Ok(job) = self.jobs_rx.try_recv() {
            match job {
                Job::Analysed { id, beatmap, map, analysis, replay } => {
                    if let Some(i) = self.sessions.iter().position(|s| s.id == id) {
                        let s = &mut self.sessions[i];
                        s.beatmap = Some(beatmap);
                        s.map = Some(map);
                        s.analysis = Some(analysis);
                        s.replay = replay;
                        s.status = SessionStatus::Ready;
                        if let (Some(path), false) = (&s.path, s.is_demo)
                            && let (Some(key), Some(b), Some(m), Some(a)) = (crate::history::file_md5(path), &s.beatmap, &s.map, &s.analysis)
                        {
                            let entry = crate::history::HistoryEntry::new(key, path.clone(), &s.replay).with_analysis(b, m, a);
                            self.history.insert(entry);
                        }
                        if i == self.active {
                            self.set_active(i);
                        }
                    }
                }
                Job::Audio { id, track } => {
                    if let Some(i) = self.sessions.iter().position(|s| s.id == id) {
                        match track {
                            Ok(t) => {
                                self.sessions[i].audio_note = format!("{:.0}s of audio", t.duration_ms() / 1000.0);
                                self.sessions[i].track = Some(t.clone());
                                if i == self.active {
                                    self.audio.set_track(Some(t));
                                }
                            }
                            Err(e) => self.sessions[i].audio_note = e,
                        }
                    }
                }
                Job::Background { id, image } => {
                    if let Some(s) = self.sessions.iter_mut().find(|s| s.id == id) {
                        s.background = Some(ctx.load_texture(format!("bg-{id}"), image, egui::TextureOptions::LINEAR));
                    }
                }
                Job::Failed { id, message } => {
                    if let Some(s) = self.sessions.iter_mut().find(|s| s.id == id) {
                        s.status = SessionStatus::Failed(message);
                    }
                }
            }
        }
    }

    fn handle_api(&mut self, ctx: &egui::Context) {
        for resp in self.api.poll() {
            match (&resp.request, resp.payload) {
                (ApiRequest::BeatmapByChecksum(md5), ApiPayload::Json(j)) => {
                    let Some(o) = OnlineBeatmap::from_json(&j) else { continue };
                    if self.settings.fetch_images
                        && let Some(url) = o.cover_url.clone() {
                            self.api.request(ApiRequest::Image { url, key: format!("cover-{}", o.beatmapset_id) });
                        }
                    let idxs: Vec<usize> = (0..self.sessions.len()).filter(|&i| self.sessions[i].replay.beatmap_md5.eq_ignore_ascii_case(md5)).collect();
                    for i in idxs {
                        self.sessions[i].online_beatmap = Some(o.clone());
                        if self.sessions[i].status == SessionStatus::LookingUpOnline {
                            self.sessions[i].status = SessionStatus::Downloading;
                            self.api.request(ApiRequest::OsuFile { beatmap_id: o.id, md5: md5.clone() });
                        }
                    }
                }
                (ApiRequest::BeatmapByChecksum(md5), payload) => {
                    let msg = match payload {
                        ApiPayload::NotFound => "This beatmap isn't on the osu! website (unsubmitted or updated). Drop the .osu/.osz onto the window.".to_string(),
                        ApiPayload::Error(e) => format!("Online lookup failed: {e}"),
                        _ => continue,
                    };
                    for s in self.sessions.iter_mut().filter(|s| s.replay.beatmap_md5.eq_ignore_ascii_case(md5)) {
                        if s.status == SessionStatus::LookingUpOnline {
                            s.status = SessionStatus::NeedBeatmap(msg.clone());
                        }
                    }
                }
                (ApiRequest::OsuFile { md5, .. }, ApiPayload::Bytes(_)) => {
                    let idxs: Vec<usize> = (0..self.sessions.len())
                        .filter(|&i| self.sessions[i].replay.beatmap_md5.eq_ignore_ascii_case(md5) && self.sessions[i].status == SessionStatus::Downloading)
                        .collect();
                    for i in idxs {
                        self.sessions[i].status = SessionStatus::Analysing;
                        self.sessions[i].audio_note = "Audio isn't available from the API. Add your Songs folder or drop the .osz to hear the music.".into();
                        self.spawn_analysis(i, downloaded_beatmap_path(md5));
                    }
                }
                (ApiRequest::OsuFile { md5, .. }, payload) => {
                    let msg = match payload {
                        ApiPayload::Error(e) => format!("Download failed: {e}"),
                        _ => "Beatmap file not available online.".into(),
                    };
                    for s in self.sessions.iter_mut().filter(|s| s.replay.beatmap_md5.eq_ignore_ascii_case(md5)) {
                        if s.status == SessionStatus::Downloading {
                            s.status = SessionStatus::NeedBeatmap(msg.clone());
                        }
                    }
                }
                (ApiRequest::User { id, name }, ApiPayload::Json(j)) => {
                    let Some(u) = OnlineUser::from_json(&j) else { continue };
                    if self.settings.fetch_images
                        && let Some(url) = u.avatar_url.clone() {
                            self.api.request(ApiRequest::Image { url, key: format!("avatar-{}", u.id) });
                        }
                    for s in self.sessions.iter_mut() {
                        if (id.is_some() && s.replay.lazer_user_id == *id) || s.replay.player.eq_ignore_ascii_case(name) {
                            s.online_user = Some(u.clone());
                        }
                    }
                }
                (ApiRequest::Image { key, .. }, ApiPayload::Bytes(bytes)) => {
                    let Ok(img) = load_color_image(&bytes, 1200) else { continue };
                    let tex = ctx.load_texture(key.clone(), img, egui::TextureOptions::LINEAR);
                    for s in self.sessions.iter_mut() {
                        if let Some(o) = &s.online_beatmap
                            && *key == format!("cover-{}", o.beatmapset_id) {
                                s.cover = Some(tex.clone());
                            }
                        if let Some(u) = &s.online_user
                            && *key == format!("avatar-{}", u.id) {
                                s.avatar = Some(tex.clone());
                            }
                    }
                }
                (ApiRequest::TestConnection, ApiPayload::Error(e)) => self.api_test = Some(Err(e)),
                (ApiRequest::TestConnection, _) => self.api_test = Some(Ok(())),
                _ => {}
            }
        }
    }

    // ------------------------------------------------------------------------------------------
    // Frame update
    // ------------------------------------------------------------------------------------------

    fn update_playback(&mut self) {
        let (_, end) = self.time_range();
        let rate = self.playback_rate();
        let mut before = self.clock.time;
        let was_playing = self.clock.playing;
        self.clock.tick(rate, end);
        let mut now = self.clock.time;
        // A/B loop: jump back to A on reaching B (also when B is the end of the replay).
        if was_playing
            && let Some((a, b)) = self.ab_loop()
            && now >= b
        {
            self.seek(a);
            self.clock.playing = true;
            (before, now) = (a, a);
        }
        // Audio follows the replay clock.
        let audio_ms = now - self.settings.music_offset_ms;
        self.audio.sync(audio_ms, self.clock.playing, rate);
        self.audio.set_volumes(self.settings.master_volume * self.settings.music_volume, self.settings.master_volume * self.settings.hit_sound_volume);

        // Hit sounds for judgements passing the play head.
        if self.clock.playing && self.settings.hit_sounds && now > before && now - before < 300.0
            && let Some(a) = self.active_session().and_then(|s| s.analysis.clone()) {
                let map = self.active_session().and_then(|s| s.map.clone());
                let from = self.last_hitsound_time.max(before);
                let start = a.sim.events.partition_point(|e| e.time <= from);
                for e in &a.sim.events[start..] {
                    if e.time > now {
                        break;
                    }
                    let play = match e.kind {
                        EventKind::SliderHead { hit } => hit,
                        EventKind::Nested { kind: NestedKind::Repeat, hit } => hit,
                        EventKind::Object(j) => j != Judgement::Miss && map.as_ref().is_some_and(|m| m.objects[e.object].kind != ObjectKind::Spinner),
                        _ => false,
                    };
                    if play {
                        self.audio.play_hit(1.0);
                    }
                }
            }
        self.last_hitsound_time = now;
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        use egui::{Key, Modifiers};
        let mut actions: Vec<KeyAction> = Vec::new();
        ctx.input_mut(|i| {
            let mut c = |m: Modifiers, k: Key, a: KeyAction| {
                if i.consume_key(m, k) {
                    actions.push(a);
                }
            };
            c(Modifiers::NONE, Key::Space, KeyAction::TogglePlay);
            c(Modifiers::SHIFT, Key::ArrowLeft, KeyAction::PrevObject);
            c(Modifiers::SHIFT, Key::ArrowRight, KeyAction::NextObject);
            c(Modifiers::COMMAND, Key::ArrowLeft, KeyAction::Seek(-5000.0));
            c(Modifiers::COMMAND, Key::ArrowRight, KeyAction::Seek(5000.0));
            c(Modifiers::NONE, Key::ArrowLeft, KeyAction::PrevFrame);
            c(Modifiers::NONE, Key::ArrowRight, KeyAction::NextFrame);
            c(Modifiers::NONE, Key::ArrowUp, KeyAction::Seek(1000.0));
            c(Modifiers::NONE, Key::ArrowDown, KeyAction::Seek(-1000.0));
            c(Modifiers::NONE, Key::Comma, KeyAction::PrevMistake);
            c(Modifiers::NONE, Key::Period, KeyAction::NextMistake);
            c(Modifiers::NONE, Key::OpenBracket, KeyAction::Speed(-1));
            c(Modifiers::NONE, Key::CloseBracket, KeyAction::Speed(1));
            c(Modifiers::NONE, Key::Home, KeyAction::Home);
            c(Modifiers::NONE, Key::End, KeyAction::End);
            c(Modifiers::NONE, Key::Num1, KeyAction::Tab(Tab::Main));
            c(Modifiers::NONE, Key::Num2, KeyAction::Tab(Tab::Overview));
            c(Modifiers::NONE, Key::Num3, KeyAction::Tab(Tab::Compare));
            c(Modifiers::NONE, Key::Num4, KeyAction::Tab(Tab::History));
            c(Modifiers::NONE, Key::Num5, KeyAction::Tab(Tab::Settings));
            c(Modifiers::COMMAND, Key::O, KeyAction::Open);
            c(Modifiers::NONE, Key::F1, KeyAction::Help);
            c(Modifiers::NONE, Key::Escape, KeyAction::CloseHelp);
            c(Modifiers::NONE, Key::Z, KeyAction::ResetZoom);
            c(Modifiers::NONE, Key::A, KeyAction::LoopStart);
            c(Modifiers::NONE, Key::B, KeyAction::LoopEnd);
            c(Modifiers::NONE, Key::L, KeyAction::LoopMistake);
        });
        for a in actions {
            self.apply_key_action(a);
        }
    }

    pub fn apply_key_action(&mut self, a: KeyAction) {
        match a {
            KeyAction::TogglePlay => {
                let (_, end) = self.time_range();
                if !self.clock.playing && self.clock.time >= end {
                    let (start, _) = self.time_range();
                    self.seek(start);
                }
                self.clock.playing = !self.clock.playing;
            }
            KeyAction::PrevFrame | KeyAction::NextFrame => {
                self.clock.playing = false;
                if let Some(s) = self.active_session() {
                    let frames = &s.replay.frames;
                    let t = self.clock.time;
                    let idx = frames.partition_point(|f| f.time < t - 0.001);
                    let target = if a == KeyAction::NextFrame {
                        frames.iter().skip(idx).find(|f| f.time > t + 0.001).map(|f| f.time)
                    } else {
                        frames[..idx].last().map(|f| f.time)
                    };
                    if let Some(t) = target {
                        self.seek(t);
                    }
                }
            }
            KeyAction::PrevObject | KeyAction::NextObject => {
                self.clock.playing = false;
                if let Some(m) = self.active_session().and_then(|s| s.map.clone()) {
                    let t = self.clock.time;
                    let target = if a == KeyAction::NextObject {
                        m.objects.iter().find(|o| o.start_time > t + 0.5).map(|o| o.start_time)
                    } else {
                        m.objects.iter().rev().find(|o| o.start_time < t - 0.5).map(|o| o.start_time)
                    };
                    if let Some(t) = target {
                        self.seek(t);
                    }
                }
            }
            KeyAction::PrevMistake | KeyAction::NextMistake => {
                if let Some(an) = self.active_session().and_then(|s| s.analysis.clone()) {
                    let t = self.clock.time;
                    let target = if a == KeyAction::NextMistake {
                        an.mistakes.iter().find(|m| m.time > t + 300.0).map(|m| m.time)
                    } else {
                        an.mistakes.iter().rev().find(|m| m.time < t - 300.0).map(|m| m.time)
                    };
                    if let Some(t) = target {
                        self.clock.playing = false;
                        self.seek(t - 250.0);
                    }
                }
            }
            KeyAction::Seek(d) => self.seek(self.clock.time + d),
            KeyAction::Speed(dir) => {
                const SPEEDS: [f64; 9] = [0.1, 0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0];
                let cur = SPEEDS.iter().position(|&s| (s - self.speed).abs() < 1e-6).unwrap_or(4);
                let next = (cur as i32 + dir).clamp(0, SPEEDS.len() as i32 - 1) as usize;
                self.speed = SPEEDS[next];
            }
            KeyAction::Home => {
                let (s, _) = self.time_range();
                self.seek(s);
            }
            KeyAction::End => {
                let (_, e) = self.time_range();
                self.seek(e);
            }
            KeyAction::Tab(t) => self.tab = t,
            KeyAction::Open => self.open_dialog(),
            KeyAction::Help => self.show_help = !self.show_help,
            KeyAction::CloseHelp => self.show_help = false,
            KeyAction::ResetZoom => self.main_state.reset_view(),
            KeyAction::LoopStart => self.set_loop_point(false, self.clock.time),
            KeyAction::LoopEnd => self.set_loop_point(true, self.clock.time),
            KeyAction::LoopMistake => {
                if self.ab_loop().is_some() {
                    self.clear_loop();
                } else {
                    self.loop_nearest_mistake();
                }
            }
        }
    }

    fn apply_settings_changes(&mut self, ctx: &egui::Context) {
        if self.settings.hue != self.applied_hue || (self.settings.ui_scale - self.applied_scale).abs() > 1e-3 {
            self.palette = Palette::new(self.settings.hue as f32);
            theme::apply_style(ctx, &self.palette, self.settings.ui_scale);
            self.applied_hue = self.settings.hue;
            self.applied_scale = self.settings.ui_scale;
        }
        if self.settings.custom_font_path != self.applied_font {
            self.font_error = theme::install_fonts(ctx, &self.settings.custom_font_path);
            self.applied_font = self.settings.custom_font_path.clone();
        }
        // Debounced save.
        if format!("{:?}", self.settings) != format!("{:?}", self.settings_saved) {
            let at = *self.settings_changed_at.get_or_insert_with(Instant::now);
            if at.elapsed() > Duration::from_millis(600) {
                self.settings.save();
                self.settings_saved = self.settings.clone();
                self.settings_changed_at = None;
            }
        } else {
            self.settings_changed_at = None;
        }
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        egui::Panel::top("toolbar").exact_size(46.0).frame(egui::Frame::new().fill(p.background6).inner_margin(egui::Margin::symmetric(12, 0))).show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.label(RichText::new("osu!").font(theme::bold(20.0)).color(theme::PINK));
                ui.label(RichText::new("replay viewer").font(theme::semibold(16.0)).color(p.content2));
                ui.add_space(18.0);
                for (tab, label) in [(Tab::Main, "main"), (Tab::Overview, "overview"), (Tab::Compare, "compare"), (Tab::History, "history"), (Tab::Settings, "settings")] {
                    let active = self.tab == tab;
                    let text = RichText::new(label).font(if active { theme::bold(15.0) } else { theme::medium(15.0) }).color(if active { p.content1 } else { p.light3 });
                    let resp = ui.add(egui::Label::new(text).sense(egui::Sense::click()));
                    let r = resp.rect;
                    if active {
                        ui.painter().line_segment([egui::pos2(r.left(), r.bottom() + 6.0), egui::pos2(r.right(), r.bottom() + 6.0)], egui::Stroke::new(3.0, p.highlight1));
                    } else if resp.hovered() {
                        ui.painter().line_segment([egui::pos2(r.left(), r.bottom() + 6.0), egui::pos2(r.right(), r.bottom() + 6.0)], egui::Stroke::new(2.0, p.dark1));
                    }
                    if resp.clicked() {
                        self.tab = tab;
                    }
                    ui.add_space(10.0);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("❓").on_hover_text("Keyboard shortcuts (F1)").clicked() {
                        self.show_help = !self.show_help;
                    }
                    if ui.button("Demo").on_hover_text("Load the built-in demo map and replay").clicked() {
                        self.load_demo();
                        self.tab = Tab::Main;
                    }
                    if ui.add(egui::Button::new(RichText::new("📂 Open").color(Color32::WHITE)).fill(p.colour3)).on_hover_text("Open .osr replays, .osu beatmaps or .osz archives (Ctrl+O). You can also drag & drop files.").clicked() {
                        self.open_dialog();
                    }
                    self.session_picker(ui);
                    let status = self.api.stats.status.lock().clone();
                    let (dot, tip) = match status {
                        crate::api::ApiStatus::Ready => (theme::GREEN_LIGHT, "osu! API connected".to_string()),
                        crate::api::ApiStatus::NoCredentials => (p.dark1, "osu! API: no credentials".to_string()),
                        crate::api::ApiStatus::Unknown => (p.light4, "osu! API idle (connects on first lookup)".to_string()),
                        crate::api::ApiStatus::AuthFailed(e) => (theme::RED_LIGHT, format!("osu! API authentication failed: {e}")),
                        crate::api::ApiStatus::Backoff(e) => (theme::YELLOW, format!("osu! API paused: {e}")),
                    };
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
                    ui.painter().circle_filled(rect.center(), 5.0, dot);
                    resp.on_hover_text(tip);
                });
            });
        });
    }

    fn session_picker(&mut self, ui: &mut egui::Ui) {
        if self.sessions.is_empty() {
            return;
        }
        let current = self.active_session().map(|s| truncate(&s.title(), 60)).unwrap_or_default();
        let mut switch_to = None;
        let mut close = None;
        egui::ComboBox::from_id_salt("session-picker").width(360.0).selected_text(current).show_ui(ui, |ui| {
            for (i, s) in self.sessions.iter().enumerate() {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                    ui.painter().circle_filled(r.center(), 4.0, s.colour);
                    if ui.selectable_label(i == self.active, truncate(&s.title(), 70)).clicked() {
                        switch_to = Some(i);
                    }
                    if ui.small_button("✖").on_hover_text("Close replay").clicked() {
                        close = Some(i);
                    }
                });
            }
        });
        if let Some(i) = switch_to {
            self.set_active(i);
        }
        if let Some(i) = close {
            self.close_session(i);
        }
    }

    fn draw_toasts(&mut self, ctx: &egui::Context) {
        self.toasts.retain(|t| t.until > Instant::now());
        if self.toasts.is_empty() {
            return;
        }
        let p = self.palette;
        egui::Area::new(egui::Id::unique("toasts")).anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -16.0)).show(ctx, |ui| {
            for t in &self.toasts {
                egui::Frame::new().fill(p.background3).corner_radius(8).inner_margin(egui::Margin::symmetric(12, 8)).stroke(egui::Stroke::new(2.0, t.colour)).show(ui, |ui| {
                    ui.set_max_width(420.0);
                    ui.label(RichText::new(&t.text).color(p.content1));
                });
                ui.add_space(6.0);
            }
        });
        ctx.request_repaint_after(Duration::from_millis(250));
    }

    fn draw_help(&mut self, ctx: &egui::Context) {
        if !self.show_help {
            return;
        }
        let p = self.palette;
        let mut open = true;
        egui::Window::new("Keyboard shortcuts").open(&mut open).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO).show(ctx, |ui| {
            egui::Grid::new("help-grid").num_columns(2).spacing([24.0, 6.0]).show(ui, |ui| {
                for (k, v) in SHORTCUTS {
                    ui.label(RichText::new(*k).font(theme::bold(13.0)).color(p.highlight1));
                    ui.label(*v);
                    ui.end_row();
                }
            });
        });
        if !open {
            self.show_help = false;
        }
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        if !dropped.is_empty() {
            self.open_paths(dropped);
        }
    }
}

pub const SHORTCUTS: &[(&str, &str)] = &[
    ("Space", "Play / pause"),
    ("← / →", "Previous / next replay frame"),
    ("Shift + ← / →", "Previous / next hit object"),
    ("Ctrl + ← / →", "Seek −5s / +5s"),
    ("↑ / ↓", "Seek +1s / −1s"),
    (", / .", "Previous / next mistake"),
    ("[ / ]", "Slower / faster playback"),
    ("Home / End", "Jump to start / end"),
    ("A / B", "Set loop start / end"),
    ("L", "Loop the nearest mistake (again: stop looping)"),
    ("Scroll on playfield", "Zoom in/out (drag to pan)"),
    ("Z", "Reset playfield zoom"),
    ("1 – 5", "Switch tabs"),
    ("Ctrl + O", "Open files"),
    ("F1", "Show this help"),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum KeyAction {
    TogglePlay,
    PrevFrame,
    NextFrame,
    PrevObject,
    NextObject,
    PrevMistake,
    NextMistake,
    Seek(f64),
    Speed(i32),
    Home,
    End,
    Tab(Tab),
    Open,
    Help,
    CloseHelp,
    ResetZoom,
    LoopStart,
    LoopEnd,
    LoopMistake,
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.handle_jobs(&ctx);
        self.handle_api(&ctx);
        self.update_history();
        self.handle_dropped_files(&ctx);
        self.handle_keys(&ctx);
        self.update_playback();
        self.apply_settings_changes(&ctx);

        self.top_bar(ui);
        let p = self.palette;
        egui::CentralPanel::no_frame().frame(egui::Frame::new().fill(p.background5)).show(ui, |ui| match self.tab {
            Tab::Main => super::main_tab::show(self, ui),
            Tab::Overview => super::overview::show(self, ui),
            Tab::Compare => super::compare::show(self, ui),
            Tab::History => super::history_tab::show(self, ui),
            Tab::Settings => super::settings_ui::show(self, ui),
        });
        self.draw_toasts(&ctx);
        self.draw_help(&ctx);
        self.debug_screenshot(&ctx);

        let any_loading = self.sessions.iter().any(|s| !matches!(s.status, SessionStatus::Ready | SessionStatus::NeedBeatmap(_) | SessionStatus::Unsupported(_) | SessionStatus::Failed(_)));
        if self.clock.playing {
            ctx.request_repaint();
        } else if any_loading || self.library.progress.running.load(std::sync::atomic::Ordering::Relaxed) || !self.api_idle() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn on_exit(&mut self) {
        self.settings.save();
        self.library.save();
    }
}

impl App {
    /// Developer hook: `ORV_SCREENSHOT=out.png [ORV_TAB=overview] [ORV_TIME=ms] [ORV_SECTION=n]` renders,
    /// saves a screenshot of the window and exits. Used to check layouts without manual clicking.
    fn debug_screenshot(&mut self, ctx: &egui::Context) {
        let Ok(path) = std::env::var("ORV_SCREENSHOT") else { return };
        self.debug_frames += 1;
        if self.debug_frames == 2 {
            self.tab = match std::env::var("ORV_TAB").unwrap_or_default().as_str() {
                "overview" => Tab::Overview,
                "compare" => Tab::Compare,
                "settings" => Tab::Settings,
                "history" => Tab::History,
                _ => Tab::Main,
            };
            if let Ok(t) = std::env::var("ORV_TIME").unwrap_or_default().parse::<f64>() {
                self.seek(t);
            }
            if let Ok(sec) = std::env::var("ORV_SECTION").unwrap_or_default().parse::<usize>() {
                self.settings_section = sec;
            }
            if let Ok(i) = std::env::var("ORV_ACTIVE").unwrap_or_default().parse::<usize>() {
                let t = self.clock.time;
                self.set_active(i);
                self.seek(t);
            }
            self.debug_scroll = std::env::var("ORV_SCROLL").ok().and_then(|v| v.parse().ok());
        }
        if self.debug_frames == 30 {
            // Applied once loading has finished (set_active resets the view).
            if let Ok(z) = std::env::var("ORV_ZOOM").unwrap_or_default().parse::<f32>() {
                self.main_state.zoom = z;
            }
            if let Some((x, y)) = std::env::var("ORV_PAN").ok().and_then(|v| v.split_once(',').map(|(a, b)| (a.parse().ok(), b.parse().ok()))) {
                if let (Some(x), Some(y)) = (x, y) {
                    self.main_state.pan = egui::vec2(x, y);
                }
            }
            if let Some((a, b)) = std::env::var("ORV_LOOP").ok().and_then(|v| v.split_once(',').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))) {
                self.loop_a = Some(a);
                self.loop_b = Some(b);
            }
            if std::env::var("ORV_GHOSTS").is_ok() {
                for (i, s) in self.sessions.iter_mut().enumerate() {
                    s.ghost = i != self.active;
                }
            }
            if let Ok(t) = std::env::var("ORV_TIME").unwrap_or_default().parse::<f64>() {
                self.seek(t);
            }
        }
        let settled = self.sessions.iter().all(|s| matches!(s.status, SessionStatus::Ready | SessionStatus::NeedBeatmap(_) | SessionStatus::Unsupported(_) | SessionStatus::Failed(_)));
        if self.debug_frames >= 40 && (settled || self.debug_frames >= 400) && !self.debug_requested {
            self.debug_requested = true;
            let done = self.debug_done.clone();
            let ppp = ctx.pixels_per_point();
            log::info!("screenshot: pixels_per_point={ppp} screen={:?}", ctx.content_rect());
            // ORV_CROP=x,y,w,h in UI points; ORV_WIDTH=output width in pixels.
            let crop: Option<Vec<f32>> = std::env::var("ORV_CROP").ok().map(|v| v.split(',').filter_map(|x| x.trim().parse().ok()).collect()).filter(|v: &Vec<f32>| v.len() == 4);
            let out_width: Option<u32> = std::env::var("ORV_WIDTH").ok().and_then(|v| v.parse().ok());
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img: Arc<egui::ColorImage>| {
                let [w, h] = img.size;
                let bytes: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
                if let Some(mut buf) = image::RgbaImage::from_raw(w as u32, h as u32, bytes) {
                    if let Some(c) = &crop {
                        let x = ((c[0] * ppp) as u32).min(w as u32 - 1);
                        let y = ((c[1] * ppp) as u32).min(h as u32 - 1);
                        let cw = ((c[2] * ppp) as u32).min(w as u32 - x);
                        let ch = ((c[3] * ppp) as u32).min(h as u32 - y);
                        buf = image::imageops::crop_imm(&buf, x, y, cw, ch).to_image();
                    }
                    if let Some(ow) = out_width.filter(|&ow| ow < buf.width()) {
                        let oh = (buf.height() as f64 * ow as f64 / buf.width() as f64).round() as u32;
                        buf = image::imageops::resize(&buf, ow, oh, image::imageops::FilterType::Lanczos3);
                    }
                    let _ = buf.save(&path);
                }
                done.store(true, std::sync::atomic::Ordering::SeqCst);
            })));
        }
        if self.debug_done.load(std::sync::atomic::Ordering::SeqCst) || self.debug_frames > 900 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint();
    }

    fn api_idle(&self) -> bool {
        !self.sessions.iter().any(|s| matches!(s.status, SessionStatus::LookingUpOnline | SessionStatus::Downloading))
    }
}

pub fn load_color_image(bytes: &[u8], max_dim: u32) -> anyhow::Result<egui::ColorImage> {
    let img = image::load_from_memory(bytes)?;
    let img = if img.width() > max_dim || img.height() > max_dim { img.thumbnail(max_dim, max_dim) } else { img };
    let rgba = img.to_rgba8();
    Ok(egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw()))
}

fn ext_of(p: &Path) -> String {
    p.extension().and_then(|e| e.to_str()).unwrap_or_default().to_lowercase()
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()
}

pub fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { format!("{}…", s.chars().take(n - 1).collect::<String>()) }
}

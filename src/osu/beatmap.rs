//! `.osu` beatmap parsing and conversion into a playable osu!standard object list.
//!
//! References in ppy/osu: `LegacyBeatmapDecoder`, `ConvertHitObjectParser`, `OsuHitObject`, `Slider`,
//! `SliderEventGenerator`, `Spinner`, `OsuBeatmapProcessor` (stacking), `OsuHitWindows`.

use super::curve::{ControlPoint, CurveType, SliderPath};
use super::mods::ModSet;
use super::vec2::Vec2;
use anyhow::{Context, Result, bail};
use md5::{Digest, Md5};
use std::path::{Path, PathBuf};

/// Applied to hit objects/timing in beatmaps older than format v5 (see LegacyBeatmapDecoder).
pub const EARLY_VERSION_TIMING_OFFSET: f64 = 24.0;
pub const PLAYFIELD_WIDTH: f32 = 512.0;
pub const PLAYFIELD_HEIGHT: f32 = 384.0;
pub const MISS_WINDOW: f64 = 400.0;

pub const DEFAULT_COMBO_COLOURS: [[u8; 3]; 4] = [[255, 192, 0], [0, 202, 0], [18, 124, 255], [242, 24, 57]];

#[derive(Clone, Debug, Default)]
pub struct Metadata {
    pub title: String,
    pub title_unicode: String,
    pub artist: String,
    pub artist_unicode: String,
    pub creator: String,
    pub version: String,
    pub source: String,
    pub tags: String,
    pub beatmap_id: i64,
    pub beatmapset_id: i64,
}

#[derive(Clone, Copy, Debug)]
pub struct Difficulty {
    pub hp: f32,
    pub cs: f32,
    pub od: f32,
    pub ar: f32,
    pub slider_multiplier: f64,
    pub slider_tick_rate: f64,
}

impl Default for Difficulty {
    fn default() -> Self {
        Self { hp: 5.0, cs: 5.0, od: 5.0, ar: 5.0, slider_multiplier: 1.4, slider_tick_rate: 1.0 }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TimingPoint {
    pub time: f64,
    pub beat_length: f64,
    pub meter: u32,
    pub uninherited: bool,
    pub kiai: bool,
    pub volume: u32,
}

#[derive(Clone, Debug)]
pub enum RawKind {
    Circle,
    Slider { control_points: Vec<ControlPoint>, slides: u32, length: Option<f64> },
    Spinner { end_time: f64 },
    Hold { end_time: f64 },
}

#[derive(Clone, Debug)]
pub struct RawHitObject {
    pub pos: Vec2,
    pub time: f64,
    pub kind: RawKind,
    pub new_combo: bool,
    pub combo_skip: u32,
    pub hitsound: u8,
}

#[derive(Clone, Debug, Default)]
pub struct Beatmap {
    pub format_version: i32,
    pub audio_filename: String,
    pub audio_lead_in: f64,
    pub preview_time: f64,
    pub stack_leniency: f32,
    pub mode: u8,
    pub metadata: Metadata,
    pub difficulty: Difficulty,
    pub background: Option<String>,
    pub breaks: Vec<(f64, f64)>,
    pub timing_points: Vec<TimingPoint>,
    pub combo_colours: Vec<[u8; 3]>,
    pub hit_objects: Vec<RawHitObject>,
    pub md5: String,
    /// Folder the beatmap was loaded from (used to find audio/background).
    pub folder: Option<PathBuf>,
    /// For beatmaps in the osu!lazer store: the set's files (`lazer::normalise`d name → path).
    pub files: Option<std::collections::HashMap<String, PathBuf>>,
}

impl Beatmap {
    pub fn load(path: &Path) -> Result<Self> {
        let data = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        let mut b = Self::parse(&data)?;
        b.folder = path.parent().map(Path::to_path_buf);
        Ok(b)
    }

    pub fn md5_of(data: &[u8]) -> String {
        let mut h = Md5::new();
        h.update(data);
        h.finalize().iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn parse(data: &[u8]) -> Result<Self> {
        let text = String::from_utf8_lossy(data);
        let text = text.trim_start_matches('\u{feff}');
        let mut b = Beatmap { stack_leniency: 0.7, md5: Self::md5_of(data), ..Default::default() };
        let mut section = String::new();
        let mut ar_set = false;
        let mut lines = text.lines().map(str::trim_end).filter(|l| !l.trim().is_empty());
        let first = lines.next().unwrap_or_default();
        if let Some(v) = first.trim().strip_prefix("osu file format v") {
            b.format_version = v.trim().parse().unwrap_or(14);
        } else {
            bail!("not an .osu file (missing 'osu file format' header)");
        }
        let offset = if b.format_version < 5 { EARLY_VERSION_TIMING_OFFSET } else { 0.0 };

        for line in lines {
            let trimmed = line.trim();
            if trimmed.starts_with("//") {
                continue;
            }
            if trimmed.starts_with('[') && trimmed.ends_with(']') {
                section = trimmed[1..trimmed.len() - 1].to_string();
                continue;
            }
            match section.as_str() {
                "General" | "Metadata" | "Difficulty" | "Colours" | "Editor" => {
                    let Some((key, value)) = line.split_once(':') else { continue };
                    let (key, value) = (key.trim(), value.trim());
                    let num = || value.parse::<f64>().unwrap_or(0.0);
                    match (section.as_str(), key) {
                        ("General", "AudioFilename") => b.audio_filename = value.to_string(),
                        ("General", "AudioLeadIn") => b.audio_lead_in = num(),
                        ("General", "PreviewTime") => b.preview_time = num() + offset,
                        ("General", "StackLeniency") => b.stack_leniency = num() as f32,
                        ("General", "Mode") => b.mode = num() as u8,
                        ("Metadata", "Title") => b.metadata.title = value.to_string(),
                        ("Metadata", "TitleUnicode") => b.metadata.title_unicode = value.to_string(),
                        ("Metadata", "Artist") => b.metadata.artist = value.to_string(),
                        ("Metadata", "ArtistUnicode") => b.metadata.artist_unicode = value.to_string(),
                        ("Metadata", "Creator") => b.metadata.creator = value.to_string(),
                        ("Metadata", "Version") => b.metadata.version = value.to_string(),
                        ("Metadata", "Source") => b.metadata.source = value.to_string(),
                        ("Metadata", "Tags") => b.metadata.tags = value.to_string(),
                        ("Metadata", "BeatmapID") => b.metadata.beatmap_id = num() as i64,
                        ("Metadata", "BeatmapSetID") => b.metadata.beatmapset_id = num() as i64,
                        ("Difficulty", "HPDrainRate") => b.difficulty.hp = num() as f32,
                        ("Difficulty", "CircleSize") => b.difficulty.cs = num() as f32,
                        ("Difficulty", "OverallDifficulty") => {
                            b.difficulty.od = num() as f32;
                            if !ar_set {
                                b.difficulty.ar = b.difficulty.od;
                            }
                        }
                        ("Difficulty", "ApproachRate") => {
                            b.difficulty.ar = num() as f32;
                            ar_set = true;
                        }
                        ("Difficulty", "SliderMultiplier") => b.difficulty.slider_multiplier = num().clamp(0.4, 3.6),
                        ("Difficulty", "SliderTickRate") => b.difficulty.slider_tick_rate = num().clamp(0.5, 8.0),
                        ("Colours", k) if k.starts_with("Combo") => {
                            let c: Vec<u8> = value.split(',').filter_map(|v| v.trim().parse::<f32>().ok()).map(|v| v as u8).collect();
                            if c.len() >= 3 {
                                b.combo_colours.push([c[0], c[1], c[2]]);
                            }
                        }
                        _ => {}
                    }
                }
                "Events" => {
                    let parts: Vec<&str> = line.split(',').map(str::trim).collect();
                    match parts.first().copied() {
                        Some("0") if parts.len() >= 3 => b.background = Some(parts[2].trim_matches('"').to_string()),
                        Some("2") | Some("Break") if parts.len() >= 3 => {
                            if let (Ok(s), Ok(e)) = (parts[1].parse::<f64>(), parts[2].parse::<f64>()) {
                                b.breaks.push((s + offset, e + offset));
                            }
                        }
                        _ => {}
                    }
                }
                "TimingPoints" => {
                    if let Some(tp) = parse_timing_point(line, offset) {
                        b.timing_points.push(tp);
                    }
                }
                "HitObjects" => {
                    if let Some(h) = parse_hit_object(line, offset) {
                        b.hit_objects.push(h);
                    }
                }
                _ => {}
            }
        }
        // Stable sort keeps file order for equal times.
        b.timing_points.sort_by(|a, c| a.time.total_cmp(&c.time));
        b.hit_objects.sort_by(|a, c| a.time.total_cmp(&c.time));
        Ok(b)
    }

    pub fn display_title(&self) -> String {
        format!("{} - {} [{}]", self.metadata.artist, self.metadata.title, self.metadata.version)
    }

    /// Uninherited timing point active at `time`.
    pub fn timing_point_at(&self, time: f64) -> Option<&TimingPoint> {
        let mut found = None;
        for tp in self.timing_points.iter().filter(|t| t.uninherited) {
            if tp.time <= time || found.is_none() {
                found = Some(tp);
            } else {
                break;
            }
        }
        found
    }

    /// Slider velocity multiplier at `time` (inherited points), clamped like osu! does.
    pub fn slider_velocity_at(&self, time: f64) -> f64 {
        let mut sv = 1.0;
        let mut i = 0;
        let tps = &self.timing_points;
        while i < tps.len() && tps[i].time <= time {
            // Group points sharing a timestamp: an inherited point in the group wins.
            let t = tps[i].time;
            let mut group_sv = None;
            let mut has_uninherited = false;
            while i < tps.len() && tps[i].time == t {
                if tps[i].uninherited {
                    has_uninherited = true;
                } else if tps[i].beat_length < 0.0 {
                    group_sv = Some((100.0 / -tps[i].beat_length).clamp(0.1, 10.0));
                } else {
                    group_sv = Some(1.0);
                }
                i += 1;
            }
            if let Some(v) = group_sv {
                sv = v;
            } else if has_uninherited {
                sv = 1.0;
            }
        }
        sv
    }

    /// Whether sliders starting at `time` get ticks (lazer's `GenerateTicks`: false under a NaN inherited point).
    pub fn generate_ticks_at(&self, time: f64) -> bool {
        let mut generate = true;
        let mut i = 0;
        let tps = &self.timing_points;
        while i < tps.len() && tps[i].time <= time {
            let t = tps[i].time;
            let mut group = None;
            let mut has_uninherited = false;
            while i < tps.len() && tps[i].time == t {
                if tps[i].uninherited {
                    has_uninherited = true;
                } else {
                    group = Some(!tps[i].beat_length.is_nan());
                }
                i += 1;
            }
            if let Some(g) = group {
                generate = g;
            } else if has_uninherited {
                generate = true;
            }
        }
        generate
    }

    pub fn kiai_sections(&self) -> Vec<(f64, f64)> {
        let mut out = Vec::new();
        let mut start: Option<f64> = None;
        for tp in &self.timing_points {
            match (tp.kiai, start) {
                (true, None) => start = Some(tp.time),
                (false, Some(s)) => {
                    out.push((s, tp.time));
                    start = None;
                }
                _ => {}
            }
        }
        if let (Some(s), Some(last)) = (start, self.hit_objects.last()) {
            out.push((s, last.time.max(s) + 1000.0));
        }
        out
    }

    pub fn audio_path(&self) -> Option<PathBuf> {
        if self.audio_filename.is_empty() {
            return None;
        }
        self.resolve(&self.audio_filename)
    }

    pub fn background_path(&self) -> Option<PathBuf> {
        self.resolve(self.background.as_ref()?)
    }

    /// A file the beatmap refers to: from the lazer set's file list, or next to the `.osu`.
    fn resolve(&self, name: &str) -> Option<PathBuf> {
        if let Some(files) = &self.files {
            return files.get(&crate::lazer::normalise(name)).filter(|p| p.is_file()).cloned();
        }
        find_case_insensitive(self.folder.as_ref()?, name)
    }
}

/// osu! filenames are case-insensitive on Windows; resolve them on case-sensitive filesystems.
pub fn find_case_insensitive(folder: &Path, name: &str) -> Option<PathBuf> {
    let direct = folder.join(name);
    if direct.exists() {
        return Some(direct);
    }
    let lower = name.replace('\\', "/").to_lowercase();
    let mut current = folder.to_path_buf();
    for comp in lower.split('/') {
        let entry = std::fs::read_dir(&current).ok()?.flatten().find(|e| e.file_name().to_string_lossy().to_lowercase() == comp)?;
        current = entry.path();
    }
    Some(current)
}

fn parse_timing_point(line: &str, offset: f64) -> Option<TimingPoint> {
    let p: Vec<&str> = line.split(',').map(str::trim).collect();
    if p.len() < 2 {
        return None;
    }
    let time = p[0].parse::<f64>().ok()? + offset;
    let beat_length = p[1].parse::<f64>().ok()?;
    let meter = p.get(2).and_then(|v| v.parse::<u32>().ok()).filter(|&m| m > 0).unwrap_or(4);
    let volume = p.get(5).and_then(|v| v.parse::<u32>().ok()).unwrap_or(100);
    let uninherited = p.get(6).map(|v| v.starts_with('1')).unwrap_or(true);
    let effects = p.get(7).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    // An inherited NaN point is kept: lazer reads it as SV 1 that disables slider ticks.
    if beat_length.is_nan() && uninherited {
        return None;
    }
    let beat_length = if uninherited { beat_length.clamp(6.0, 60000.0) } else { beat_length };
    Some(TimingPoint { time, beat_length, meter, uninherited, kiai: effects & 1 != 0, volume })
}

fn parse_hit_object(line: &str, offset: f64) -> Option<RawHitObject> {
    let p: Vec<&str> = line.split(',').map(str::trim).collect();
    if p.len() < 4 {
        return None;
    }
    let x = p[0].parse::<f32>().ok()?;
    let y = p[1].parse::<f32>().ok()?;
    let time = p[2].parse::<f64>().ok()?.floor() + offset;
    let ty = p[3].parse::<i64>().ok()? as u32;
    let hitsound = p.get(4).and_then(|v| v.parse::<i64>().ok()).unwrap_or(0) as u8;
    let pos = Vec2::new(x.floor(), y.floor());
    let new_combo = ty & 4 != 0;
    let combo_skip = (ty >> 4) & 7;
    let kind = if ty & 1 != 0 {
        RawKind::Circle
    } else if ty & 2 != 0 {
        let curve = p.get(5)?;
        let slides = p.get(6).and_then(|v| v.parse::<f64>().ok()).unwrap_or(1.0).max(1.0) as u32;
        let length = p.get(7).and_then(|v| v.parse::<f64>().ok()).filter(|l| *l > 0.0);
        RawKind::Slider { control_points: parse_curve(curve, pos), slides: slides.min(9000), length }
    } else if ty & 8 != 0 {
        let end = p.get(5).and_then(|v| v.parse::<f64>().ok()).unwrap_or(time - offset) + offset;
        RawKind::Spinner { end_time: end.max(time) }
    } else if ty & 128 != 0 {
        let end = p.get(5).and_then(|v| v.split(':').next()).and_then(|v| v.parse::<f64>().ok()).unwrap_or(time - offset) + offset;
        RawKind::Hold { end_time: end.max(time) }
    } else {
        return None;
    };
    Some(RawHitObject { pos, time, kind, new_combo, combo_skip, hitsound })
}

/// Parses a curve string (legacy `B|x:y|x:y` or lazer `B|P|x:y|...`) into control points relative to `head`.
fn parse_curve(s: &str, head: Vec2) -> Vec<ControlPoint> {
    let tokens: Vec<&str> = s.split('|').collect();
    let mut points: Vec<ControlPoint> = vec![ControlPoint { pos: Vec2::ZERO, kind: None }];
    let mut first_type: Option<CurveType> = None;
    let mut pending: Option<CurveType> = None;
    let mut current_type = CurveType::Bezier;
    let mut implicit_split = false;
    let point_tokens: Vec<(usize, &str)> = tokens.iter().enumerate().filter(|(_, t)| t.contains(':')).map(|(i, t)| (i, *t)).collect();
    let last_point_token = point_tokens.last().map(|(i, _)| *i);

    for (i, token) in tokens.iter().enumerate() {
        if token.is_empty() {
            continue;
        }
        if let Some(kind) = CurveType::from_token(token).filter(|_| !token.contains(':')) {
            if first_type.is_none() && points.len() == 1 {
                first_type = Some(kind);
                current_type = kind;
            } else {
                pending = Some(kind);
            }
            continue;
        }
        let Some((xs, ys)) = token.split_once(':') else { continue };
        let (Ok(x), Ok(y)) = (xs.parse::<f32>(), ys.parse::<f32>()) else { continue };
        let pos = Vec2::new(x, y) - head;
        if let Some(kind) = pending.take() {
            // Explicit (lazer) segment start.
            current_type = kind;
            if points.last().map(|p| p.pos) == Some(pos) {
                points.last_mut().unwrap().kind = Some(kind);
            } else {
                points.push(ControlPoint { pos, kind: Some(kind) });
            }
            continue;
        }
        let is_last = Some(i) == last_point_token;
        // The last point of a segment (followed by an explicit type) can't start an implicit segment.
        let before_explicit = tokens.get(i + 1).is_some_and(|t| !t.contains(':') && CurveType::from_token(t).is_some());
        let duplicate = points.last().map(|p| p.pos) == Some(pos);
        if duplicate && !is_last && !before_explicit {
            // Implicit segment (legacy "red anchor"). Legacy catmull doesn't support segments.
            if current_type != CurveType::Catmull || points.len() == 1 {
                let last = points.last_mut().unwrap();
                if last.kind.is_none() {
                    last.kind = Some(current_type);
                    if points.len() > 1 {
                        implicit_split = true;
                    }
                }
                continue;
            }
        }
        points.push(ControlPoint { pos, kind: None });
    }
    let kind = first_type.unwrap_or(CurveType::Bezier);
    points[0].kind = Some(kind);
    // Legacy perfect curves with implicit segments are treated as bezier (matches stable).
    if kind == CurveType::Perfect && implicit_split {
        for p in points.iter_mut() {
            if p.kind == Some(CurveType::Perfect) {
                p.kind = Some(CurveType::Bezier);
            }
        }
    }
    // Legacy perfect curves need exactly 3 points; otherwise they are treated as bezier.
    if kind == CurveType::Perfect && points.len() != 3 && points.iter().skip(1).all(|p| p.kind.is_none()) {
        points[0].kind = Some(CurveType::Bezier);
    }
    points
}

// ---------------------------------------------------------------------------------------------
// Playable conversion
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectKind {
    Circle,
    Slider,
    Spinner,
}

impl ObjectKind {
    pub fn name(self) -> &'static str {
        match self {
            ObjectKind::Circle => "Circle",
            ObjectKind::Slider => "Slider",
            ObjectKind::Spinner => "Spinner",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NestedKind {
    Tick,
    Repeat,
    /// The judged slider end (36ms before the visual end).
    LegacyLastTick,
}

#[derive(Clone, Copy, Debug)]
pub struct NestedEvent {
    pub time: f64,
    pub progress: f64,
    pub kind: NestedKind,
    pub span: u32,
}

#[derive(Clone, Debug)]
pub struct SliderData {
    pub path: SliderPath,
    pub span_count: u32,
    pub span_duration: f64,
    pub velocity: f64,
    pub nested: Vec<NestedEvent>,
}

impl SliderData {
    /// Path progress (0..1) of the slider ball at `time` given slider start time.
    pub fn progress_at(&self, start: f64, time: f64) -> f64 {
        if self.span_duration <= 0.0 {
            return 0.0;
        }
        let t = ((time - start) / (self.span_duration * self.span_count as f64)).clamp(0.0, 1.0);
        let p = t * self.span_count as f64;
        let span = (p.floor() as u32).min(self.span_count - 1);
        let frac = p - span as f64;
        if span % 2 == 1 { 1.0 - frac } else { frac }
    }
}

#[derive(Clone, Debug)]
pub struct HitObject {
    pub index: usize,
    pub kind: ObjectKind,
    pub start_time: f64,
    pub end_time: f64,
    /// Unstacked position (after HR flip).
    pub base_pos: Vec2,
    pub base_end_pos: Vec2,
    pub stack_height: i32,
    /// Stacked head position.
    pub pos: Vec2,
    pub end_pos: Vec2,
    pub new_combo: bool,
    pub combo_number: u32,
    pub colour_index: usize,
    pub slider: Option<SliderData>,
    pub spins_required: u32,
}

impl HitObject {
    pub fn stack_offset(&self, scale: f32) -> Vec2 {
        if self.kind == ObjectKind::Spinner {
            return Vec2::ZERO;
        }
        let o = self.stack_height as f32 * scale * -6.4;
        Vec2::new(o, o)
    }

    /// Stacked slider-ball position at `time` (head position for circles).
    pub fn position_at(&self, time: f64) -> Vec2 {
        match &self.slider {
            Some(s) => self.pos + s.path.position_at(s.progress_at(self.start_time, time)),
            None => self.pos,
        }
    }

    pub fn duration(&self) -> f64 {
        self.end_time - self.start_time
    }
}

/// Difficulty values after mods, plus derived gameplay quantities.
#[derive(Clone, Copy, Debug)]
pub struct AppliedDifficulty {
    pub cs: f32,
    pub ar: f32,
    pub od: f32,
    pub hp: f32,
    pub scale: f32,
    pub radius: f32,
    pub preempt: f64,
    pub fade_in: f64,
    /// 300 / 100 / 50 hit windows (± ms).
    pub window_300: f64,
    pub window_100: f64,
    pub window_50: f64,
    pub rate: f64,
}

impl AppliedDifficulty {
    /// AR as perceived in real time (accounting for the rate of DT/HT).
    pub fn effective_ar(&self) -> f64 {
        let preempt = self.preempt / self.rate;
        if preempt > 1200.0 { 5.0 - (preempt - 1200.0) / 120.0 } else { 5.0 + (1200.0 - preempt) / 150.0 }
    }

    pub fn effective_od(&self) -> f64 {
        let w = (self.window_300 + 0.5) / self.rate;
        (80.0 - w) / 6.0
    }
}

pub fn difficulty_range(d: f64, min: f64, mid: f64, max: f64) -> f64 {
    if d > 5.0 {
        mid + (max - mid) * (d - 5.0) / 5.0
    } else if d < 5.0 {
        mid + (mid - min) * (d - 5.0) / 5.0
    } else {
        mid
    }
}

pub fn apply_difficulty(base: &Difficulty, mods: &ModSet) -> AppliedDifficulty {
    let (mut cs, mut ar, mut od, mut hp) = (base.cs, base.ar, base.od, base.hp);
    if let Some(da) = &mods.difficulty_adjust {
        cs = da.circle_size.unwrap_or(cs);
        ar = da.approach_rate.unwrap_or(ar);
        od = da.overall_difficulty.unwrap_or(od);
        hp = da.drain_rate.unwrap_or(hp);
    }
    if mods.hard_rock {
        cs = (cs * 1.3).min(10.0);
        ar = (ar * 1.4).min(10.0);
        od = (od * 1.4).min(10.0);
        hp = (hp * 1.4).min(10.0);
    }
    if mods.easy {
        cs *= 0.5;
        ar *= 0.5;
        od *= 0.5;
        hp *= 0.5;
    }
    let scale = ((1.0 - 0.7 * (cs as f64 - 5.0) / 5.0) / 2.0 * 1.00041) as f32;
    let preempt = difficulty_range(ar as f64, 1800.0, 1200.0, 450.0).trunc();
    let w = |min, mid, max| difficulty_range(od as f64, min, mid, max).floor() - 0.5;
    AppliedDifficulty {
        cs,
        ar,
        od,
        hp,
        scale,
        radius: 64.0 * scale,
        preempt,
        fade_in: 400.0 * (preempt / 450.0).min(1.0),
        window_300: w(80.0, 50.0, 20.0),
        window_100: w(140.0, 100.0, 60.0),
        window_50: w(200.0, 150.0, 100.0),
        rate: mods.rate,
    }
}

/// A beatmap converted for gameplay with a particular mod combination.
#[derive(Clone, Debug)]
pub struct PlayableBeatmap {
    pub objects: Vec<HitObject>,
    pub difficulty: AppliedDifficulty,
    pub combo_colours: Vec<[u8; 3]>,
    pub max_combo: u32,
}

impl PlayableBeatmap {
    pub fn new(beatmap: &Beatmap, mods: &ModSet) -> Self {
        let diff = apply_difficulty(&beatmap.difficulty, mods);
        let flip = |v: Vec2| if mods.hard_rock { Vec2::new(v.x, PLAYFIELD_HEIGHT - v.y) } else { v };
        let mut objects = Vec::with_capacity(beatmap.hit_objects.len());
        let mut combo_number = 0u32;
        let mut colour_index = 0usize;
        let mut last_was_spinner = true;
        let mut max_combo = 0u32;
        let colours = if beatmap.combo_colours.is_empty() { DEFAULT_COMBO_COLOURS.to_vec() } else { beatmap.combo_colours.clone() };

        for raw in &beatmap.hit_objects {
            let base_pos = flip(raw.pos);
            let is_spinner = matches!(raw.kind, RawKind::Spinner { .. } | RawKind::Hold { .. });
            let mut new_combo = raw.new_combo || last_was_spinner;
            if is_spinner {
                new_combo = raw.new_combo;
            }
            if new_combo && !is_spinner {
                if !objects.is_empty() {
                    colour_index = (colour_index + 1 + raw.combo_skip as usize) % colours.len().max(1);
                }
                combo_number = 0;
            }
            if !is_spinner {
                combo_number += 1;
            }
            last_was_spinner = is_spinner;

            let mut obj = HitObject {
                index: objects.len(),
                kind: ObjectKind::Circle,
                start_time: raw.time,
                end_time: raw.time,
                base_pos,
                base_end_pos: base_pos,
                stack_height: 0,
                pos: base_pos,
                end_pos: base_pos,
                new_combo,
                combo_number: if is_spinner { 0 } else { combo_number },
                colour_index,
                slider: None,
                spins_required: 0,
            };
            match &raw.kind {
                RawKind::Circle => max_combo += 1,
                RawKind::Slider { control_points, slides, length } => {
                    let cps: Vec<ControlPoint> = control_points
                        .iter()
                        .map(|c| ControlPoint { pos: if mods.hard_rock { Vec2::new(c.pos.x, -c.pos.y) } else { c.pos }, kind: c.kind })
                        .collect();
                    let path = SliderPath::new(&cps, *length);
                    let sv = beatmap.slider_velocity_at(raw.time);
                    let tp_beat = beatmap.timing_point_at(raw.time).map(|t| t.beat_length).unwrap_or(500.0);
                    let sv_beat_length = -100.0 / sv;
                    let bpm_multiplier = ((-sv_beat_length) as f32).clamp(10.0, 1000.0) as f64 / 100.0;
                    let velocity = 100.0 * beatmap.difficulty.slider_multiplier / (tp_beat * bpm_multiplier);
                    let scoring_distance = velocity * tp_beat;
                    let tick_multiplier = if beatmap.format_version < 8 { 1.0 / sv } else { 1.0 };
                    let tick_distance = if beatmap.generate_ticks_at(raw.time) { scoring_distance / beatmap.difficulty.slider_tick_rate * tick_multiplier } else { f64::INFINITY };
                    let span_count = (*slides).max(1);
                    let span_duration = if velocity > 0.0 { path.distance / velocity } else { 0.0 };
                    let nested = generate_slider_events(raw.time, span_duration, velocity, tick_distance, path.distance, span_count);
                    obj.kind = ObjectKind::Slider;
                    obj.end_time = raw.time + span_duration * span_count as f64;
                    let end_progress = if span_count % 2 == 1 { 1.0 } else { 0.0 };
                    obj.base_end_pos = base_pos + path.position_at(end_progress);
                    max_combo += 1 + nested.iter().filter(|n| n.kind != NestedKind::LegacyLastTick).count() as u32 + 1;
                    obj.slider = Some(SliderData { path, span_count, span_duration, velocity, nested });
                }
                RawKind::Spinner { end_time } | RawKind::Hold { end_time } => {
                    obj.kind = ObjectKind::Spinner;
                    obj.end_time = *end_time;
                    obj.base_pos = Vec2::new(256.0, 192.0);
                    obj.base_end_pos = obj.base_pos;
                    let min_rps = difficulty_range(diff.od as f64, 90.0, 150.0, 225.0) / 60.0;
                    obj.spins_required = (min_rps * (obj.duration() / 1000.0) + 0.0001) as u32;
                    max_combo += 1;
                }
            }
            objects.push(obj);
        }

        apply_stacking(&mut objects, beatmap.format_version, beatmap.stack_leniency, diff.preempt);
        for o in &mut objects {
            let off = o.stack_offset(diff.scale);
            o.pos = o.base_pos + off;
            o.end_pos = o.base_end_pos + off;
        }
        Self { objects, difficulty: diff, combo_colours: colours, max_combo }
    }

    pub fn first_time(&self) -> f64 {
        self.objects.first().map(|o| o.start_time).unwrap_or(0.0)
    }

    pub fn last_time(&self) -> f64 {
        self.objects.iter().map(|o| o.end_time).fold(0.0, f64::max)
    }

    /// Index of the first object whose end time is >= `time`.
    pub fn object_index_at(&self, time: f64) -> usize {
        self.objects.partition_point(|o| o.end_time < time)
    }
}

/// See `SliderEventGenerator.Generate`.
pub fn generate_slider_events(start: f64, span_duration: f64, velocity: f64, tick_distance: f64, total_distance: f64, span_count: u32) -> Vec<NestedEvent> {
    let mut out = Vec::new();
    let length = total_distance.min(100000.0);
    let tick_distance = if tick_distance.is_finite() { tick_distance.clamp(0.0, length) } else { 0.0 };
    let min_from_end = velocity * 10.0;
    for span in 0..span_count {
        let span_start = start + span as f64 * span_duration;
        let reversed = span % 2 == 1;
        if tick_distance > 0.0 {
            let mut ticks = Vec::new();
            let mut d = tick_distance;
            while d <= length {
                if d >= length - min_from_end {
                    break;
                }
                let path_progress = d / length;
                let time_progress = if reversed { 1.0 - path_progress } else { path_progress };
                ticks.push(NestedEvent { time: span_start + time_progress * span_duration, progress: path_progress, kind: NestedKind::Tick, span });
                d += tick_distance;
            }
            if reversed {
                ticks.reverse();
            }
            out.extend(ticks);
        }
        if span < span_count - 1 {
            out.push(NestedEvent {
                time: span_start + span_duration,
                progress: ((span + 1) % 2) as f64,
                kind: NestedKind::Repeat,
                span,
            });
        }
    }
    let total = span_count as f64 * span_duration;
    let final_span_start = start + (span_count - 1) as f64 * span_duration;
    let last_tick_time = (start + total / 2.0).max(final_span_start + span_duration - 36.0);
    let mut progress = if span_duration > 0.0 { (last_tick_time - final_span_start) / span_duration } else { 1.0 };
    if span_count.is_multiple_of(2) {
        progress = 1.0 - progress;
    }
    out.push(NestedEvent { time: last_tick_time, progress, kind: NestedKind::LegacyLastTick, span: span_count - 1 });
    out
}

const STACK_DISTANCE: f32 = 3.0;

fn apply_stacking(objects: &mut [HitObject], version: i32, leniency: f32, preempt: f64) {
    if objects.is_empty() {
        return;
    }
    let threshold = (preempt as i64) as f64 * leniency as f64;
    if version >= 6 {
        apply_stacking_new(objects, threshold);
    } else {
        apply_stacking_old(objects, threshold);
    }
}

fn apply_stacking_new(h: &mut [HitObject], threshold: f64) {
    let n = h.len();
    let start_index = 0usize;
    let end_index = n - 1;
    let extended_end_index = end_index;
    let mut extended_start_index = start_index;
    let mut i = extended_end_index;
    while i > start_index {
        let mut n_idx = i;
        let mut obj_i = i;
        if h[obj_i].stack_height != 0 || h[obj_i].kind == ObjectKind::Spinner {
            i -= 1;
            continue;
        }
        if h[obj_i].kind == ObjectKind::Circle {
            while n_idx > 0 {
                n_idx -= 1;
                if h[n_idx].kind == ObjectKind::Spinner {
                    continue;
                }
                let end_time = h[n_idx].end_time;
                if (h[obj_i].start_time as i64 - end_time as i64) as f64 > threshold {
                    break;
                }
                if n_idx < extended_start_index {
                    h[n_idx].stack_height = 0;
                    extended_start_index = n_idx;
                }
                if h[n_idx].kind == ObjectKind::Slider && h[n_idx].base_end_pos.distance(h[obj_i].base_pos) < STACK_DISTANCE {
                    let offset = h[obj_i].stack_height - h[n_idx].stack_height + 1;
                    let end_pos = h[n_idx].base_end_pos;
                    for j in n_idx + 1..=i {
                        if end_pos.distance(h[j].base_pos) < STACK_DISTANCE {
                            h[j].stack_height -= offset;
                        }
                    }
                    break;
                }
                if h[n_idx].base_pos.distance(h[obj_i].base_pos) < STACK_DISTANCE {
                    h[n_idx].stack_height = h[obj_i].stack_height + 1;
                    obj_i = n_idx;
                }
            }
        } else if h[obj_i].kind == ObjectKind::Slider {
            while n_idx > start_index {
                n_idx -= 1;
                if h[n_idx].kind == ObjectKind::Spinner {
                    continue;
                }
                if h[obj_i].start_time - h[n_idx].start_time > threshold {
                    break;
                }
                if h[n_idx].base_end_pos.distance(h[obj_i].base_pos) < STACK_DISTANCE {
                    h[n_idx].stack_height = h[obj_i].stack_height + 1;
                    obj_i = n_idx;
                }
            }
        }
        i -= 1;
    }
}

fn apply_stacking_old(h: &mut [HitObject], threshold: f64) {
    for i in 0..h.len() {
        if h[i].stack_height != 0 && h[i].kind != ObjectKind::Slider {
            continue;
        }
        let mut start_time = h[i].end_time;
        let mut slider_stack = 0;
        let pos2 = h[i].base_end_pos;
        for j in i + 1..h.len() {
            if h[j].start_time - threshold > start_time {
                break;
            }
            if h[j].base_pos.distance(h[i].base_pos) < STACK_DISTANCE {
                h[i].stack_height += 1;
                start_time = h[j].start_time;
            } else if h[j].base_pos.distance(pos2) < STACK_DISTANCE {
                slider_stack += 1;
                h[j].stack_height -= slider_stack;
                start_time = h[j].start_time;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::osu::mods::{LegacyMods, ModSet};

    const MAP: &str = "osu file format v14

[General]
AudioFilename: audio.mp3
StackLeniency: 0.7
Mode: 0

[Metadata]
Title:Test
Artist:Someone
Creator:me
Version:Insane

[Difficulty]
HPDrainRate:5
CircleSize:4
OverallDifficulty:8
ApproachRate:9
SliderMultiplier:1.6
SliderTickRate:1

[Events]
0,0,\"bg.jpg\",0,0
2,5000,7000

[TimingPoints]
0,500,4,2,0,60,1,0
2000,-50,4,2,0,60,0,1

[HitObjects]
100,100,1000,5,0,0:0:0:0:
100,100,1100,1,0,0:0:0:0:
200,200,1500,2,0,L|300:200,1,100
256,192,2500,2,0,P|306:242|356:192,2,0
256,192,4000,12,0,4500,0:0:0:0:
";

    #[test]
    fn parses_sections() {
        let b = Beatmap::parse(MAP.as_bytes()).unwrap();
        assert_eq!(b.format_version, 14);
        assert_eq!(b.metadata.title, "Test");
        assert_eq!(b.difficulty.ar, 9.0);
        assert_eq!(b.background.as_deref(), Some("bg.jpg"));
        assert_eq!(b.breaks, vec![(5000.0, 7000.0)]);
        assert_eq!(b.timing_points.len(), 2);
        assert_eq!(b.hit_objects.len(), 5);
        assert!((b.slider_velocity_at(2500.0) - 2.0).abs() < 1e-9);
        assert_eq!(b.kiai_sections().len(), 1);
    }

    #[test]
    fn playable_conversion() {
        let b = Beatmap::parse(MAP.as_bytes()).unwrap();
        let p = PlayableBeatmap::new(&b, &ModSet::from_legacy(LegacyMods(0)));
        let d = p.difficulty;
        assert_eq!(d.preempt, 600.0);
        assert_eq!(d.window_300, 31.5);
        assert!((d.radius - 36.48 * 1.00041).abs() < 0.01, "{}", d.radius);
        // Two stacked circles: the earlier one is moved up-left.
        assert_eq!(p.objects[0].stack_height, 1);
        assert_eq!(p.objects[1].stack_height, 0);
        // Linear slider: 100px at velocity 100*1.6/500 = 0.32px/ms => 312.5ms.
        let s = &p.objects[2];
        assert!((s.end_time - 1812.5).abs() < 1e-6, "{}", s.end_time);
        // Spinner
        assert_eq!(p.objects[4].kind, ObjectKind::Spinner);
        assert_eq!(p.objects[4].combo_number, 0);
    }

    #[test]
    fn hard_rock_flips() {
        let b = Beatmap::parse(MAP.as_bytes()).unwrap();
        let p = PlayableBeatmap::new(&b, &ModSet::from_legacy(LegacyMods(LegacyMods::HARD_ROCK)));
        assert_eq!(p.objects[2].base_pos, Vec2::new(200.0, 184.0));
        assert!((p.difficulty.ar - 10.0).abs() < 1e-6);
    }

    #[test]
    fn parses_legacy_red_anchor() {
        let cps = parse_curve("B|100:0|100:0|100:100", Vec2::ZERO);
        assert_eq!(cps.len(), 3);
        assert_eq!(cps[1].kind, Some(CurveType::Bezier));
    }

    #[test]
    fn parses_lazer_explicit_segments() {
        let cps = parse_curve("B|P|50:0|100:50|L|200:50", Vec2::ZERO);
        // head(B) -> (50,0) typed P -> (100,50) -> (200,50) typed L
        assert_eq!(cps.len(), 4);
        assert_eq!(cps[1].kind, Some(CurveType::Perfect));
        assert_eq!(cps[3].kind, Some(CurveType::Linear));
    }

    /// Mirrors `LegacyBeatmapDecoderTest` expectations for multi-segment-slider.osu in ppy/osu.
    #[test]
    fn multi_segment_edge_cases_match_lazer() {
        let kinds = |s: &str| parse_curve(s, Vec2::ZERO).iter().map(|c| (c.pos.x as i32, c.pos.y as i32, c.kind)).collect::<Vec<_>>();
        use CurveType::*;
        // Last control point in segment duplicated (kept as a duplicate, not a new segment).
        assert_eq!(
            kinds("B|1:1|2:2|3:3|3:3|B|4:4|5:5"),
            vec![(0, 0, Some(Bezier)), (1, 1, None), (2, 2, None), (3, 3, None), (3, 3, None), (4, 4, Some(Bezier)), (5, 5, None)]
        );
        // Implicit perfect-curve multi-segment converts to bezier.
        assert_eq!(
            kinds("P|75:145|170:75|170:75|300:145|410:20"),
            vec![(0, 0, Some(Bezier)), (75, 145, None), (170, 75, Some(Bezier)), (300, 145, None), (410, 20, None)]
        );
        // Explicit perfect-curve multi-segment stays perfect.
        assert_eq!(
            kinds("P|75:145|P|170:75|300:145|410:20"),
            vec![(0, 0, Some(Perfect)), (75, 145, None), (170, 75, Some(Perfect)), (300, 145, None), (410, 20, None)]
        );
        // Last control point duplicated.
        assert_eq!(kinds("B|1:1|2:2|3:3|3:3"), vec![(0, 0, Some(Bezier)), (1, 1, None), (2, 2, None), (3, 3, None), (3, 3, None)]);
    }

    #[test]
    fn official_sample_maps_convert() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../official_repos/osu/osu.Game.Tests/Resources");
        let Ok(entries) = std::fs::read_dir(&dir) else { return };
        let mut count = 0;
        for e in entries.flatten() {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()) != Some("osu") {
                continue;
            }
            let Ok(b) = Beatmap::load(&path) else { continue };
            if b.mode != 0 {
                continue;
            }
            let p = PlayableBeatmap::new(&b, &ModSet::from_legacy(LegacyMods(0)));
            for o in &p.objects {
                assert!(o.end_time >= o.start_time, "{path:?}");
                assert!(o.pos.x.is_finite() && o.pos.y.is_finite(), "{path:?}");
            }
            count += 1;
        }
        assert!(count > 0 || !dir.exists());
    }
}

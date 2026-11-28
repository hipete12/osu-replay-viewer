//! Replay history: one summary per replay file (keyed by the file's MD5), stored as JSON in the data
//! directory, plus a background importer for watched replay folders.

use crate::analysis::Analysis;
use crate::analysis::judge::Ruleset;
use crate::library::Library;
use crate::osu::beatmap::{Beatmap, EARLY_VERSION_TIMING_OFFSET, PlayableBeatmap};
use crate::osu::osr::Replay;
use crate::settings::data_dir;
use crossbeam_channel::{Receiver, Sender, unbounded};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

/// Numbers that need the beatmap (re-simulation).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryStats {
    pub ur: f64,
    pub mean_error: f64,
    pub aim_error: f64,
    pub misses: u32,
    pub slider_breaks: u32,
    pub notelocks: u32,
    pub lazer_rules: bool,
    #[serde(default)]
    pub stars: f64,
    #[serde(default)]
    pub pp: f64,
    /// Hits behind `mean_error` (0 for entries saved before this was recorded).
    #[serde(default)]
    pub hits: usize,
    #[serde(default)]
    pub stddev: f64,
    #[serde(default = "one")]
    pub rate: f64,
}

fn one() -> f64 {
    1.0
}

impl HistoryStats {
    pub fn timing(&self) -> crate::analysis::offset::ReplayTiming {
        crate::analysis::offset::ReplayTiming::from_map_time(self.hits, self.mean_error, self.stddev, self.rate)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryEntry {
    /// MD5 of the .osr file.
    pub key: String,
    pub path: PathBuf,
    pub beatmap_md5: String,
    /// "Artist - Title [Version]" when the beatmap was available.
    #[serde(default)]
    pub map_title: String,
    pub player: String,
    pub mods: String,
    /// Unix seconds.
    pub played_at: i64,
    pub accuracy: f64,
    pub misses: u32,
    pub max_combo: u32,
    #[serde(default)]
    pub map_max_combo: Option<u32>,
    pub grade: String,
    #[serde(default)]
    pub stats: Option<HistoryStats>,
}

impl HistoryEntry {
    pub fn new(key: String, path: PathBuf, replay: &Replay) -> Self {
        Self {
            key,
            path,
            beatmap_md5: replay.beatmap_md5.to_lowercase(),
            map_title: String::new(),
            player: replay.player.clone(),
            mods: replay.mods.display(),
            played_at: replay.timestamp,
            accuracy: replay.accuracy(),
            misses: replay.count_miss as u32,
            max_combo: replay.max_combo as u32,
            map_max_combo: None,
            grade: replay.grade().to_string(),
            stats: None,
        }
    }

    pub fn with_analysis(mut self, beatmap: &Beatmap, map: &PlayableBeatmap, a: &Analysis) -> Self {
        self.map_title = beatmap.display_title();
        self.map_max_combo = Some(map.max_combo);
        self.stats = Some(HistoryStats {
            ur: a.timing.ur,
            mean_error: a.timing.mean,
            aim_error: a.mean_aim_error as f64,
            misses: a.sim.counts.miss,
            slider_breaks: a.sim.counts.slider_breaks,
            notelocks: a.sim.counts.notelocks,
            lazer_rules: a.sim.ruleset == Ruleset::Lazer,
            stars: a.difficulty.attributes.star_rating,
            pp: a.pp.total,
            hits: a.timing.count,
            stddev: a.timing.stddev,
            rate: map.difficulty.rate,
        });
        self
    }

    pub fn title(&self) -> String {
        if !self.map_title.is_empty() {
            return self.map_title.clone();
        }
        title_from_filename(&self.path, &self.player).unwrap_or_else(|| self.beatmap_md5.clone())
    }
}

/// Exported replays are named "<player> playing <Artist - Title (mapper) [diff]> (<date>).osr".
fn title_from_filename(path: &Path, player: &str) -> Option<String> {
    let stem = path.file_stem()?.to_str()?;
    let rest = stem.strip_prefix(&format!("{player} playing "))?;
    let rest = match rest.rfind(" (") {
        Some(i) if rest.ends_with(')') && rest[i + 2..].starts_with(|c: char| c.is_ascii_digit()) => &rest[..i],
        _ => rest,
    };
    (!rest.is_empty()).then(|| rest.to_string())
}

#[derive(Default, Serialize, Deserialize)]
struct HistoryFile {
    entries: BTreeMap<String, HistoryEntry>,
}

#[derive(Default)]
pub struct History {
    pub entries: BTreeMap<String, HistoryEntry>,
    dirty: bool,
}

fn history_path() -> PathBuf {
    data_dir().join("history.json")
}

pub fn file_md5(path: &Path) -> Option<String> {
    std::fs::read(path).ok().map(|b| Beatmap::md5_of(&b))
}

impl History {
    pub fn load() -> Self {
        let entries = std::fs::read_to_string(history_path())
            .ok()
            .and_then(|s| serde_json::from_str::<HistoryFile>(&s).ok())
            .map(|f| f.entries)
            .unwrap_or_default();
        Self { entries, dirty: false }
    }

    /// Adds or replaces an entry. An entry with stats is never replaced by one without.
    pub fn insert(&mut self, entry: HistoryEntry) {
        if entry.stats.is_none()
            && let Some(old) = self.entries.get(&entry.key)
            && old.stats.is_some()
        {
            return;
        }
        self.entries.insert(entry.key.clone(), entry);
        self.dirty = true;
    }

    pub fn remove(&mut self, key: &str) {
        self.dirty |= self.entries.remove(key).is_some();
    }

    pub fn save_if_dirty(&mut self) {
        if !self.dirty {
            return;
        }
        self.dirty = false;
        let path = history_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let file = HistoryFile { entries: self.entries.clone() };
        if let Err(e) = std::fs::write(&path, serde_json::to_vec(&file).unwrap_or_default()) {
            log::warn!("could not save history: {e}");
        }
    }

    pub fn paths(&self) -> HashSet<PathBuf> {
        self.entries.values().map(|e| e.path.clone()).collect()
    }
}

/// Parses and (when the beatmap is available locally) analyses a replay file for the history.
/// Never touches the network: bulk imports must not turn into bulk API requests.
pub fn summarise(path: &Path, library: &Library) -> Option<HistoryEntry> {
    let key = file_md5(path)?;
    let mut replay = Replay::load(path).ok()?;
    if replay.mode != 0 {
        return None;
    }
    let entry = HistoryEntry::new(key, path.to_path_buf(), &replay);
    let md5 = replay.beatmap_md5.to_lowercase();
    let beatmap_path = library.find(&md5).map(|e| e.path).or_else(|| Some(crate::library::downloaded_beatmap_path(&md5)).filter(|p| p.is_file()));
    let Some(beatmap) = beatmap_path.and_then(|p| Beatmap::load(&p).ok()).filter(|b| b.md5.eq_ignore_ascii_case(&md5)) else {
        return Some(entry);
    };
    if beatmap.format_version < 5 {
        replay.shift_frames(EARLY_VERSION_TIMING_OFFSET);
    }
    let map = PlayableBeatmap::new(&beatmap, &replay.mods);
    let analysis = crate::analysis::analyse(&beatmap, &map, &replay);
    Some(entry.with_analysis(&beatmap, &map, &analysis))
}

/// Background importer: send it replay paths, receive history entries.
pub struct Importer {
    tx: Sender<PathBuf>,
    pub rx: Receiver<HistoryEntry>,
    queued: HashSet<PathBuf>,
}

impl Importer {
    pub fn new(library: Library) -> Self {
        let (tx, worker_rx) = unbounded::<PathBuf>();
        let (worker_tx, rx) = unbounded::<HistoryEntry>();
        std::thread::Builder::new()
            .name("history-import".into())
            .spawn(move || {
                while let Ok(path) = worker_rx.recv() {
                    if let Some(entry) = summarise(&path, &library)
                        && worker_tx.send(entry).is_err()
                    {
                        break;
                    }
                }
            })
            .expect("spawn history importer");
        Self { tx, rx, queued: HashSet::new() }
    }

    /// Queues every .osr in `folders` that isn't in `known` yet. Returns how many were queued.
    pub fn scan(&mut self, folders: &[String], known: &HashSet<PathBuf>) -> usize {
        let mut n = 0;
        for folder in folders {
            let Ok(rd) = std::fs::read_dir(folder) else { continue };
            for e in rd.flatten() {
                let path = e.path();
                if path.extension().is_some_and(|x| x.eq_ignore_ascii_case("osr")) && !known.contains(&path) && self.queued.insert(path.clone()) {
                    let _ = self.tx.send(path);
                    n += 1;
                }
            }
        }
        n
    }

    /// Re-queues paths (e.g. to analyse entries whose beatmap became available).
    pub fn requeue(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        for p in paths {
            let _ = self.tx.send(p);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn title_from_export_name() {
        let p = std::path::Path::new("/r/someone playing Artist - Song (mapper) [Insane] (2026-09-29_22-09).osr");
        assert_eq!(super::title_from_filename(p, "someone").as_deref(), Some("Artist - Song (mapper) [Insane]"));
        assert_eq!(super::title_from_filename(std::path::Path::new("/r/replay.osr"), "someone"), None);
    }
}

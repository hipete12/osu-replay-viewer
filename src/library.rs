//! Local beatmap discovery: an MD5 → file index over osu!stable "Songs" folders, the osu!lazer file
//! store and imported `.osz` archives, persisted between runs.

use crate::osu::beatmap::Beatmap;
use crate::settings::{cache_dir, data_dir};
use anyhow::{Context, Result};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IndexEntry {
    pub path: PathBuf,
    pub size: u64,
    pub mtime: u64,
    /// True for files from the lazer store (audio and background come from `client.realm`, see `lazer`).
    #[serde(default)]
    pub lazer: bool,
}

#[derive(Default, Serialize, Deserialize)]
struct IndexFile {
    entries: HashMap<String, IndexEntry>,
}

#[derive(Default)]
pub struct ScanProgress {
    pub running: AtomicBool,
    pub scanned_files: AtomicUsize,
    pub found: AtomicUsize,
    pub message: Mutex<String>,
}

#[derive(Clone)]
pub struct Library {
    entries: Arc<Mutex<HashMap<String, IndexEntry>>>,
    pub progress: Arc<ScanProgress>,
}

fn index_path() -> PathBuf {
    cache_dir().join("beatmap-index.json")
}

fn mtime_of(meta: &std::fs::Metadata) -> u64 {
    meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0)
}

impl Library {
    pub fn load() -> Self {
        let entries = std::fs::read_to_string(index_path())
            .ok()
            .and_then(|s| serde_json::from_str::<IndexFile>(&s).ok())
            .map(|f| f.entries)
            .unwrap_or_default();
        Self { entries: Arc::new(Mutex::new(entries)), progress: Arc::new(ScanProgress::default()) }
    }

    pub fn len(&self) -> usize {
        self.entries.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Finds a beatmap file with the given MD5 (checking the entry is still valid).
    pub fn find(&self, md5: &str) -> Option<IndexEntry> {
        let md5 = md5.to_lowercase();
        let entry = self.entries.lock().get(&md5).cloned()?;
        if entry.path.is_file() {
            return Some(entry);
        }
        self.entries.lock().remove(&md5);
        None
    }

    /// Adds a single file to the index (e.g. a beatmap the user picked manually).
    pub fn add_file(&self, path: &Path) -> Result<String> {
        let data = std::fs::read(path)?;
        let md5 = Beatmap::md5_of(&data);
        let meta = std::fs::metadata(path)?;
        self.entries.lock().insert(md5.clone(), IndexEntry { path: path.to_path_buf(), size: meta.len(), mtime: mtime_of(&meta), lazer: false });
        self.save();
        Ok(md5)
    }

    pub fn save(&self) {
        let file = IndexFile { entries: self.entries.lock().clone() };
        let _ = std::fs::create_dir_all(cache_dir());
        if let Ok(s) = serde_json::to_string(&file) {
            let _ = std::fs::write(index_path(), s);
        }
    }

    /// Extracts an `.osz` into the app's data folder and indexes its beatmaps. Returns the folder.
    pub fn import_osz(&self, path: &Path) -> Result<PathBuf> {
        let file = std::fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
        let mut zip = zip::ZipArchive::new(file).context("not a valid .osz (zip) archive")?;
        let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "import".into());
        let dest = data_dir().join("imported").join(sanitize_name(&stem));
        std::fs::create_dir_all(&dest)?;
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i)?;
            // `enclosed_name` rejects absolute paths and `..` components (zip-slip protection).
            let Some(rel) = entry.enclosed_name() else { continue };
            let out = dest.join(rel);
            if entry.is_dir() {
                std::fs::create_dir_all(&out)?;
                continue;
            }
            if let Some(parent) = out.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut buf = Vec::with_capacity(entry.size() as usize);
            entry.read_to_end(&mut buf)?;
            std::fs::write(&out, buf)?;
        }
        let mut found = 0;
        for e in std::fs::read_dir(&dest)?.flatten() {
            if e.path().extension().and_then(|x| x.to_str()).is_some_and(|x| x.eq_ignore_ascii_case("osu")) {
                self.add_file(&e.path())?;
                found += 1;
            }
        }
        log::info!("imported {found} difficulties from {}", path.display());
        Ok(dest)
    }

    /// Scans stable Songs folders and the lazer store in a background thread.
    pub fn scan(&self, songs_folders: Vec<String>, lazer_folder: String) {
        if self.progress.running.swap(true, Ordering::SeqCst) {
            return;
        }
        let entries = self.entries.clone();
        let progress = self.progress.clone();
        progress.scanned_files.store(0, Ordering::Relaxed);
        progress.found.store(0, Ordering::Relaxed);
        std::thread::spawn(move || {
            let mut known: HashMap<PathBuf, (u64, u64, String)> =
                entries.lock().iter().map(|(md5, e)| (e.path.clone(), (e.size, e.mtime, md5.clone()))).collect();
            let mut fresh: HashMap<String, IndexEntry> = HashMap::new();
            let imported = data_dir().join("imported");
            let mut roots: Vec<(PathBuf, bool)> = songs_folders.iter().map(|s| (PathBuf::from(s), false)).collect();
            roots.push((imported, false));
            if !lazer_folder.trim().is_empty() {
                roots.push((PathBuf::from(&lazer_folder).join("files"), true));
            }
            for (root, lazer) in roots {
                if !root.is_dir() {
                    continue;
                }
                *progress.message.lock() = format!("Scanning {}", root.display());
                let mut stack = vec![(root, 0usize)];
                while let Some((dir, depth)) = stack.pop() {
                    let Ok(rd) = std::fs::read_dir(&dir) else { continue };
                    for e in rd.flatten() {
                        let path = e.path();
                        let Ok(meta) = e.metadata() else { continue };
                        if meta.is_dir() {
                            if depth < 4 {
                                stack.push((path, depth + 1));
                            }
                            continue;
                        }
                        let is_osu = path.extension().and_then(|x| x.to_str()).is_some_and(|x| x.eq_ignore_ascii_case("osu"));
                        if !is_osu && !(lazer && path.extension().is_none() && meta.len() < 2_000_000) {
                            continue;
                        }
                        progress.scanned_files.fetch_add(1, Ordering::Relaxed);
                        let (size, mtime) = (meta.len(), mtime_of(&meta));
                        if let Some((s, m, md5)) = known.remove(&path)
                            && s == size && m == mtime {
                                fresh.insert(md5, IndexEntry { path, size, mtime, lazer });
                                progress.found.fetch_add(1, Ordering::Relaxed);
                                continue;
                            }
                        if lazer {
                            // Lazer stores files by hash without extensions; sniff the header.
                            let mut head = [0u8; 20];
                            let ok = std::fs::File::open(&path).and_then(|mut f| f.read_exact(&mut head)).is_ok();
                            let head_str = String::from_utf8_lossy(&head);
                            if !ok || !head_str.trim_start_matches('\u{feff}').starts_with("osu file format") {
                                continue;
                            }
                        }
                        if let Ok(data) = std::fs::read(&path) {
                            fresh.insert(Beatmap::md5_of(&data), IndexEntry { path, size, mtime, lazer });
                            progress.found.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
            }
            // Keep manually added entries that live outside the scanned roots.
            {
                let mut guard = entries.lock();
                for (md5, e) in guard.iter() {
                    if !fresh.contains_key(md5) && e.path.is_file() && known.contains_key(&e.path) {
                        fresh.insert(md5.clone(), e.clone());
                    }
                }
                *guard = fresh;
            }
            let file = IndexFile { entries: entries.lock().clone() };
            let _ = std::fs::create_dir_all(cache_dir());
            if let Ok(s) = serde_json::to_string(&file) {
                let _ = std::fs::write(index_path(), s);
            }
            let mut message = format!("Indexed {} beatmaps", progress.found.load(Ordering::Relaxed));
            if !lazer_folder.trim().is_empty() && Path::new(&lazer_folder).join("files").is_dir() {
                // Read lazer's database now so the first lazer beatmap opens with its music straight away.
                match crate::lazer::load(Path::new(&lazer_folder)) {
                    Ok(files) => message += &format!(" · {} lazer beatmap sets", files.set_count()),
                    Err(e) => {
                        log::warn!("lazer database: {e:#}");
                        message += " · lazer database unreadable (no music for lazer beatmaps)";
                    }
                }
            }
            *progress.message.lock() = message;
            progress.running.store(false, Ordering::SeqCst);
        });
    }
}

fn sanitize_name(s: &str) -> String {
    let cleaned: String = s.chars().map(|c| if c.is_alphanumeric() || " -_()[].".contains(c) { c } else { '_' }).collect();
    cleaned.trim().chars().take(120).collect()
}

/// Where downloaded `.osu` files are cached (by MD5).
pub fn downloaded_beatmap_path(md5: &str) -> PathBuf {
    cache_dir().join("api").join(format!("osu-{md5}.osu"))
}

//! osu!lazer's file store: lazer keeps every file under `files/<h>/<hh>/<sha256>` and records which
//! filenames belong to which beatmap set in `client.realm`. Reading that database (read-only) lets a
//! beatmap found in the store get its audio and background.

use crate::osu::realm::{Realm, Values, col_type};
use anyhow::{Context, Result, ensure};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Filenames of each beatmap set, from `client.realm`.
#[derive(Debug, Default)]
pub struct LazerFiles {
    /// (filename, file hash) per beatmap set.
    sets: Vec<Vec<(String, String)>>,
    /// Set index by the hash of any file in it.
    by_hash: HashMap<String, usize>,
}

impl LazerFiles {
    pub fn read(realm: &Realm) -> Result<Self> {
        let files = realm.table("class_File")?;
        let sets = realm.table("class_BeatmapSet")?;
        let usages = realm.table("class_RealmNamedFileUsage")?;
        let hash_col = files.column("Hash")?;
        ensure!(hash_col.ty == col_type::STRING, "File.Hash isn't a string");
        let mut hashes: HashMap<i64, String> = HashMap::new();
        realm.scan(&files, &[hash_col], |keys, v| {
            if let Values::Strings(h) = &v[0] {
                for (k, h) in keys.iter().zip(h) {
                    if let Some(h) = h {
                        hashes.insert(*k, h.clone());
                    }
                }
            }
        })?;

        let file_col = usages.column("File")?;
        let name_col = usages.column("Filename")?;
        ensure!(file_col.ty == col_type::LINK && name_col.ty == col_type::STRING, "unexpected RealmNamedFileUsage columns");
        let files_key = sets.column("Files")?.key;
        let parent_col = usages
            .columns
            .iter()
            .find(|c| c.ty == col_type::BACKLINK && c.target_table == Some(sets.key) && c.target_column == Some(files_key))
            .context("no link from beatmap sets to their files")?;
        let mut by_set: HashMap<i64, Vec<(String, String)>> = HashMap::new();
        realm.scan(&usages, &[file_col, name_col, parent_col], |_, v| {
            let (Values::Links(file), Values::Strings(name), Values::Backlinks(parent)) = (&v[0], &v[1], &v[2]) else { return };
            for ((file, name), parent) in file.iter().zip(name).zip(parent) {
                let (Some(file), Some(name), Some(&set)) = (file, name, parent.first()) else { continue };
                if let Some(hash) = hashes.get(file) {
                    by_set.entry(set).or_default().push((name.clone(), hash.clone()));
                }
            }
        })?;

        let mut out = LazerFiles::default();
        let mut set_keys: Vec<i64> = by_set.keys().copied().collect();
        set_keys.sort_unstable();
        for key in set_keys {
            let files = by_set.remove(&key).unwrap_or_default();
            for (_, hash) in &files {
                out.by_hash.insert(hash.clone(), out.sets.len());
            }
            out.sets.push(files);
        }
        Ok(out)
    }

    /// Every beatmap set's files, as (filename, hash).
    pub fn sets(&self) -> impl Iterator<Item = &[(String, String)]> {
        self.sets.iter().map(Vec::as_slice)
    }

    pub fn set_count(&self) -> usize {
        self.sets.len()
    }

    /// The files of the beatmap set containing the file with this hash, as (filename, hash).
    pub fn siblings(&self, hash: &str) -> Option<&[(String, String)]> {
        self.by_hash.get(hash).map(|&i| self.sets[i].as_slice())
    }
}

/// Where lazer stores a file with this hash.
pub fn store_path(root: &Path, hash: &str) -> PathBuf {
    root.join("files").join(&hash[..1.min(hash.len())]).join(&hash[..2.min(hash.len())]).join(hash)
}

/// The lazer data folder a store file belongs to (`<root>/files/a/ab/abc…`).
fn store_root(path: &Path) -> Option<PathBuf> {
    let two = path.parent()?;
    let one = two.parent()?;
    let files = one.parent()?;
    (files.file_name()? == "files").then(|| files.parent().map(Path::to_path_buf)).flatten()
}

/// `client.realm`, or for development builds the newest `client_<schema>.realm`.
pub fn database_path(root: &Path) -> Option<PathBuf> {
    let main = root.join("client.realm");
    if main.is_file() {
        return Some(main);
    }
    std::fs::read_dir(root)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let v: u32 = name.strip_prefix("client_")?.strip_suffix(".realm")?.parse().ok()?;
            Some((v, e.path()))
        })
        .max_by_key(|(v, _)| *v)
        .map(|(_, p)| p)
}

type Cached = (PathBuf, u64, std::time::SystemTime, Arc<LazerFiles>);
static CACHE: Mutex<Option<Cached>> = Mutex::new(None);

/// Reads (or reuses) the file list of the lazer installation at `root`.
pub fn load(root: &Path) -> Result<Arc<LazerFiles>> {
    let path = database_path(root).with_context(|| format!("no client.realm in {}", root.display()))?;
    let meta = std::fs::metadata(&path)?;
    let (len, mtime) = (meta.len(), meta.modified()?);
    if let Some((p, l, m, files)) = CACHE.lock().as_ref()
        && *p == path && *l == len && *m == mtime {
            return Ok(files.clone());
        }
    // Lazer may be writing while we copy the file; a torn read fails to parse, so try again once.
    let files = LazerFiles::read(&Realm::open(&path)?).or_else(|_| LazerFiles::read(&Realm::open(&path)?))
        .with_context(|| format!("reading {}", path.display()))?;
    let files = Arc::new(files);
    log::info!("read {} beatmap sets from {}", files.set_count(), path.display());
    *CACHE.lock() = Some((path, len, mtime, files.clone()));
    Ok(files)
}

/// For a `.osu` inside a lazer store, its set's files as lowercase filename → path. `None` for other paths.
pub fn beatmap_files(osu_path: &Path) -> Option<Result<HashMap<String, PathBuf>>> {
    let root = store_root(osu_path)?;
    let hash = osu_path.file_name()?.to_string_lossy().to_string();
    Some(load(&root).and_then(|files| {
        let set = files.siblings(&hash).context("beatmap isn't in lazer's database (re-scan after lazer imports it)")?;
        Ok(set.iter().map(|(name, hash)| (normalise(name), store_path(&root, hash))).collect())
    }))
}

/// Lookup key for a beatmap-relative filename (case-insensitive, `/` separators).
pub fn normalise(name: &str) -> String {
    name.trim().replace('\\', "/").to_lowercase()
}

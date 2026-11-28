//! Reads `tests/data/lazer-sample.realm`, a synthetic database written by the official Realm .NET library
//! (20.1.0, the version lazer uses) with lazer's table and column names. `tools/realm-fixture` regenerates
//! it: 120 beatmap sets, then a fifth of them deleted and some audio files replaced, so the file has
//! multi-level cluster trees, non-compact row keys, short/medium/long strings and free space.
//! `lazer-sample.realm.truth.json` lists what each beatmap's audio and background should resolve to.

use osu_replay_viewer::lazer::{self, LazerFiles};
use osu_replay_viewer::osu::realm::Realm;
use std::path::Path;

fn data(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(name)
}

fn truth() -> serde_json::Map<String, serde_json::Value> {
    serde_json::from_slice::<serde_json::Value>(&std::fs::read(data("lazer-sample.realm.truth.json")).unwrap()).unwrap().as_object().unwrap().clone()
}

#[test]
fn resolves_every_beatmaps_audio_and_background() {
    let realm = Realm::open(&data("lazer-sample.realm")).unwrap();
    assert_eq!(realm.file_format, 24);
    let files = LazerFiles::read(&realm).unwrap();
    // 120 sets, every fifth deleted.
    assert_eq!(files.set_count(), 96);
    let truth = truth();
    assert_eq!(truth.len(), 336);
    for (md5, t) in &truth {
        let s = |k: &str| t[k].as_str().unwrap().to_string();
        let set = files.siblings(&s("osu")).unwrap_or_else(|| panic!("{md5}: set not found"));
        for (name, hash) in [("audioName", "audio"), ("bgName", "bg")] {
            assert!(set.iter().any(|(n, h)| *n == s(name) && *h == s(hash)), "{md5}: {} should be {}", s(name), s(hash));
        }
    }
}

#[test]
fn finds_files_through_the_store_layout() {
    let truth = truth();
    let (_, t) = truth.iter().find(|(_, t)| t["bgName"].as_str().unwrap().starts_with("backgrounds/")).unwrap();
    let s = |k: &str| t[k].as_str().unwrap().to_string();
    let root = std::env::temp_dir().join(format!("orv-lazer-test-{}", std::process::id()));
    let osu = lazer::store_path(&root, &s("osu"));
    std::fs::create_dir_all(osu.parent().unwrap()).unwrap();
    std::fs::write(&osu, "osu file format v14\n").unwrap();
    std::fs::copy(data("lazer-sample.realm"), root.join("client.realm")).unwrap();
    let map = lazer::beatmap_files(&osu).expect("inside a store").unwrap();
    // Case and separators don't matter (osu! filenames are case-insensitive).
    let bg = lazer::normalise(&s("bgName").to_uppercase().replace('/', "\\"));
    assert_eq!(map[&bg], lazer::store_path(&root, &s("bg")));
    assert_eq!(map[&lazer::normalise(&s("audioName"))], lazer::store_path(&root, &s("audio")));
    // Files outside a store aren't lazer beatmaps.
    assert!(lazer::beatmap_files(&data("lazer-sample.realm.truth.json")).is_none());
    std::fs::remove_dir_all(&root).ok();
}

/// `lazer-client.realm` was written by lazer itself (built from source, schema 52) after importing three of
/// its test archives (Renatus, ogg-beatmap, japanese-filename) plus its bundled "triangles" set.
#[test]
fn reads_a_database_written_by_lazer() {
    let realm = Realm::open(&data("lazer-client.realm")).unwrap();
    let files = LazerFiles::read(&realm).unwrap();
    assert_eq!(files.set_count(), 4);
    // sha256 of the files in "241526 Soleily - Renatus.osz".
    let set = files.siblings("7eec4b24747581ce31ca1da52912a105df6ab529563116e8cf45e6d5702793f2").expect("Renatus [Insane]");
    assert!(set.contains(&("03. Renatus - Soleily 192kbps.mp3".into(), "5f785872169371afeaa19767afc18f5a66fb52de5c92e43456b9cd390111557e".into())));
    assert!(set.contains(&("machinetop_background.jpg".into(), "887e51b9f04372f25b34211bbb32ec37255b5d32ce4a6b5e46edd79da7669773".into())));
    assert_eq!(set.iter().filter(|(n, _)| n.ends_with(".osu")).count(), 12);
    // Non-ASCII filenames come through intact.
    assert!(files.sets().flatten().any(|(n, _)| !n.is_ascii()), "{:?}", files.sets().collect::<Vec<_>>());
}

#[test]
fn rejects_files_it_does_not_understand() {
    assert!(Realm::from_bytes(b"not a realm file at all, sorry".to_vec()).is_err());
    let mut bytes = std::fs::read(data("lazer-sample.realm")).unwrap();
    bytes[20] = 99;
    bytes[21] = 99;
    assert!(Realm::from_bytes(bytes.clone()).is_err(), "unknown file format");
    // A torn copy (truncated mid-file) must fail cleanly, not panic.
    let full = std::fs::read(data("lazer-sample.realm")).unwrap();
    for cut in [30_000, 140_000, 300_000] {
        if let Ok(r) = Realm::from_bytes(full[..cut].to_vec()) {
            assert!(LazerFiles::read(&r).is_err());
        }
    }
}

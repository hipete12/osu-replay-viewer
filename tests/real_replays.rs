//! Re-judges real replays in `replays/` (not in git) against their recorded results.
//! Beatmaps come from the download cache; replays without a cached beatmap are skipped, and the
//! test passes trivially when the folder doesn't exist.
//!
//! The replay format can't reproduce every slider end exactly (frame times are rounded to 1 ms and
//! cursor movement is recorded at 60 Hz, while the live game judged at its full frame rate), so
//! ticks and slider ends are allowed a 0.5% difference.

use osu_replay_viewer::analysis::analyse;
use osu_replay_viewer::library::downloaded_beatmap_path;
use osu_replay_viewer::osu::beatmap::{Beatmap, EARLY_VERSION_TIMING_OFFSET, PlayableBeatmap};
use osu_replay_viewer::osu::osr::Replay;
use std::path::Path;

#[test]
fn real_replays_match_recorded_results() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("replays");
    let Ok(rd) = std::fs::read_dir(&dir) else { return };
    let mut checked = 0;
    let mut failures = Vec::new();
    for path in rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("osr"))) {
        let mut replay = Replay::load(&path).unwrap();
        if replay.mode != 0 {
            continue;
        }
        let Ok(beatmap) = Beatmap::load(&downloaded_beatmap_path(&replay.beatmap_md5.to_lowercase())) else { continue };
        if beatmap.format_version < 5 {
            replay.shift_frames(EARLY_VERSION_TIMING_OFFSET);
        }
        let map = PlayableBeatmap::new(&beatmap, &replay.mods);
        let c = analyse(&beatmap, &map, &replay).sim.counts;
        checked += 1;
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let rec = (replay.count_300 as u32, replay.count_100 as u32, replay.count_50 as u32, replay.count_miss as u32);
        if rec != (c.n300, c.n100, c.n50, c.miss) {
            failures.push(format!("{name}: judgements {rec:?} vs {:?}", (c.n300, c.n100, c.n50, c.miss)));
        }
        let near = |a: u64, b: u32| (a as f64 - b as f64).abs() <= (a as f64 * 0.005).max(2.0);
        if !near(replay.max_combo as u64, c.max_combo) {
            failures.push(format!("{name}: max combo {} vs {}", replay.max_combo, c.max_combo));
        }
        if let Some(stats) = replay.lazer_info.as_ref().and_then(|i| i.get("statistics")) {
            let g = |k: &str| stats.get(k).and_then(|v| v.as_u64()).unwrap_or(0);
            for (key, sim) in [("large_tick_hit", c.tick_hits), ("slider_tail_hit", c.tail_hits)] {
                if !near(g(key), sim) {
                    failures.push(format!("{name}: {key} {} vs {sim}", g(key)));
                }
            }
            for (key, sim) in [("small_bonus", c.bonus_small), ("large_bonus", c.bonus_large)] {
                if g(key) != sim as u64 {
                    failures.push(format!("{name}: {key} {} vs {sim}", g(key)));
                }
            }
        }
    }
    eprintln!("checked {checked} real replays");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Star rating against every cached API lookup / attributes response, and pp against cached website scores
/// for the replays in `replays/`. Skips whatever isn't cached; makes no requests.
#[test]
fn difficulty_and_pp_match_the_website() {
    use osu_replay_viewer::difficulty;
    use osu_replay_viewer::osu::mods::{LegacyMods, ModSet};
    let cache = osu_replay_viewer::settings::cache_dir().join("api");
    let Ok(rd) = std::fs::read_dir(&cache) else { return };
    let read = |p: &Path| -> Option<serde_json::Value> { serde_json::from_slice::<serde_json::Value>(&std::fs::read(p).ok()?).ok()?.get("json").cloned() };
    let mut ids = std::collections::HashMap::new();
    let (mut checked, mut failures) = (0, Vec::new());
    let files: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    for path in files.iter().filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("beatmap-md5-")) {
        let Some(j) = read(path) else { continue };
        let md5 = path.file_stem().unwrap().to_string_lossy().trim_start_matches("beatmap-md5-").to_string();
        let Ok(beatmap) = Beatmap::load(&downloaded_beatmap_path(&md5)) else { continue };
        let id = j.get("id").and_then(|v| v.as_i64()).unwrap_or(0);
        ids.insert(md5.clone(), id);
        let mut cases = vec![(0u32, j.get("difficulty_rating").and_then(|v| v.as_f64()))];
        for p in &files {
            let n = p.file_stem().unwrap().to_string_lossy().to_string();
            if let Some(bits) = n.strip_prefix(&format!("attributes-{id}-")).and_then(|b| b.parse().ok()) {
                cases.push((bits, read(p).and_then(|a| a.pointer("/attributes/star_rating").and_then(|v| v.as_f64()))));
            }
        }
        for (bits, api) in cases {
            let Some(api) = api else { continue };
            let mods = ModSet::from_legacy(LegacyMods(bits));
            let sr = difficulty::calculate(&PlayableBeatmap::new(&beatmap, &mods), &mods).attributes.star_rating;
            checked += 1;
            if (sr - api).abs() > 1e-3 {
                failures.push(format!("{md5} +{bits}: {sr:.5}★ vs API {api:.5}★"));
            }
        }
    }

    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("replays");
    for path in std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "osr")) {
        let replay = Replay::load(&path).unwrap();
        let md5 = replay.beatmap_md5.to_lowercase();
        let (Some(id), Some(user)) = (ids.get(&md5), replay.lazer_user_id) else { continue };
        let Some(scores) = read(&cache.join(format!("scores-{id}-{user}.json"))) else { continue };
        let stat = |s: &serde_json::Value, k: &str| s.pointer(&format!("/statistics/{k}")).and_then(|v| v.as_u64()).unwrap_or(0);
        let Some(website) = scores.get("scores").and_then(|s| s.as_array()).into_iter().flatten().find(|s| {
            stat(s, "great") == replay.count_300 as u64 && stat(s, "ok") == replay.count_100 as u64 && stat(s, "meh") == replay.count_50 as u64 && stat(s, "miss") == replay.count_miss as u64
        }).and_then(|s| s.get("pp")).and_then(|v| v.as_f64()) else { continue };
        let beatmap = Beatmap::load(&downloaded_beatmap_path(&md5)).unwrap();
        let map = PlayableBeatmap::new(&beatmap, &replay.mods);
        let a = analyse(&beatmap, &map, &replay);
        checked += 1;
        if (a.pp.total - website).abs() > 0.05 {
            failures.push(format!("{}: {:.2}pp vs website {website:.2}pp", path.file_name().unwrap().to_string_lossy(), a.pp.total));
        }
    }
    eprintln!("checked {checked} star ratings / pp values");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

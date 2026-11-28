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

//! Prints the analysis of a replay from the command line.
//!
//! Usage: `cargo run --release --example inspect -- <replay.osr> [beatmap.osu]`
//! Without a beatmap, the built-in demo map/replay is analysed instead.

use osu_replay_viewer::analysis::{analyse, fmt_time, synth};
use osu_replay_viewer::osu::beatmap::{Beatmap, EARLY_VERSION_TIMING_OFFSET, PlayableBeatmap};
use osu_replay_viewer::osu::mods::{LegacyMods, ModSet};
use osu_replay_viewer::osu::osr::Replay;
use std::path::Path;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let (Some("--write-demo"), Some(dir)) = (args.first().map(String::as_str), args.get(1)) {
        // Writes the demo map plus two synthetic players' replays as real files (for manual testing).
        let dir = Path::new(dir);
        std::fs::create_dir_all(dir)?;
        let text = synth::demo_beatmap_text();
        std::fs::write(dir.join("demo.osu"), &text)?;
        let b = Beatmap::parse(text.as_bytes())?;
        let p = PlayableBeatmap::new(&b, &ModSet::from_legacy(LegacyMods(0)));
        let players = [
            ("steady", synth::SynthParams { seed: 11, player: "steady".into(), timing_bias: 2.0, timing_sigma: 8.0, aim_sigma: 6.0, overshoot: 1.0, fatigue: 0.1, ..Default::default() }),
            ("rusher", synth::SynthParams { seed: 23, player: "rusher".into(), timing_bias: -12.0, timing_sigma: 13.0, aim_sigma: 8.0, overshoot: 6.0, fatigue: 0.7, ..Default::default() }),
        ];
        for (name, params) in players {
            let r = synth::synth_replay(&p, &b.md5, &params);
            std::fs::write(dir.join(format!("{name}.osr")), r.encode()?)?;
        }
        println!("wrote demo.osu, steady.osr, rusher.osr to {}", dir.display());
        return Ok(());
    }
    if args.first().map(String::as_str) == Some("--header") {
        // Prints only the replay headers (no beatmap needed).
        for path in &args[1..] {
            let r = Replay::load(Path::new(path))?;
            println!("{}", r.summary_line());
            println!(
                "  mode={} version={} lazer={} md5={} mods=[{}] rate={} classic={} frames={} online_id={}",
                r.mode_name(), r.version, r.is_lazer, r.beatmap_md5, r.mods.display(), r.mods.rate, r.mods.classic, r.frames.len(), r.online_id
            );
            if let Some(info) = &r.lazer_info {
                let mods = info.get("mods").map(|m| m.to_string()).unwrap_or_default();
                println!("  lazer mods: {mods}");
                let stats = info.get("statistics").map(|m| m.to_string()).unwrap_or_default();
                println!("  lazer statistics: {stats}");
                let max = info.get("maximum_statistics").map(|m| m.to_string()).unwrap_or_default();
                println!("  lazer maximum: {max}");
            }
        }
        return Ok(());
    }
    let (beatmap, mut replay) = match (args.first().map(String::as_str), args.get(1)) {
        (Some("--synth"), Some(b)) => {
            // Perfect synthetic play on the given map (useful to sanity-check the simulation).
            let b = Beatmap::load(Path::new(b))?;
            let p = PlayableBeatmap::new(&b, &ModSet::from_legacy(LegacyMods(0)));
            let params = synth::SynthParams { timing_bias: 0.0, timing_sigma: 0.0, aim_sigma: 0.0, overshoot: 0.0, fatigue: 0.0, frame_interval: 8.0, ..Default::default() };
            let r = synth::synth_replay(&p, &b.md5, &params);
            for (i, o) in p.objects.iter().enumerate() {
                println!("obj #{} {:?} {}..{} pos=({:.0},{:.0}) dist={:.0}", i + 1, o.kind, o.start_time, o.end_time, o.pos.x, o.pos.y, o.slider.as_ref().map(|s| s.path.distance).unwrap_or(0.0));
            }
            (b, r)
        }
        (Some(r), Some(b)) => (Beatmap::load(Path::new(b))?, Replay::load(Path::new(r))?),
        _ => {
            let b = Beatmap::parse(synth::demo_beatmap_text().as_bytes())?;
            let p = PlayableBeatmap::new(&b, &ModSet::from_legacy(LegacyMods(0)));
            let r = synth::synth_replay(&p, &b.md5, &synth::SynthParams::default());
            (b, r)
        }
    };
    if !beatmap.md5.eq_ignore_ascii_case(&replay.beatmap_md5) {
        eprintln!("warning: beatmap MD5 {} doesn't match the replay's {}", beatmap.md5, replay.beatmap_md5);
    }
    if beatmap.format_version < 5 {
        replay.shift_frames(EARLY_VERSION_TIMING_OFFSET);
    }
    let map = PlayableBeatmap::new(&beatmap, &replay.mods);
    let a = analyse(&beatmap, &map, &replay);
    let c = a.sim.counts;
    println!("{} — {} [{}]", replay.player, beatmap.display_title(), replay.mods.display());
    println!("replay:    {}/{}/{}/{}  {}x", replay.count_300, replay.count_100, replay.count_50, replay.count_miss, replay.max_combo);
    println!("simulated: {}/{}/{}/{}  {}x  (slider breaks {}, notelocks {}, {})", c.n300, c.n100, c.n50, c.miss, c.max_combo, c.slider_breaks, c.notelocks, a.sim.ruleset.label());
    if let Some(stats) = replay.lazer_info.as_ref().and_then(|i| i.get("statistics")) {
        let g = |k: &str| stats.get(k).and_then(|v| v.as_u64()).unwrap_or(0);
        println!("lazer:     ticks {} · ends {} · spinner {}+{}", g("large_tick_hit"), g("slider_tail_hit"), g("small_bonus"), g("large_bonus"));
        println!("simulated: ticks {} · ends {} · spinner {}+{}", c.tick_hits, c.tail_hits, c.bonus_small, c.bonus_large);
    }
    println!("UR {:.1} · mean {:+.1}ms · aim error {:.1}px · along {:+.1}px", a.timing.ur, a.timing.mean, a.mean_aim_error, a.mean_along);
    println!("\nmistakes:");
    for m in &a.mistakes {
        println!("  {} #{:<4} {:<12} {}", fmt_time(m.time), m.object + 1, m.kind.label(), m.detail);
    }
    Ok(())
}

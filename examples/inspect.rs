//! Prints the analysis of a replay from the command line.
//!
//! Usage: `cargo run --release --example inspect -- <replay.osr> [beatmap.osu]`
//! Without a beatmap, the built-in demo map/replay is analysed instead.

use osu_replay_viewer::analysis::{analyse, insights::fmt_time, synth};
use osu_replay_viewer::osu::beatmap::{Beatmap, EARLY_VERSION_TIMING_OFFSET, PlayableBeatmap};
use osu_replay_viewer::osu::mods::{LegacyMods, ModSet};
use osu_replay_viewer::osu::osr::Replay;
use std::path::Path;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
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
    println!("simulated: {}/{}/{}/{}  {}x  (slider breaks {}, notelocks {})", c.n300, c.n100, c.n50, c.miss, c.max_combo, c.slider_breaks, c.notelocks);
    println!("UR {:.1} · mean {:+.1}ms · aim error {:.1}px · along {:+.1}px", a.timing.ur, a.timing.mean, a.mean_aim_error, a.mean_along);
    println!("\nmistakes:");
    for m in &a.mistakes {
        println!("  {} #{:<4} {:<12} {}", fmt_time(m.time), m.object + 1, m.kind.label(), m.detail);
    }
    println!("\ninsights:");
    for i in &a.insights {
        println!("  [{:?}] {} — {}", i.severity, i.title, i.detail);
    }
    Ok(())
}

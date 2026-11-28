//! Prints the analysis of a replay from the command line.
//!
//! Usage: `cargo run --release --example inspect -- <replay.osr> [beatmap.osu]`
//! Also: `--batch <dir>`, `--header <files>`, `--realm <client.realm>`, `--write-synth <map.osu> <out.osr>`, `--api-check <replay.osr>`, `--write-demo <dir>`.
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
    if let (Some("--batch"), Some(dir)) = (args.first().map(String::as_str), args.get(1)) {
        return batch(Path::new(dir));
    }
    if let (Some("--write-synth"), Some(map), Some(out)) = (args.first().map(String::as_str), args.get(1), args.get(2)) {
        // A synthetic (imperfect) player's replay of any beatmap, written as a real .osr.
        let b = Beatmap::load(Path::new(map))?;
        let p = PlayableBeatmap::new(&b, &ModSet::from_legacy(LegacyMods(0)));
        std::fs::write(out, synth::synth_replay(&p, &b.md5, &synth::SynthParams::default()).encode()?)?;
        println!("wrote {out}");
        return Ok(());
    }
    if let (Some("--realm"), Some(path)) = (args.first().map(String::as_str), args.get(1)) {
        // Reads a lazer database (read-only) and, for test files with a `.truth.json`, checks every lookup.
        let t = std::time::Instant::now();
        let realm = osu_replay_viewer::osu::realm::Realm::open(Path::new(path))?;
        let files = osu_replay_viewer::lazer::LazerFiles::read(&realm)?;
        println!("file format {}, {} beatmap sets, read in {:.0} ms", realm.file_format, files.set_count(), t.elapsed().as_secs_f64() * 1000.0);
        if let Ok(truth) = std::fs::read(format!("{path}.truth.json")) {
            let truth: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(&truth)?;
            let s = |t: &serde_json::Value, k: &str| t[k].as_str().unwrap_or_default().to_string();
            let bad = truth.values().filter(|t| {
                let set = files.siblings(&s(t, "osu")).unwrap_or_default();
                !(set.iter().any(|(n, h)| *n == s(t, "audioName") && *h == s(t, "audio")) && set.iter().any(|(n, h)| *n == s(t, "bgName") && *h == s(t, "bg")))
            }).count();
            println!("{} of {} beatmaps resolved correctly", truth.len() - bad, truth.len());
        }
        // Inside a real lazer folder: does every beatmap's audio and background resolve to a stored file?
        let root = Path::new(path).parent().unwrap_or(Path::new("."));
        if root.join("files").is_dir() {
            use osu_replay_viewer::lazer;
            let (mut maps, mut audio, mut bg, mut no_bg) = (0, 0, 0, 0);
            for set in files.sets() {
                for (name, hash) in set.iter().filter(|(n, _)| n.to_lowercase().ends_with(".osu")) {
                    let Ok(mut b) = Beatmap::load(&lazer::store_path(root, hash)) else { continue };
                    b.files = Some(set.iter().map(|(n, h)| (lazer::normalise(n), lazer::store_path(root, h))).collect());
                    maps += 1;
                    match b.audio_path() {
                        Some(_) => audio += 1,
                        None => println!("  no audio: {name} ({:?})", b.audio_filename),
                    }
                    match (&b.background, b.background_path()) {
                        (None, _) => no_bg += 1,
                        (Some(_), Some(_)) => bg += 1,
                        (Some(f), None) => println!("  no background: {name} ({f:?})"),
                    }
                }
            }
            println!("{maps} beatmaps in the store: audio found for {audio}, background for {bg} ({no_bg} have none)");
        }
        return Ok(());
    }
    if args.first().map(String::as_str) == Some("--fetch-attributes") {
        // `--fetch-attributes <mods> ...`: one modded attribute request per cached beatmap, in order.
        use osu_replay_viewer::api::{ApiClient, ApiRequest};
        let mut api = ApiClient::new();
        let dir = osu_replay_viewer::settings::cache_dir().join("api");
        let mut ids: Vec<i64> = std::fs::read_dir(&dir)?
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("beatmap-md5-"))
            .filter_map(|e| serde_json::from_slice::<serde_json::Value>(&std::fs::read(e.path()).ok()?).ok()?.pointer("/json/id")?.as_i64())
            .collect();
        ids.sort();
        for (id, bits) in ids.iter().zip(args[1..].iter().filter_map(|m| m.parse::<u32>().ok())) {
            let r = api_wait(&mut api, ApiRequest::Attributes { beatmap_id: *id, mods: bits });
            println!("{id} +{bits}: {}", if r.from_cache { "cache" } else { "network" });
        }
        return Ok(());
    }
    if let (Some("--pp"), Some(dir)) = (args.first().map(String::as_str), args.get(1)) {
        return pp(Path::new(dir), args.iter().any(|a| a == "--online"));
    }
    if args.first().map(String::as_str) == Some("--stars") {
        return stars();
    }
    if let (Some("--api-check"), Some(path)) = (args.first().map(String::as_str), args.get(1)) {
        return api_check(Path::new(path));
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

/// Every `.osu` under `dir` (and inside `.osz` archives, which are imported into the app's library).
fn local_beatmaps(dir: &Path, library: &osu_replay_viewer::library::Library) -> std::collections::HashMap<String, std::path::PathBuf> {
    let mut out = std::collections::HashMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let path = e.path();
            match path.extension().and_then(|x| x.to_str()).map(str::to_lowercase).as_deref() {
                _ if path.is_dir() => stack.push(path),
                Some("osu") => {
                    if let Ok(bytes) = std::fs::read(&path) {
                        out.insert(Beatmap::md5_of(&bytes), path);
                    }
                }
                Some("osz") => match library.import_osz(&path) {
                    Ok(imported) => stack.push(imported),
                    Err(e) => eprintln!("could not import {}: {e:#}", path.display()),
                },
                _ => {}
            }
        }
    }
    out
}

/// Finds the beatmap for `md5`: next to the replays, in the app's index / download cache, or (with API
/// credentials) from osu.ppy.sh through the app's rate-limited, cached client.
fn resolve(md5: &str, local: &std::collections::HashMap<String, std::path::PathBuf>, library: &osu_replay_viewer::library::Library, api: &mut Option<osu_replay_viewer::api::ApiClient>) -> Option<std::path::PathBuf> {
    use osu_replay_viewer::api::{ApiPayload, ApiRequest, OnlineBeatmap};
    if let Some(p) = local.get(md5) {
        return Some(p.clone());
    }
    if let Some(e) = library.find(md5) {
        return Some(e.path);
    }
    let cached = osu_replay_viewer::library::downloaded_beatmap_path(md5);
    if cached.is_file() {
        return Some(cached);
    }
    let api = api.as_mut()?;
    let wait = |api: &mut osu_replay_viewer::api::ApiClient, req: ApiRequest| api_wait(api, req).payload;
    let beatmap_id = match wait(api, ApiRequest::BeatmapByChecksum(md5.to_string())) {
        ApiPayload::Json(j) => OnlineBeatmap::from_json(&j)?.id,
        ApiPayload::NotFound => {
            eprintln!("  {md5}: not on osu.ppy.sh");
            return None;
        }
        other => {
            eprintln!("  {md5}: lookup failed: {other:?}");
            return None;
        }
    };
    match wait(api, ApiRequest::OsuFile { beatmap_id, md5: md5.to_string() }) {
        ApiPayload::Bytes(_) => cached.is_file().then_some(cached),
        other => {
            eprintln!("  {md5}: download failed: {other:?}");
            None
        }
    }
}

fn api_wait(api: &mut osu_replay_viewer::api::ApiClient, req: osu_replay_viewer::api::ApiRequest) -> osu_replay_viewer::api::ApiResponse {
    api.request(req.clone());
    loop {
        if let Some(r) = api.poll().into_iter().find(|r| r.request == req) {
            return r;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// Makes the requests the app makes when a replay is opened (beatmap lookup, player, attributes,
/// cover, avatar) and reports which came from the cache. A second run should make no requests.
fn api_check(path: &Path) -> anyhow::Result<()> {
    use osu_replay_viewer::api::{ApiClient, ApiPayload, ApiRequest, OnlineAttributes, OnlineBeatmap, OnlineUser};
    use std::sync::atomic::Ordering;
    anyhow::ensure!(ApiClient::has_credentials(), "no API credentials");
    let replay = Replay::load(path)?;
    let mut api = ApiClient::new();
    let step = |api: &mut ApiClient, label: &str, req: ApiRequest| -> ApiPayload {
        let r = api_wait(api, req);
        let what = match &r.payload {
            ApiPayload::Json(_) => "json".to_string(),
            ApiPayload::Bytes(b) => format!("{} bytes", b.len()),
            ApiPayload::NotFound => "not found".to_string(),
            ApiPayload::Error(e) => format!("error: {e}"),
        };
        println!("{label:<12} {:<8} {what}", if r.from_cache { "cache" } else { "network" });
        r.payload
    };
    let ApiPayload::Json(j) = step(&mut api, "beatmap", ApiRequest::BeatmapByChecksum(replay.beatmap_md5.to_lowercase())) else { anyhow::bail!("beatmap lookup failed") };
    let b = OnlineBeatmap::from_json(&j).ok_or_else(|| anyhow::anyhow!("unexpected beatmap json"))?;
    println!("             {} - {} [{}] {:.2}★", b.artist, b.title, b.version, b.star_rating);
    let osu = step(&mut api, ".osu", ApiRequest::OsuFile { beatmap_id: b.id, md5: replay.beatmap_md5.to_lowercase() });
    anyhow::ensure!(matches!(osu, ApiPayload::Bytes(_)), ".osu download failed");
    if let ApiPayload::Json(j) = step(&mut api, "attributes", ApiRequest::Attributes { beatmap_id: b.id, mods: LegacyMods::HARD_ROCK }) {
        let a = OnlineAttributes::from_json(&j).unwrap_or_default();
        println!("             HR {:.2}★, max combo {:?}", a.star_rating, a.max_combo);
    }
    if let Some(url) = b.cover_url.clone() {
        step(&mut api, "cover", ApiRequest::Image { url, key: format!("cover-{}", b.beatmapset_id) });
    }
    if let ApiPayload::Json(j) = step(&mut api, "user", ApiRequest::User { id: replay.lazer_user_id, name: replay.player.clone() })
        && let Some(url) = OnlineUser::from_json(&j).and_then(|u| u.avatar_url.map(|a| (a, u.id)))
    {
        step(&mut api, "avatar", ApiRequest::Image { url: url.0, key: format!("avatar-{}", url.1) });
    }
    println!("network requests: {}, cache hits: {}", api.stats.network_requests.load(Ordering::Relaxed), api.stats.cache_hits.load(Ordering::Relaxed));
    Ok(())
}

/// pp for every replay in `dir` (and for an FC); with `online`, also the website's pp for the same score
/// (one cached request per beatmap).
fn pp(dir: &Path, online: bool) -> anyhow::Result<()> {
    use osu_replay_viewer::api::{ApiClient, ApiPayload, ApiRequest, OnlineBeatmap};
    use osu_replay_viewer::difficulty;
    let library = osu_replay_viewer::library::Library::load();
    let local = local_beatmaps(dir, &library);
    let mut api = (online && ApiClient::has_credentials()).then(ApiClient::new);
    let mut replays: Vec<_> = std::fs::read_dir(dir)?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("osr"))).collect();
    replays.sort();
    println!("{:<40} {:>7} {:>8} {:>8} {:>8}  {}", "replay", "stars", "pp", "website", "if FC", "aim / speed / acc / reading");
    for path in &replays {
        let replay = Replay::load(path)?;
        let name: String = path.file_stem().unwrap_or_default().to_string_lossy().chars().take(40).collect();
        let md5 = replay.beatmap_md5.to_lowercase();
        let Some(map_path) = resolve(&md5, &local, &library, &mut api) else { continue };
        let beatmap = Beatmap::load(&map_path)?;
        let map = PlayableBeatmap::new(&beatmap, &replay.mods);
        let d = difficulty::calculate(&map, &replay.mods);
        let (play, fc) = difficulty::score_states(&replay, &d.attributes);
        let p = difficulty::performance::calculate(&d.attributes, &play, &replay.mods, &map.difficulty);
        let f = difficulty::performance::calculate(&d.attributes, &fc, &replay.mods, &map.difficulty);
        let mut website = String::from("-");
        if let (Some(api), Some(user)) = (api.as_mut(), replay.lazer_user_id) {
            let beatmap_id = match api_wait(api, ApiRequest::BeatmapByChecksum(md5.clone())).payload {
                ApiPayload::Json(j) => OnlineBeatmap::from_json(&j).map(|b| b.id),
                _ => None,
            };
            if let Some(id) = beatmap_id
                && let ApiPayload::Json(j) = api_wait(api, ApiRequest::UserBeatmapScores { beatmap_id: id, user_id: user }).payload
            {
                let stat = |s: &serde_json::Value, k: &str| s.pointer(&format!("/statistics/{k}")).and_then(|v| v.as_u64()).unwrap_or(0);
                let found = j.get("scores").and_then(|s| s.as_array()).into_iter().flatten().find(|s| {
                    stat(s, "great") == replay.count_300 as u64
                        && stat(s, "ok") == replay.count_100 as u64
                        && stat(s, "meh") == replay.count_50 as u64
                        && stat(s, "miss") == replay.count_miss as u64
                        && s.get("max_combo").and_then(|v| v.as_u64()) == Some(replay.max_combo as u64)
                });
                website = match found.and_then(|s| s.get("pp")).and_then(|v| v.as_f64()) {
                    Some(v) => format!("{v:.2}"),
                    None if found.is_some() => "no pp".into(),
                    None => "not found".into(),
                };
            }
        }
        println!(
            "{name:<40} {:>7.2} {:>8.2} {website:>8} {:>8.2}  {:.1} / {:.1} / {:.1} / {:.1}",
            d.attributes.star_rating, p.total, f.total, p.aim, p.speed, p.accuracy, p.reading
        );
    }
    Ok(())
}

/// Compares the local star rating with the API's for every beatmap in the API cache (no requests).
fn stars() -> anyhow::Result<()> {
    let dir = osu_replay_viewer::settings::cache_dir().join("api");
    let mut rows = Vec::new();
    for e in std::fs::read_dir(&dir)?.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Some(md5) = name.strip_prefix("beatmap-md5-").and_then(|n| n.strip_suffix(".json")) else { continue };
        let j: serde_json::Value = serde_json::from_slice(&std::fs::read(e.path())?)?;
        let Some(api) = j.pointer("/json/difficulty_rating").and_then(|v| v.as_f64()) else { continue };
        let Ok(b) = Beatmap::load(&osu_replay_viewer::library::downloaded_beatmap_path(md5)) else { continue };
        let mods = ModSet::from_legacy(LegacyMods(0));
        let p = PlayableBeatmap::new(&b, &mods);
        let t = std::time::Instant::now();
        let d = osu_replay_viewer::difficulty::calculate(&p, &mods);
        let a = &d.attributes;
        rows.push((b.display_title(), api, a.star_rating, a.aim, a.speed, a.reading, t.elapsed().as_millis()));
        // Modded attributes fetched earlier (`attributes-<id>-<mods>.json`).
        let id = j.pointer("/json/id").and_then(|v| v.as_i64()).unwrap_or(0);
        for e in std::fs::read_dir(&dir)?.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            let Some(bits) = n.strip_prefix(&format!("attributes-{id}-")).and_then(|r| r.strip_suffix(".json")).and_then(|r| r.parse::<u32>().ok()) else { continue };
            let j: serde_json::Value = serde_json::from_slice(&std::fs::read(e.path())?)?;
            let Some(api) = j.pointer("/json/attributes/star_rating").and_then(|v| v.as_f64()) else { continue };
            let mods = ModSet::from_legacy(LegacyMods(bits));
            let a = osu_replay_viewer::difficulty::calculate(&PlayableBeatmap::new(&b, &mods), &mods).attributes;
            rows.push((format!("{} +{}", b.display_title(), mods.display()), api, a.star_rating, a.aim, a.speed, a.reading, 0));
        }
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    println!("{:<50} {:>7} {:>7} {:>7}   aim / speed / reading", "beatmap", "api", "local", "diff");
    for (t, api, sr, aim, speed, reading, ms) in &rows {
        let t: String = t.chars().take(50).collect();
        println!("{t:<50} {api:>7.5} {sr:>7.5} {:>+9.6}   {aim:.2} / {speed:.2} / {reading:.2}  ({ms} ms)", sr - api);
    }
    Ok(())
}

/// Re-simulates every replay in `dir` and compares the counts with the recorded ones.
fn batch(dir: &Path) -> anyhow::Result<()> {
    use osu_replay_viewer::api::ApiClient;
    let library = osu_replay_viewer::library::Library::load();
    let local = local_beatmaps(dir, &library);
    let mut api = ApiClient::has_credentials().then(ApiClient::new);
    let mut replays: Vec<_> = std::fs::read_dir(dir)?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("osr"))).collect();
    replays.sort();
    let (mut total, mut exact, mut missing) = (0, 0, 0);
    println!("{:<44} {:<9} {:>22} {:>22}  {}", "replay", "rules", "recorded 300/100/50/x", "simulated", "combo rec/sim");
    for path in &replays {
        let mut replay = Replay::load(path)?;
        let name: String = path.file_stem().unwrap_or_default().to_string_lossy().chars().take(44).collect();
        if replay.mode != 0 {
            println!("{name:<44} (not osu!standard)");
            continue;
        }
        let Some(map_path) = resolve(&replay.beatmap_md5.to_lowercase(), &local, &library, &mut api) else {
            println!("{name:<44} beatmap {} not found", replay.beatmap_md5);
            missing += 1;
            continue;
        };
        let beatmap = Beatmap::load(&map_path)?;
        if beatmap.format_version < 5 {
            replay.shift_frames(EARLY_VERSION_TIMING_OFFSET);
        }
        let map = PlayableBeatmap::new(&beatmap, &replay.mods);
        let a = analyse(&beatmap, &map, &replay);
        let c = a.sim.counts;
        let rec = format!("{}/{}/{}/{}", replay.count_300, replay.count_100, replay.count_50, replay.count_miss);
        let sim = format!("{}/{}/{}/{}", c.n300, c.n100, c.n50, c.miss);
        total += 1;
        let ok = a.sim_matches_replay && c.max_combo == replay.max_combo as u32;
        exact += ok as u32;
        let mut extra = String::new();
        if let Some(stats) = replay.lazer_info.as_ref().and_then(|i| i.get("statistics")) {
            let g = |k: &str| stats.get(k).and_then(|v| v.as_u64()).unwrap_or(0);
            extra = format!(
                "  ticks {}/{} ends {}/{} spin {}/{}+{}/{}",
                g("large_tick_hit"), c.tick_hits, g("slider_tail_hit"), c.tail_hits, g("small_bonus"), c.bonus_small, g("large_bonus"), c.bonus_large
            );
        }
        println!(
            "{name:<44} {:<9} {rec:>22} {sim:>22}  {}/{}{}{extra}",
            if a.sim.ruleset == osu_replay_viewer::analysis::judge::Ruleset::Lazer { "lazer" } else { "stable" },
            replay.max_combo,
            c.max_combo,
            if ok { "  ✔" } else { "  ✖" }
        );
    }
    println!("\n{exact}/{total} exact ({missing} without beatmap)");
    library.save();
    Ok(())
}

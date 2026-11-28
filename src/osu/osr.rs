//! `.osr` replay file decoding (and encoding, used for tests and synthetic replays).
//!
//! Layout reference: `osu.Game/Scoring/Legacy/LegacyScoreDecoder.cs` in ppy/osu.

use super::mods::{LegacyMods, ModSet};
use anyhow::{Context, Result, bail};
use std::io::{BufReader, Cursor, Read, Write};
use std::path::Path;

/// First replay version written by osu!lazer.
pub const FIRST_LAZER_VERSION: i32 = 30000000;
/// .NET ticks at the unix epoch.
const UNIX_EPOCH_TICKS: i64 = 621_355_968_000_000_000;

/// Raw button state of a replay frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Buttons(pub u8);

impl Buttons {
    pub const M1: u8 = 1;
    pub const M2: u8 = 2;
    pub const K1: u8 = 4;
    pub const K2: u8 = 8;
    pub const SMOKE: u8 = 16;

    /// Left gameplay action (K1 or M1).
    pub fn left(self) -> bool {
        self.0 & 1 != 0
    }
    /// Right gameplay action (K2 or M2).
    pub fn right(self) -> bool {
        self.0 & 2 != 0
    }
    pub fn k1(self) -> bool {
        self.0 & Self::K1 != 0
    }
    pub fn k2(self) -> bool {
        self.0 & Self::K2 != 0
    }
    /// Mouse button 1 held without K1.
    pub fn m1(self) -> bool {
        self.left() && !self.k1()
    }
    pub fn m2(self) -> bool {
        self.right() && !self.k2()
    }
    pub fn smoke(self) -> bool {
        self.0 & Self::SMOKE != 0
    }
    pub fn any(self) -> bool {
        self.0 & 3 != 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReplayFrame {
    /// Absolute time in ms (map time).
    pub time: f64,
    pub x: f32,
    pub y: f32,
    pub buttons: Buttons,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LifePoint {
    pub time: f64,
    /// 0..1
    pub hp: f32,
}

#[derive(Clone, Debug)]
pub struct Replay {
    pub mode: u8,
    pub version: i32,
    pub beatmap_md5: String,
    pub player: String,
    pub replay_md5: String,
    pub count_300: u16,
    pub count_100: u16,
    pub count_50: u16,
    pub count_geki: u16,
    pub count_katu: u16,
    pub count_miss: u16,
    pub score: i32,
    pub max_combo: u16,
    pub perfect: bool,
    pub mods: ModSet,
    pub life_bar: Vec<LifePoint>,
    /// Unix timestamp (seconds) of when the play was set.
    pub timestamp: i64,
    pub online_id: i64,
    pub frames: Vec<ReplayFrame>,
    pub rng_seed: Option<i32>,
    /// Extra lazer score info (JSON), present for lazer replays.
    pub lazer_info: Option<serde_json::Value>,
    pub lazer_user_id: Option<i64>,
    /// Whether the replay was set in osu!lazer.
    pub is_lazer: bool,
}

impl Replay {
    pub fn mode_name(&self) -> &'static str {
        match self.mode {
            0 => "osu!",
            1 => "osu!taiko",
            2 => "osu!catch",
            3 => "osu!mania",
            _ => "unknown",
        }
    }

    pub fn total_hits(&self) -> u32 {
        self.count_300 as u32 + self.count_100 as u32 + self.count_50 as u32 + self.count_miss as u32
    }

    /// Stable-style accuracy (0..1) from the recorded counts.
    pub fn accuracy(&self) -> f64 {
        let total = self.total_hits();
        if total == 0 {
            return 1.0;
        }
        (300.0 * self.count_300 as f64 + 100.0 * self.count_100 as f64 + 50.0 * self.count_50 as f64) / (300.0 * total as f64)
    }

    /// Stable grade from recorded counts.
    pub fn grade(&self) -> &'static str {
        let total = self.total_hits().max(1) as f64;
        let r300 = self.count_300 as f64 / total;
        let r50 = self.count_50 as f64 / total;
        let silver = self.mods.hidden || self.mods.flashlight;
        if self.count_300 as f64 == total {
            if silver { "XH" } else { "X" }
        } else if r300 > 0.9 && r50 <= 0.01 && self.count_miss == 0 {
            if silver { "SH" } else { "S" }
        } else if (r300 > 0.8 && self.count_miss == 0) || r300 > 0.9 {
            "A"
        } else if (r300 > 0.7 && self.count_miss == 0) || r300 > 0.8 {
            "B"
        } else if r300 > 0.6 {
            "C"
        } else {
            "D"
        }
    }

    pub fn duration(&self) -> f64 {
        match (self.frames.first(), self.frames.last()) {
            (Some(a), Some(b)) => b.time - a.time,
            _ => 0.0,
        }
    }

    /// Shift every frame by `offset` ms (used for beatmaps older than format v5).
    pub fn shift_frames(&mut self, offset: f64) {
        for f in &mut self.frames {
            f.time += offset;
        }
    }

    pub fn load(path: &Path) -> Result<Self> {
        let data = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        Self::parse(&data).with_context(|| format!("parsing replay {}", path.display()))
    }

    pub fn parse(data: &[u8]) -> Result<Self> {
        let mut r = Reader { data, pos: 0 };
        let mode = r.u8()?;
        let version = r.i32()?;
        let beatmap_md5 = r.string()?;
        let player = r.string()?;
        let replay_md5 = r.string()?;
        let count_300 = r.u16()?;
        let count_100 = r.u16()?;
        let count_50 = r.u16()?;
        let count_geki = r.u16()?;
        let count_katu = r.u16()?;
        let count_miss = r.u16()?;
        let score = r.i32()?;
        let max_combo = r.u16()?;
        let perfect = r.u8()? != 0;
        let legacy_mods = LegacyMods(r.i32()? as u32);
        let life_bar = parse_life_bar(&r.string()?);
        let ticks = r.i64()?;
        let timestamp = if ticks > 0 { (ticks - UNIX_EPOCH_TICKS) / 10_000_000 } else { 0 };
        let compressed_replay = r.byte_array()?;
        let online_id = if version >= 20140721 {
            r.i64()?
        } else if version >= 20121008 {
            r.i32()? as i64
        } else {
            0
        };
        let compressed_info = if version >= 30000001 { r.byte_array().unwrap_or_default() } else { Vec::new() };

        let mut mods = ModSet::from_legacy(legacy_mods);
        let is_lazer = version >= FIRST_LAZER_VERSION;
        if is_lazer {
            // Lazer replays only use classic behaviour when the CL mod is explicitly enabled.
            mods.classic = false;
        }

        let (frames, rng_seed) = if compressed_replay.is_empty() {
            (Vec::new(), None)
        } else {
            let text = lzma_decompress(&compressed_replay).context("decompressing replay frames")?;
            parse_frames(&String::from_utf8_lossy(&text))
        };

        let mut lazer_info = None;
        let mut lazer_user_id = None;
        if !compressed_info.is_empty() {
            if let Ok(text) = lzma_decompress(&compressed_info) {
                if let Ok(json) = serde_json::from_slice::<serde_json::Value>(&text) {
                    if let Some(list) = json.get("mods").and_then(|m| m.as_array()) {
                        mods.apply_lazer_mods(list);
                    }
                    lazer_user_id = json.get("user_id").and_then(|u| u.as_i64()).filter(|&u| u > 1);
                    lazer_info = Some(json);
                }
            }
        }

        Ok(Self {
            mode,
            version,
            beatmap_md5,
            player,
            replay_md5,
            count_300,
            count_100,
            count_50,
            count_geki,
            count_katu,
            count_miss,
            score,
            max_combo,
            perfect,
            mods,
            life_bar,
            timestamp,
            online_id,
            frames,
            rng_seed,
            lazer_info,
            lazer_user_id,
            is_lazer,
        })
    }

    /// Encodes the replay in the stable `.osr` format (lazer extra info is not written).
    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        let w = &mut out;
        w.push(self.mode);
        w.extend_from_slice(&self.version.min(FIRST_LAZER_VERSION - 1).to_le_bytes());
        write_string(w, &self.beatmap_md5);
        write_string(w, &self.player);
        write_string(w, &self.replay_md5);
        for c in [self.count_300, self.count_100, self.count_50, self.count_geki, self.count_katu, self.count_miss] {
            w.extend_from_slice(&c.to_le_bytes());
        }
        w.extend_from_slice(&self.score.to_le_bytes());
        w.extend_from_slice(&self.max_combo.to_le_bytes());
        w.push(self.perfect as u8);
        w.extend_from_slice(&(self.mods.legacy.0 as i32).to_le_bytes());
        let life: Vec<String> = self.life_bar.iter().map(|p| format!("{}|{}", p.time as i64, p.hp)).collect();
        write_string(w, &life.join(","));
        let ticks = self.timestamp * 10_000_000 + UNIX_EPOCH_TICKS;
        w.extend_from_slice(&ticks.to_le_bytes());

        let mut text = String::new();
        let mut last = 0.0;
        for f in &self.frames {
            let delta = (f.time - last).round() as i64;
            last += delta as f64;
            text.push_str(&format!("{}|{}|{}|{},", delta, f.x, f.y, f.buttons.0));
        }
        if let Some(seed) = self.rng_seed {
            text.push_str(&format!("-12345|0|0|{seed},"));
        }
        let compressed = lzma_compress(text.as_bytes())?;
        w.extend_from_slice(&(compressed.len() as i32).to_le_bytes());
        w.extend_from_slice(&compressed);
        w.extend_from_slice(&self.online_id.to_le_bytes());
        Ok(out)
    }

    /// Writes a quick header-only summary (for listing replays without fully decoding frames).
    pub fn summary_line(&self) -> String {
        format!(
            "{} — {} [{}] {:.2}% {}x",
            self.player,
            self.mode_name(),
            self.mods.display(),
            self.accuracy() * 100.0,
            self.max_combo
        )
    }
}

fn parse_life_bar(s: &str) -> Vec<LifePoint> {
    s.split(',')
        .filter_map(|p| {
            let (t, hp) = p.trim().split_once('|')?;
            Some(LifePoint { time: t.trim().parse().ok()?, hp: hp.trim().parse().ok()? })
        })
        .collect()
}

/// Parses `w|x|y|z,` frames, applying the same fix-ups lazer does.
fn parse_frames(text: &str) -> (Vec<ReplayFrame>, Option<i32>) {
    let mut raw = Vec::new();
    let mut seed = None;
    let mut time = 0.0f64;
    for chunk in text.split(',') {
        let parts: Vec<&str> = chunk.split('|').collect();
        if parts.len() < 4 {
            continue;
        }
        if parts[0] == "-12345" {
            seed = parts[3].trim().parse().ok();
            continue;
        }
        let diff = match parts[0].trim().parse::<i64>() {
            Ok(d) => d as f64,
            Err(_) => parts[0].trim().parse::<f64>().map(|d| d.round()).unwrap_or(0.0),
        };
        let x = parts[1].trim().parse::<f32>().unwrap_or(0.0);
        let y = parts[2].trim().parse::<f32>().unwrap_or(0.0);
        let buttons = parts[3].trim().parse::<f64>().map(|b| b as i64 as u8).unwrap_or(0);
        time += diff;
        raw.push(ReplayFrame { time, x, y, buttons: Buttons(buttons) });
    }

    // Fix-ups for the first frames (see LegacyScoreDecoder.readLegacyReplay).
    if raw.len() >= 2 && raw[1].time < raw[0].time {
        raw[1].time = raw[0].time;
        raw[0].time = 0.0;
    }
    if raw.len() >= 3 && raw[0].time > raw[2].time {
        let t = raw[2].time;
        raw[0].time = t;
        raw[1].time = t;
    }
    let is_sentinel = |f: &ReplayFrame| f.x == 256.0 && f.y == -500.0;
    if raw.len() >= 2 && is_sentinel(&raw[1]) {
        raw.remove(1);
    }
    if !raw.is_empty() && is_sentinel(&raw[0]) {
        raw.remove(0);
    }

    let mut frames: Vec<ReplayFrame> = Vec::with_capacity(raw.len());
    for f in raw {
        if let Some(last) = frames.last() {
            if f.time < last.time {
                continue;
            }
        }
        frames.push(f);
    }
    (frames, seed)
}

pub fn lzma_decompress(data: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut reader = BufReader::new(Cursor::new(data));
    lzma_rs::lzma_decompress(&mut reader, &mut out).map_err(|e| anyhow::anyhow!("lzma: {e:?}"))?;
    Ok(out)
}

pub fn lzma_compress(data: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let options = lzma_rs::compress::Options {
        unpacked_size: lzma_rs::compress::UnpackedSize::WriteToHeader(Some(data.len() as u64)),
    };
    lzma_rs::lzma_compress_with_options(&mut BufReader::new(Cursor::new(data)), &mut out, &options)?;
    Ok(out)
}

fn write_string(w: &mut Vec<u8>, s: &str) {
    if s.is_empty() {
        w.push(0);
        return;
    }
    w.push(0x0b);
    let mut len = s.len();
    loop {
        let mut byte = (len & 0x7f) as u8;
        len >>= 7;
        if len != 0 {
            byte |= 0x80;
        }
        w.push(byte);
        if len == 0 {
            break;
        }
    }
    let _ = w.write_all(s.as_bytes());
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8]> {
        if self.pos + n > self.data.len() {
            bail!("unexpected end of file at byte {}", self.pos);
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into()?))
    }
    fn i32(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into()?))
    }
    fn i64(&mut self) -> Result<i64> {
        Ok(i64::from_le_bytes(self.take(8)?.try_into()?))
    }
    fn uleb(&mut self) -> Result<usize> {
        let mut result = 0usize;
        let mut shift = 0;
        loop {
            let b = self.u8()?;
            result |= ((b & 0x7f) as usize) << shift;
            if b & 0x80 == 0 {
                break;
            }
            shift += 7;
            if shift > 63 {
                bail!("invalid ULEB128");
            }
        }
        Ok(result)
    }
    fn string(&mut self) -> Result<String> {
        match self.u8()? {
            0x00 => Ok(String::new()),
            0x0b => {
                let len = self.uleb()?;
                let mut s = String::new();
                self.take(len)?.read_to_string(&mut s).context("invalid UTF-8 string")?;
                Ok(s)
            }
            b => bail!("invalid string marker 0x{b:02x} at byte {}", self.pos - 1),
        }
    }
    fn byte_array(&mut self) -> Result<Vec<u8>> {
        let len = self.i32()?;
        if len <= 0 {
            return Ok(Vec::new());
        }
        Ok(self.take(len as usize)?.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Replay {
        Replay {
            mode: 0,
            version: 20210520,
            beatmap_md5: "0123456789abcdef0123456789abcdef".into(),
            player: "tester".into(),
            replay_md5: "".into(),
            count_300: 10,
            count_100: 2,
            count_50: 1,
            count_geki: 0,
            count_katu: 0,
            count_miss: 1,
            score: 12345,
            max_combo: 9,
            perfect: false,
            mods: ModSet::from_legacy(LegacyMods(LegacyMods::HIDDEN | LegacyMods::DOUBLE_TIME)),
            life_bar: vec![LifePoint { time: 0.0, hp: 1.0 }, LifePoint { time: 1000.0, hp: 0.5 }],
            timestamp: 1_700_000_000,
            online_id: 42,
            frames: (0..100)
                .map(|i| ReplayFrame { time: i as f64 * 16.0, x: i as f32, y: 2.0 * i as f32, buttons: Buttons((i % 3) as u8 * 5) })
                .collect(),
            rng_seed: Some(1234),
            lazer_info: None,
            lazer_user_id: None,
            is_lazer: false,
        }
    }

    #[test]
    fn round_trip() {
        let replay = sample();
        let bytes = replay.encode().unwrap();
        let back = Replay::parse(&bytes).unwrap();
        assert_eq!(back.player, "tester");
        assert_eq!(back.beatmap_md5, replay.beatmap_md5);
        assert_eq!(back.count_miss, 1);
        assert_eq!(back.mods.rate, 1.5);
        assert!(back.mods.hidden);
        assert_eq!(back.frames.len(), 100);
        assert_eq!(back.frames[50], replay.frames[50]);
        assert_eq!(back.rng_seed, Some(1234));
        assert_eq!(back.timestamp, 1_700_000_000);
        assert_eq!(back.online_id, 42);
        assert_eq!(back.life_bar.len(), 2);
    }

    #[test]
    fn grade_and_accuracy() {
        let r = sample();
        assert!((r.accuracy() - (3000.0 + 200.0 + 50.0) / 4200.0).abs() < 1e-9);
        assert_eq!(r.grade(), "C");
    }

    #[test]
    fn parses_official_test_replays_if_present() {
        // These lazer test replays are taiko/mania, but exercise the header + LZMA paths.
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../official_repos/osu/osu.Game.Tests/Resources/Replays");
        let Ok(entries) = std::fs::read_dir(&dir) else { return };
        for e in entries.flatten() {
            let r = Replay::load(&e.path()).unwrap();
            assert!(!r.frames.is_empty(), "{:?}", e.path());
        }
    }
}

//! Legacy mod bitflags plus the subset of lazer mod settings that affect playback/judgement.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyMods(pub u32);

impl LegacyMods {
    pub const NO_FAIL: u32 = 1 << 0;
    pub const EASY: u32 = 1 << 1;
    pub const TOUCH_DEVICE: u32 = 1 << 2;
    pub const HIDDEN: u32 = 1 << 3;
    pub const HARD_ROCK: u32 = 1 << 4;
    pub const SUDDEN_DEATH: u32 = 1 << 5;
    pub const DOUBLE_TIME: u32 = 1 << 6;
    pub const RELAX: u32 = 1 << 7;
    pub const HALF_TIME: u32 = 1 << 8;
    pub const NIGHTCORE: u32 = 1 << 9;
    pub const FLASHLIGHT: u32 = 1 << 10;
    pub const AUTOPLAY: u32 = 1 << 11;
    pub const SPUN_OUT: u32 = 1 << 12;
    pub const AUTOPILOT: u32 = 1 << 13;
    pub const PERFECT: u32 = 1 << 14;
    pub const CINEMA: u32 = 1 << 22;
    pub const SCORE_V2: u32 = 1 << 29;
    pub const MIRROR: u32 = 1 << 30;

    pub fn has(self, flag: u32) -> bool {
        self.0 & flag != 0
    }

    /// Human readable acronyms, e.g. `["HD", "DT"]` (NC implies DT and PF implies SD, so those are collapsed).
    pub fn acronyms(self) -> Vec<&'static str> {
        const TABLE: &[(u32, &str)] = &[
            (LegacyMods::EASY, "EZ"),
            (LegacyMods::NO_FAIL, "NF"),
            (LegacyMods::HALF_TIME, "HT"),
            (LegacyMods::HARD_ROCK, "HR"),
            (LegacyMods::SUDDEN_DEATH, "SD"),
            (LegacyMods::PERFECT, "PF"),
            (LegacyMods::DOUBLE_TIME, "DT"),
            (LegacyMods::NIGHTCORE, "NC"),
            (LegacyMods::HIDDEN, "HD"),
            (LegacyMods::FLASHLIGHT, "FL"),
            (LegacyMods::RELAX, "RX"),
            (LegacyMods::AUTOPILOT, "AP"),
            (LegacyMods::SPUN_OUT, "SO"),
            (LegacyMods::AUTOPLAY, "AT"),
            (LegacyMods::CINEMA, "CN"),
            (LegacyMods::TOUCH_DEVICE, "TD"),
            (LegacyMods::SCORE_V2, "V2"),
            (LegacyMods::MIRROR, "MR"),
        ];
        let mut out = Vec::new();
        for &(flag, name) in TABLE {
            if !self.has(flag) {
                continue;
            }
            if name == "DT" && self.has(Self::NIGHTCORE) {
                continue;
            }
            if name == "SD" && self.has(Self::PERFECT) {
                continue;
            }
            out.push(name);
        }
        out
    }
}

/// Difficulty Adjust overrides (lazer "DA" mod).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DifficultyAdjust {
    pub circle_size: Option<f32>,
    pub approach_rate: Option<f32>,
    pub overall_difficulty: Option<f32>,
    pub drain_rate: Option<f32>,
}

/// The effective mod configuration of a replay, combining legacy bits and lazer settings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModSet {
    pub legacy: LegacyMods,
    /// Acronyms in display order (from lazer data when available).
    pub acronyms: Vec<String>,
    /// Gameplay rate (1.5 for DT/NC unless customised, 0.75 for HT/DC).
    pub rate: f64,
    pub difficulty_adjust: Option<DifficultyAdjust>,
    pub hard_rock: bool,
    pub easy: bool,
    pub hidden: bool,
    pub flashlight: bool,
    pub relax: bool,
    pub autopilot: bool,
    /// Lazer "Classic" mod present (or implied for stable replays).
    pub classic: bool,
}

impl ModSet {
    pub fn from_legacy(legacy: LegacyMods) -> Self {
        let rate = if legacy.has(LegacyMods::DOUBLE_TIME) || legacy.has(LegacyMods::NIGHTCORE) {
            1.5
        } else if legacy.has(LegacyMods::HALF_TIME) {
            0.75
        } else {
            1.0
        };
        Self {
            legacy,
            acronyms: legacy.acronyms().into_iter().map(String::from).collect(),
            rate,
            difficulty_adjust: None,
            hard_rock: legacy.has(LegacyMods::HARD_ROCK),
            easy: legacy.has(LegacyMods::EASY),
            hidden: legacy.has(LegacyMods::HIDDEN),
            flashlight: legacy.has(LegacyMods::FLASHLIGHT),
            relax: legacy.has(LegacyMods::RELAX),
            autopilot: legacy.has(LegacyMods::AUTOPILOT),
            classic: true,
        }
    }

    /// Applies lazer's JSON mod list (from the replay's extra score info), which supersedes the legacy bits.
    pub fn apply_lazer_mods(&mut self, mods: &[serde_json::Value]) {
        let mut acronyms = Vec::new();
        let mut rate = 1.0;
        let mut da = None;
        let (mut hr, mut ez, mut hd, mut fl, mut rx, mut ap, mut cl) = (false, false, false, false, false, false, false);
        for m in mods {
            let Some(acronym) = m.get("acronym").and_then(|a| a.as_str()) else { continue };
            let settings = m.get("settings");
            let setting = |key: &str| settings.and_then(|s| s.get(key)).and_then(|v| v.as_f64());
            match acronym {
                "DT" | "NC" => rate = setting("speed_change").unwrap_or(1.5),
                "HT" | "DC" => rate = setting("speed_change").unwrap_or(0.75),
                "HR" => hr = true,
                "EZ" => ez = true,
                "HD" => hd = true,
                "FL" => fl = true,
                "RX" => rx = true,
                "AP" => ap = true,
                "CL" => cl = true,
                "DA" => {
                    da = Some(DifficultyAdjust {
                        circle_size: setting("circle_size").map(|v| v as f32),
                        approach_rate: setting("approach_rate").map(|v| v as f32),
                        overall_difficulty: setting("overall_difficulty").map(|v| v as f32),
                        drain_rate: setting("drain_rate").map(|v| v as f32),
                    })
                }
                _ => {}
            }
            let label = match (acronym, setting("speed_change")) {
                ("DT" | "NC" | "HT" | "DC", Some(s)) => format!("{acronym} ({s:.2}x)"),
                _ => acronym.to_string(),
            };
            acronyms.push(label);
        }
        self.acronyms = acronyms;
        self.rate = rate;
        self.difficulty_adjust = da;
        self.hard_rock = hr;
        self.easy = ez;
        self.hidden = hd;
        self.flashlight = fl;
        self.relax = rx;
        self.autopilot = ap;
        self.classic = cl;
    }

    pub fn display(&self) -> String {
        if self.acronyms.is_empty() { "No mods".to_string() } else { self.acronyms.join(" ") }
    }
}

//! Rule-based, actionable observations derived from an [`Analysis`].

use super::judge::{Judgement, MissReason};
use super::stats::{Analysis, Insight, MistakeKind, Pattern, Severity};
use crate::osu::beatmap::{NestedKind, ObjectKind, PlayableBeatmap};
use crate::osu::osr::Replay;

fn insight(severity: Severity, title: impl Into<String>, detail: impl Into<String>, times: Vec<f64>) -> Insight {
    Insight { severity, title: title.into(), detail: detail.into(), times }
}

pub fn generate(a: &Analysis, map: &PlayableBeatmap, replay: &Replay) -> Vec<Insight> {
    let mut out = Vec::new();
    let d = map.difficulty;
    let rate = replay.mods.rate;
    let objs = &map.objects;

    // --- Simulation sanity ------------------------------------------------------------------
    if !a.sim_matches_replay && replay.total_hits() > 0 {
        let c = a.sim.counts;
        out.push(insight(
            Severity::Info,
            "Simulated judgements differ slightly from the replay",
            format!(
                "Replay: {}/{}/{}/{} (300/100/50/miss), re-simulated: {}/{}/{}/{}. Analysis uses the re-simulated results{}.",
                replay.count_300,
                replay.count_100,
                replay.count_50,
                replay.count_miss,
                c.n300,
                c.n100,
                c.n50,
                c.miss,
                if replay.is_lazer && !replay.mods.classic { " (lazer scoring without the Classic mod differs from stable rules)" } else { "" }
            ),
            vec![],
        ));
    }

    // --- Timing bias ----------------------------------------------------------------------
    let t = &a.timing;
    if t.count >= 20 {
        let real_mean = t.mean / rate;
        if real_mean.abs() >= 5.0 && real_mean.abs() > t.stddev / rate * 0.25 {
            let dir = if real_mean < 0.0 { "early" } else { "late" };
            out.push(insight(
                Severity::Warning,
                format!("You hit {:.1}ms {dir} on average", real_mean.abs()),
                format!(
                    "{} of {} hits were {dir}. If you see this bias on most maps, your audio offset is likely off by about {:.0}ms. \
                     osu!lazer can calibrate it from a play (the beatmap offset control on the results screen). \
                     On single maps it can also mean you're rushing or dragging the rhythm.",
                    if real_mean < 0.0 { t.early } else { t.late },
                    t.count,
                    real_mean.abs()
                ),
                vec![],
            ));
        } else if t.count >= 50 {
            out.push(insight(Severity::Good, "Timing is well centred", format!("Average error {:+.1}ms, so your offset looks right.", real_mean), vec![]));
        }
    }

    // --- Fatigue ---------------------------------------------------------------------------
    if a.sections.len() == 4 {
        let first = &a.sections[0].timing;
        let last = &a.sections[3].timing;
        if first.count >= 15 && last.count >= 15 && last.ur > first.ur * 1.2 {
            out.push(insight(
                Severity::Warning,
                "Accuracy drops towards the end",
                format!(
                    "UR went from {:.0} in the first quarter to {:.0} in the last ({:+.0}%). This usually points to stamina or focus. \
                     Practising longer maps, or just staying relaxed through the second half, helps.",
                    first.ur,
                    last.ur,
                    (last.ur / first.ur - 1.0) * 100.0
                ),
                vec![a.sections[3].start],
            ));
        }
        let worst = a.sections.iter().max_by_key(|s| s.misses).unwrap();
        if worst.misses >= 3 && worst.misses * 2 > a.sim.counts.miss as usize {
            out.push(insight(
                Severity::Info,
                "Most misses come from one part of the map",
                format!(
                    "{} of {} misses happened between {} and {}. Practise that section on its own (e.g. with lazer's practice mode or a skip).",
                    worst.misses,
                    a.sim.counts.miss,
                    fmt_time(worst.start),
                    fmt_time(worst.end)
                ),
                vec![worst.start],
            ));
        }
    }

    // --- Miss breakdown -------------------------------------------------------------------------
    let mut aim = vec![];
    let mut early = vec![];
    let mut notelock = vec![];
    let mut noclick = vec![];
    for r in &a.sim.results {
        match r.miss_reason {
            Some(MissReason::Aim { .. }) if r.judgement == Judgement::Miss => aim.push(objs[r.index].start_time),
            Some(MissReason::TooEarly { .. }) => early.push(objs[r.index].start_time),
            Some(MissReason::Notelock { .. }) => notelock.push(objs[r.index].start_time),
            Some(MissReason::NoClick) if r.judgement == Judgement::Miss => noclick.push(objs[r.index].start_time),
            _ => {}
        }
    }
    if !aim.is_empty() {
        out.push(insight(
            Severity::Warning,
            format!("{} aim miss{}", aim.len(), if aim.len() == 1 { "" } else { "es" }),
            "You clicked on time, but the cursor wasn't on the circle. Open them on the Main tab: the hit scatter and cursor trail show which way you missed.",
            aim.clone(),
        ));
    }
    if !early.is_empty() {
        out.push(insight(
            Severity::Warning,
            format!("{} miss{} from clicking too early", early.len(), if early.len() == 1 { "" } else { "es" }),
            "These clicks were on the circle but before the 50 window opened, so osu! counted them as misses. This often happens when you read a gap as shorter than it is.",
            early.clone(),
        ));
    }
    let notelock_clicks = a.sim.counts.notelocks as usize;
    if notelock_clicks > 0 {
        let times: Vec<f64> = a.sim.clicks.iter().filter(|c| matches!(c.outcome, super::judge::ClickOutcome::Notelocked(_))).map(|c| c.time).collect();
        out.push(insight(
            if notelock.is_empty() { Severity::Info } else { Severity::Warning },
            format!(
                "{} click{} ignored by notelock ({} note{} missed because of it)",
                notelock_clicks,
                if notelock_clicks == 1 { "" } else { "s" },
                notelock.len(),
                if notelock.len() == 1 { "" } else { "s" }
            ),
            "You clicked a note while an earlier one was still waiting to be hit. osu! ignores those clicks, so it's usually a reading or rhythm mistake: the earlier note was skipped or hit late.",
            times,
        ));
    }
    if !noclick.is_empty() && noclick.len() >= aim.len() {
        out.push(insight(
            Severity::Info,
            format!("{} note{} never clicked", noclick.len(), if noclick.len() == 1 { "" } else { "s" }),
            "There was no click within the hit window. Check whether these come after sliders or in rhythm changes you may have misread.",
            noclick.clone(),
        ));
    }

    // --- Slider handling ------------------------------------------------------------------------
    let breaks: Vec<f64> = a.mistakes.iter().filter(|m| m.kind == MistakeKind::SliderBreak).map(|m| m.time).collect();
    let ends: Vec<f64> = a.mistakes.iter().filter(|m| m.kind == MistakeKind::SliderEnd).map(|m| m.time).collect();
    if !breaks.is_empty() {
        let mut on_repeat = 0;
        let mut on_tick = 0;
        for r in &a.sim.results {
            if let Some(s) = &r.slider {
                for n in s.nested.iter().filter(|n| !n.hit) {
                    match n.kind {
                        NestedKind::Repeat => on_repeat += 1,
                        NestedKind::Tick => on_tick += 1,
                        _ => {}
                    }
                }
            }
        }
        let hint = if on_repeat > on_tick {
            "Most were on reverse arrows. Follow the ball back after the arrow instead of moving on early."
        } else {
            "Most were on slider ticks. Keep the cursor inside the follow circle for the whole slider and don't release the key early."
        };
        out.push(insight(Severity::Warning, format!("{} slider break{}", breaks.len(), if breaks.len() == 1 { "" } else { "s" }), hint, breaks));
    }
    if ends.len() >= 3 {
        out.push(insight(
            Severity::Info,
            format!("{} slider ends dropped", ends.len()),
            "You left these sliders just before their end check (36ms before the end), which turns 300s into 100s. Stay on the slider a little longer.",
            ends,
        ));
    }

    // --- Aim direction ---------------------------------------------------------------------------
    let jumps = a.patterns.iter().find(|p| p.pattern == Some(Pattern::Jump));
    if let Some(j) = jumps.filter(|j| j.timing.count >= 15) {
        let rel = j.mean_along / d.radius;
        if rel > 0.12 {
            out.push(insight(
                Severity::Info,
                "You overshoot jumps",
                format!(
                    "On jumps, your hits land on average {:.1}px ({:.0}% of the radius) past the centre in the direction you're moving. \
                     Try to stop on the circle rather than flicking through it.",
                    j.mean_along,
                    rel * 100.0
                ),
                vec![],
            ));
        } else if rel < -0.12 {
            out.push(insight(
                Severity::Info,
                "You undershoot jumps",
                format!(
                    "On jumps, your hits land on average {:.1}px short of the centre ({:.0}% of the radius). \
                     This is common with slower aim or a low sensitivity. Commit to the full distance.",
                    -j.mean_along,
                    -rel * 100.0
                ),
                vec![],
            ));
        }
    }
    // Angles: sharp vs wide.
    let sharp = a.angle_buckets.first();
    let wide = a.angle_buckets.last();
    if let (Some(s), Some(w)) = (sharp, wide)
        && s.hits >= 10 && w.hits >= 10 && s.mean_aim_error > w.mean_aim_error * 1.25 {
            out.push(insight(
                Severity::Info,
                "Sharp-angle jumps are your weak spot",
                format!(
                    "Average aim error on sharp angles ({}) is {:.1}px, compared with {:.1}px on wide angles ({}). Practise back-and-forth jump maps.",
                    s.label, s.mean_aim_error, w.mean_aim_error, w.label
                ),
                vec![],
            ));
        }

    // --- Streams & tapping --------------------------------------------------------------------
    if let Some(alt) = a.keys.stream_alternation
        && alt < 0.6 {
            out.push(insight(
                Severity::Info,
                "You mostly single-tap fast sections",
                format!(
                    "Only {:.0}% of consecutive stream notes used alternating keys. Alternating spreads the work across two fingers and \
                     usually makes long streams steadier.",
                    alt * 100.0
                ),
                vec![],
            ));
        }
    let stream = a.patterns.iter().find(|p| p.pattern == Some(Pattern::Stream));
    if let Some(st) = stream.filter(|s| s.timing.count >= 20) {
        if st.timing.ur > a.timing.ur * 1.25 && a.timing.ur > 0.0 {
            out.push(insight(
                Severity::Warning,
                "Streams are less accurate than the rest of the map",
                format!("UR in streams is {:.0}, versus {:.0} overall. Practise streams at a lower BPM until the tapping is even.", st.timing.ur, a.timing.ur),
                vec![],
            ));
        }
        if !a.keys.stream_rhythm_errors.is_empty() {
            let mean_rhythm = a.keys.stream_rhythm_errors.iter().sum::<f64>() / a.keys.stream_rhythm_errors.len() as f64;
            if mean_rhythm < -1.5 {
                out.push(insight(
                    Severity::Info,
                    "You rush streams",
                    format!("On average you tap stream notes {:.1}ms closer together than the map, so you speed up through streams.", -mean_rhythm),
                    vec![],
                ));
            } else if mean_rhythm > 1.5 {
                out.push(insight(
                    Severity::Info,
                    "You drag streams",
                    format!("On average you tap stream notes {:.1}ms further apart than the map, so you fall behind through streams.", mean_rhythm),
                    vec![],
                ));
            }
        }
    }

    // --- Timing right after sliders -------------------------------------------------------------
    let after_slider: Vec<f64> = a.hits.iter().filter(|h| h.object > 0 && objs[h.object - 1].kind == ObjectKind::Slider).map(|h| h.error).collect();
    let other: Vec<f64> = a.hits.iter().filter(|h| h.object == 0 || objs[h.object - 1].kind != ObjectKind::Slider).map(|h| h.error).collect();
    if after_slider.len() >= 15 && other.len() >= 15 {
        let m1 = after_slider.iter().sum::<f64>() / after_slider.len() as f64;
        let m2 = other.iter().sum::<f64>() / other.len() as f64;
        if (m1 - m2).abs() > 8.0 {
            out.push(insight(
                Severity::Info,
                format!("You hit notes after sliders {:.0}ms {}", (m1 - m2).abs(), if m1 < m2 { "earlier" } else { "later" }),
                "Notes straight after a slider have a different timing bias from the rest. Listen for the beat at the slider end instead of guessing.",
                vec![],
            ));
        }
    }

    // --- Cursor arrival ------------------------------------------------------------------------
    if let Some(j) = jumps {
        let leads: Vec<f64> = a.hits.iter().filter(|h| h.pattern == Pattern::Jump).filter_map(|h| h.arrival_lead).collect();
        if leads.len() >= 15 && j.timing.count >= 15 {
            let mut sorted = leads.clone();
            sorted.sort_by(|x, y| x.total_cmp(y));
            let median = sorted[sorted.len() / 2];
            if median < 12.0 {
                out.push(insight(
                    Severity::Info,
                    "Your cursor reaches jump notes at the last moment",
                    format!(
                        "On jumps, the cursor is inside the circle for a median of only {:.0}ms before you click, so you're flicking onto notes just as you tap. \
                         Reading the next note earlier gives your aim more margin.",
                        median
                    ),
                    vec![],
                ));
            }
        }
    }

    // --- Stray clicks ---------------------------------------------------------------------------
    if a.keys.stray_clicks >= 10 {
        out.push(insight(
            Severity::Info,
            format!("{} clicks didn't land on any note", a.keys.stray_clicks),
            "Extra taps outside of notes can throw off your rhythm and sometimes cause notelock. Check whether they come in particular sections.",
            vec![],
        ));
    }

    // --- Spinners ---------------------------------------------------------------------------------
    let slow_spins: Vec<f64> = a
        .sim
        .results
        .iter()
        .filter(|r| r.spinner.as_ref().is_some_and(|s| s.required > 0 && s.avg_rpm * rate < 250.0))
        .map(|r| objs[r.index].start_time)
        .collect();
    if !slow_spins.is_empty() {
        out.push(insight(
            Severity::Info,
            "Spinners were slow",
            "Average spin speed was under 250 RPM. Small, even circles near the centre are faster and more consistent.",
            slow_spins,
        ));
    }

    if out.iter().all(|i| i.severity != Severity::Warning) && a.sim.counts.miss == 0 {
        out.push(insight(Severity::Good, "Clean play", "No misses and no major issues detected. Nice!", vec![]));
    }
    out.sort_by(|x, y| y.severity.cmp(&x.severity));
    out
}

pub fn fmt_time(ms: f64) -> String {
    let neg = ms < 0.0;
    let ms = ms.abs();
    let total = (ms / 1000.0) as i64;
    format!("{}{}:{:02}.{:03}", if neg { "-" } else { "" }, total / 60, total % 60, (ms % 1000.0) as i64)
}

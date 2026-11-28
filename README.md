# osu! replay viewer

A desktop app (Rust + egui) for watching osu!standard replays and analysing them in depth, styled after osu!lazer.

Each replay is **re-simulated from its raw input with osu!stable's judgement rules**: hit windows, notelock, stacked-note click pass-through, the slider follow circle, the 36 ms legacy slider end and spinner RPM. That lets the app explain *why* every 100, 50, miss and slider break happened, not just count them.

![Main tab: live replay player with live analysis panels](screenshots/main.png)

> Screenshots show the built-in demo (an original, procedurally generated map and replay), so no copyrighted beatmap content is included.

## Features

### main: live player + live analysis
- **Player (left half)**
  - Hit circles with approach circles, snaking sliders, ticks and repeat arrows.
  - Slider ball with the follow circle, shown only while the replay was actually tracking.
  - Spinners with live RPM and progress, follow points and HD fading.
  - Judgement pop-ups, slider-break markers, and click rings coloured by outcome (hit / notelock / too early / nothing).
  - Cursor trail, future path and raw replay-frame markers.
  - Key overlay (K1/K2/M1/M2 with counts), HP bar, combo, accuracy and a hit error bar.
  - Scroll to zoom and drag to pan to inspect aim up close.
  - Ghost cursors from other replays of the same map.
- **Seek bar**: object density graph with kiai and break shading, plus markers for misses, 100s, 50s, slider breaks and dropped slider ends. Hover for details.
- **Navigation**: play/pause, frame-by-frame stepping, jump to previous/next object or mistake, and speed from 0.1× to 3× (DT/HT rate applied automatically).
- **Live panels (right half)**, configurable:
  - **Live stats**: combo, accuracy, counts, UR so far, notelocks, taps per second, BPM.
  - **Hit scatter**: the last *N* hits relative to the circle centre, optionally rotated so "up" is the direction of travel, which makes overshoot and undershoot obvious.
  - **Timing**: a large hit error meter and a rolling error graph.
  - **Current object**: snap, spacing, angle, pattern, hit error, aim offset, key used, how long the cursor rested on the note, and the miss reason.
  - **Key presses**: a piano roll of every key around the play head against note timings.
  - **Cursor speed** around the play head.
  - **Aim & reading**: overshoot/undershoot strip, cursor arrival lead time, and the speed needed to reach the next note.
  - **Tap rhythm**: your tap intervals against the map's rhythm (rushing or dragging).
  - **Slider & spinner**: cursor-to-ball distance against the follow circle, tick results, and spinner RPM.

<table>
<tr>
<td><img src="screenshots/main-streams.png" alt="Streams with alternating keys"></td>
<td><img src="screenshots/panels-slider.png" alt="Cursor speed, tap rhythm and slider tracking panels"></td>
</tr>
<tr>
<td align="center">Streams with alternating K1/K2, stacked notes and live stats</td>
<td align="center">Cursor speed, tap rhythm, and slider follow-circle tracking</td>
</tr>
</table>

**Zoomed playfield showing a notelock.** The click (orange ring) landed on note 3 while note 1 was still waiting to be hit, so osu! ignored it:

<img src="screenshots/playfield-notelock.png" alt="Zoomed-in playfield showing a notelocked click" width="560">

**Seek bar.** Object density, kiai shading, and markers for misses (red), 100s (green) and 50s (yellow):

![Seek bar with mistake markers and transport controls](screenshots/seekbar.png)

**Live panels**, close up:

<table>
<tr>
<td><img src="screenshots/panel-scatter.png" alt="Hit scatter panel"></td>
<td><img src="screenshots/panel-keys.png" alt="Key press piano roll"></td>
</tr>
<tr>
<td align="center">Hit scatter: recent hits relative to the circle (+ = average)</td>
<td align="center">Key presses against note timing (orange = notelocked click)</td>
</tr>
</table>

![Timing meter and current object details](screenshots/panel-timing-object.png)

### overview: the whole replay
- Results-style header (grade, score, mods, CS/AR/OD/HP with rate-adjusted values, player profile and beatmap cover when the API is available).
- Stat tiles: accuracy, UR (and converted UR), mean error, misses by cause, slider breaks, notelocks, stray clicks, cursor lead time, replay frame rate.
- **"What to work on"**: rule-based tips with jump-to links. Examples:
  - timing bias and offset advice;
  - fatigue (UR rising across the map);
  - aim versus timing misses, and notelocks;
  - slider breaks on reverse arrows versus ticks;
  - overshooting jumps;
  - weak sharp angles;
  - single-tapping streams, rushing or dragging streams;
  - late cursor arrival;
  - slow spinners.
- **Charts** (click to jump): hit errors over time with a rolling mean, error distribution with a normal fit, accuracy and combo, HP, aim scatter, overshoot versus jump distance, cursor speed, taps per second.
- **Tables**: per pattern (streams, bursts, jumps, low spacing, sliders, after pauses), per quarter (fatigue), jumps by distance and angle, key usage and hold times, replay versus re-simulation, and a filterable list of every mistake.

![Overview: grade, stat tiles and improvement tips](screenshots/overview.png)
![Overview charts: hit errors, distribution, accuracy/combo, health, aim scatter, overshoot](screenshots/overview-charts.png)
![Overview tables: patterns, fatigue, jumps by distance and angle, keys, simulation check](screenshots/overview-tables.png)
![Mistakes list with jump-to buttons](screenshots/overview-mistakes.png)

### compare
Load several replays (yours or other players') for side-by-side stats, overlaid hit error distributions, rolling UR, per-note timing on the same map, and ghost cursors in the player.

![Compare tab: two players on the same map](screenshots/compare.png)

Ghost cursors: another player's cursor (labelled) drawn in the player next to your own:

<img src="screenshots/ghosts.png" alt="Ghost cursor of a second replay" width="560">

### settings
Laid out like lazer's settings overlay:
- UI scale, colour scheme hue, custom font;
- volumes, hit sounds, music offset, mod-rate playback;
- cursor size, colour, trail, path and frame markers;
- object and overlay toggles, background dim;
- which panels are visible and in what order, panel columns, scatter history, rolling windows;
- beatmap folders;
- osu! API usage.

<table>
<tr>
<td><img src="screenshots/settings-general.png" alt="General settings"></td>
<td><img src="screenshots/settings-playfield.png" alt="Playfield settings"></td>
</tr>
</table>

## Download

Grab the AppImage from the [Releases](../../releases) page, make it executable and run it:

```bash
chmod +x osu-replay-viewer-*-x86_64.AppImage
./osu-replay-viewer-*-x86_64.AppImage
```

## Using it

```bash
osu-replay-viewer                 # opens the built-in demo
osu-replay-viewer replay.osr ...  # open replays directly
```

Drag `.osr` replays onto the window. The beatmap is found automatically by MD5 from:
1. your **osu!stable Songs folders** (Settings → Beatmaps; music and backgrounds come from here);
2. the **osu!lazer data folder** (beatmaps only; lazer's music can't be matched without its database);
3. `.osz` / `.osu` files you drop onto the window;
4. the **osu! website**, when API credentials are set (the `.osu` file only, never music).

Press **F1** for keyboard shortcuts. The main ones:

| Key | Action |
|---|---|
| Space | play/pause |
| ← / → | step one replay frame |
| Shift + ← / → | previous/next note |
| , / . | previous/next mistake |
| [ / ] | slower/faster |

### osu! API (optional)

Set `OSU_CLIENT_ID` and `OSU_CLIENT_SECRET` from an OAuth application at <https://osu.ppy.sh/home/account/edit>. The app uses the client-credentials grant and follows the API terms of use:
- one request at a time, at least 1.1 s apart and at most 50 per minute (the documented limit is 60/min);
- every response cached on disk, including "not found" results, with long TTLs, so the same map or player is never re-requested;
- exponential backoff on HTTP 429 or 5xx;
- the token cached on disk (mode 0600) until it expires.

It looks up:
- the beatmap by checksum (metadata, star rating, cover);
- the player profile (rank, pp, avatar);
- difficulty attributes for DT/HR/etc.;
- missing `.osu` files.

Request counts are shown in Settings → Online.

## Building

```bash
cargo build --release          # binary at target/release/osu-replay-viewer
cargo test                     # unit tests (format parsing, judgement simulation, analysis)
packaging/build-appimage.sh    # dist/osu-replay-viewer-<version>-x86_64.AppImage
```

Linux needs the ALSA development headers to build (`libasound2-dev` on Debian/Ubuntu).

Developer helpers:
- `cargo run --example inspect -- replay.osr beatmap.osu` prints the analysis in the terminal;
- `ORV_SCREENSHOT=out.png` renders the app, saves a screenshot and exits. It's how the images in `screenshots/` were made. Optional variables:
  - `ORV_TAB`, `ORV_TIME`: page and play-head time;
  - `ORV_SCROLL`: scroll position;
  - `ORV_ZOOM`, `ORV_PAN=x,y`: playfield zoom and pan;
  - `ORV_GHOSTS=1`: show ghost cursors;
  - `ORV_CROP=x,y,w,h`: crop to a region, in points;
  - `ORV_WIDTH`: output width in pixels.

## Accuracy notes

- Each replay is re-judged with the rules it was played under: osu!stable rules for stable replays and lazer replays with the Classic mod, lazer's own rules (slider head accuracy, start-time note lock, slider end leniency, spinner bonus) otherwise. The Overview tab compares the re-simulated counts with the replay's own.
- On a test set of 10 real lazer replays (about 11,000 objects), all 10 match the recorded 300/100/50/miss counts and 9 match max combo. 8 also match ticks, slider ends and spinner bonus exactly; the other two are off by 2 slider ends (and 1 tick). Those last few can't be settled from a replay: it stores frame times rounded to 1 ms and cursor movement at 60 Hz, while the game judged at its full frame rate.
- `cargo run --release --example inspect -- --batch <folder>` prints this comparison for every replay in a folder.
- Only osu!standard replays are supported. Taiko, catch and mania replays are detected and reported.

## Roadmap

Planned work is tracked in the pinned [Roadmap issue](../../issues/24), with one issue per feature grouped into [milestones](../../milestones) by phase.

## Credits & licences

- Gameplay rules and file formats were studied from [ppy/osu](https://github.com/ppy/osu) (MIT) and the API documentation in [ppy/osu-web](https://github.com/ppy/osu-web).
- The visual style is inspired by osu!lazer. lazer's UI font (Torus) needs a commercial licence to redistribute, so **Inter** (SIL Open Font License, `assets/fonts/Inter-OFL.txt`) is bundled instead. If you own Torus, point Settings → General → Custom font at it.
- Not affiliated with ppy Pty Ltd. "osu!" is a trademark of ppy Pty Ltd.

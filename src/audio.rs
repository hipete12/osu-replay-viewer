//! Music + hit-sound playback. The whole track is decoded up-front (symphonia) and played through a
//! cpal stream that follows the app's replay clock, resynchronising when it drifts.

use anyhow::{Context, Result, anyhow};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use parking_lot::Mutex;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

/// Decoded stereo audio.
pub struct Track {
    /// Interleaved stereo samples.
    pub samples: Vec<f32>,
    pub rate: u32,
}

impl Track {
    pub fn frames(&self) -> usize {
        self.samples.len() / 2
    }

    pub fn duration_ms(&self) -> f64 {
        self.frames() as f64 / self.rate as f64 * 1000.0
    }

    /// Peak envelope (0..1) in buckets of `bucket_ms`, for drawing a waveform.
    pub fn envelope(&self, bucket_ms: f64) -> Vec<f32> {
        let per = ((bucket_ms / 1000.0) * self.rate as f64).max(1.0) as usize;
        self.samples
            .chunks(per * 2)
            .map(|c| c.iter().fold(0.0f32, |m, s| m.max(s.abs())))
            .collect()
    }
}

pub fn decode_file(path: &Path) -> Result<Track> {
    use symphonia::core::codecs::audio::AudioDecoderOptions;
    use symphonia::core::errors::Error;
    use symphonia::core::formats::probe::Hint;
    use symphonia::core::formats::{FormatOptions, TrackType};
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;

    let file = std::fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let mut format = symphonia::default::get_probe()
        .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
        .context("unsupported audio format")?;
    let track = format.default_track(TrackType::Audio).ok_or_else(|| anyhow!("no audio track"))?;
    let params = track.codec_params.as_ref().and_then(|p| p.audio()).ok_or_else(|| anyhow!("no audio codec parameters"))?;
    let mut decoder = symphonia::default::get_codecs().make_audio_decoder(params, &AudioDecoderOptions::default())?;
    let track_id = track.id;
    let mut out: Vec<f32> = Vec::new();
    let mut rate = 44100;
    let mut buf: Vec<f32> = Vec::new();
    loop {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            Err(Error::ResetRequired) => break,
            Err(Error::IoError(_)) => break,
            Err(e) => return Err(e.into()),
        };
        if packet.track_id != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(audio) => {
                rate = audio.spec().rate();
                let channels = audio.spec().channels().count().max(1);
                buf.resize(audio.samples_interleaved(), 0.0);
                audio.copy_to_slice_interleaved(&mut buf);
                for frame in buf.chunks(channels) {
                    let l = frame[0];
                    let r = if channels > 1 { frame[1] } else { l };
                    out.push(l);
                    out.push(r);
                }
            }
            Err(Error::DecodeError(_)) => continue,
            Err(e) => return Err(e.into()),
        }
    }
    if out.is_empty() {
        return Err(anyhow!("audio file decoded to no samples"));
    }
    Ok(Track { samples: out, rate })
}

/// A simple drum loop used for the built-in demo map (kick on beats, hat on off-beats).
pub fn synth_demo_track(duration_ms: f64, bpm: f64, offset_ms: f64) -> Track {
    let rate = 44100u32;
    let frames = (duration_ms / 1000.0 * rate as f64) as usize;
    let mut samples = vec![0.0f32; frames * 2];
    let beat = 60000.0 / bpm;
    let mut noise = crate::analysis::synth::Rng::new(99);
    let mut add = |start_ms: f64, len_ms: f64, f: &mut dyn FnMut(f64) -> f32| {
        if start_ms < 0.0 {
            return;
        }
        let s = (start_ms / 1000.0 * rate as f64) as usize;
        let n = (len_ms / 1000.0 * rate as f64) as usize;
        for i in 0..n {
            let idx = (s + i) * 2;
            if idx + 1 >= samples.len() {
                break;
            }
            let v = f(i as f64 / rate as f64);
            samples[idx] += v;
            samples[idx + 1] += v;
        }
    };
    let mut k = 0;
    loop {
        let t = offset_ms + k as f64 * beat;
        if t > duration_ms {
            break;
        }
        // Kick: decaying sine sweep.
        add(t, 180.0, &mut |x| {
            let f = 50.0 + 110.0 * (-x * 30.0).exp();
            ((std::f64::consts::TAU * f * x).sin() * (-x * 14.0).exp() * 0.55) as f32
        });
        // Hat on the off-beat.
        add(t + beat / 2.0, 40.0, &mut |x| ((noise.uniform() * 2.0 - 1.0) * (-x * 120.0).exp() * 0.12) as f32);
        // Accent every bar.
        if k % 4 == 0 {
            add(t, 300.0, &mut |x| ((std::f64::consts::TAU * 440.0 * x).sin() * (-x * 9.0).exp() * 0.08) as f32);
        }
        k += 1;
    }
    Track { samples, rate }
}

struct Voice {
    pos: usize,
    gain: f32,
}

struct Shared {
    track: Mutex<Option<Arc<Track>>>,
    /// Playback position in source frames (f64 bits).
    pos: AtomicU64,
    speed: AtomicU64,
    playing: AtomicBool,
    music_volume: AtomicU32,
    sfx_volume: AtomicU32,
    voices: Mutex<Vec<Voice>>,
    click: Mutex<Vec<f32>>,
}

fn load_f64(a: &AtomicU64) -> f64 {
    f64::from_bits(a.load(Ordering::Relaxed))
}
fn store_f64(a: &AtomicU64, v: f64) {
    a.store(v.to_bits(), Ordering::Relaxed)
}
fn load_f32(a: &AtomicU32) -> f32 {
    f32::from_bits(a.load(Ordering::Relaxed))
}

pub struct AudioEngine {
    stream: Option<cpal::Stream>,
    shared: Arc<Shared>,
    device_rate: u32,
    pub error: Option<String>,
}

impl AudioEngine {
    pub fn new() -> Self {
        let shared = Arc::new(Shared {
            track: Mutex::new(None),
            pos: AtomicU64::new(0f64.to_bits()),
            speed: AtomicU64::new(1f64.to_bits()),
            playing: AtomicBool::new(false),
            music_volume: AtomicU32::new(0.5f32.to_bits()),
            sfx_volume: AtomicU32::new(0.3f32.to_bits()),
            voices: Mutex::new(Vec::new()),
            click: Mutex::new(Vec::new()),
        });
        let mut engine = Self { stream: None, shared, device_rate: 44100, error: None };
        if let Err(e) = engine.start() {
            log::warn!("audio unavailable: {e:#}");
            engine.error = Some(format!("{e:#}"));
        }
        engine
    }

    fn start(&mut self) -> Result<()> {
        let host = cpal::default_host();
        let device = host.default_output_device().ok_or_else(|| anyhow!("no audio output device"))?;
        let supported = device.default_output_config()?;
        let format = supported.sample_format();
        let config = supported.config();
        self.device_rate = config.sample_rate;
        *self.shared.click.lock() = make_click(self.device_rate);
        let stream = match format {
            cpal::SampleFormat::F32 => build::<f32>(&device, config, self.shared.clone())?,
            cpal::SampleFormat::I16 => build::<i16>(&device, config, self.shared.clone())?,
            cpal::SampleFormat::U16 => build::<u16>(&device, config, self.shared.clone())?,
            cpal::SampleFormat::I32 => build::<i32>(&device, config, self.shared.clone())?,
            other => return Err(anyhow!("unsupported sample format {other:?}")),
        };
        stream.play()?;
        self.stream = Some(stream);
        Ok(())
    }

    pub fn available(&self) -> bool {
        self.stream.is_some()
    }

    pub fn set_track(&self, track: Option<Arc<Track>>) {
        *self.shared.track.lock() = track;
        self.shared.playing.store(false, Ordering::Relaxed);
    }

    pub fn has_track(&self) -> bool {
        self.shared.track.lock().is_some()
    }

    pub fn set_volumes(&self, music: f32, sfx: f32) {
        self.shared.music_volume.store(music.to_bits(), Ordering::Relaxed);
        self.shared.sfx_volume.store(sfx.to_bits(), Ordering::Relaxed);
    }

    /// Keeps the audio aligned with the replay clock. `audio_ms` is the desired track position.
    pub fn sync(&self, audio_ms: f64, playing: bool, speed: f64) {
        let rate = match self.shared.track.lock().as_ref() {
            Some(t) => t.rate as f64,
            None => return,
        };
        store_f64(&self.shared.speed, speed);
        let target = audio_ms / 1000.0 * rate;
        let current = load_f64(&self.shared.pos);
        let drift_ms = (current - target).abs() / rate * 1000.0;
        if !playing || drift_ms > 35.0 {
            store_f64(&self.shared.pos, target);
        }
        self.shared.playing.store(playing && audio_ms >= -5.0, Ordering::Relaxed);
        if !playing {
            self.shared.voices.lock().clear();
        }
    }

    pub fn play_hit(&self, gain: f32) {
        if self.stream.is_some() {
            let mut v = self.shared.voices.lock();
            if v.len() < 16 {
                v.push(Voice { pos: 0, gain });
            }
        }
    }
}

impl Default for AudioEngine {
    fn default() -> Self {
        Self::new()
    }
}

fn make_click(rate: u32) -> Vec<f32> {
    let n = (rate as f64 * 0.045) as usize;
    let mut rng = crate::analysis::synth::Rng::new(3);
    (0..n)
        .map(|i| {
            let x = i as f64 / rate as f64;
            let tone = (std::f64::consts::TAU * 1850.0 * x).sin() * 0.6 + (std::f64::consts::TAU * 920.0 * x).sin() * 0.3;
            let noise = (rng.uniform() * 2.0 - 1.0) * 0.25;
            ((tone + noise) * (-x * 90.0).exp()) as f32
        })
        .collect()
}

fn build<T>(device: &cpal::Device, config: cpal::StreamConfig, shared: Arc<Shared>) -> Result<cpal::Stream>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = config.channels as usize;
    let device_rate = config.sample_rate as f64;
    let stream = device.build_output_stream::<T, _, _>(
        config,
        move |data: &mut [T], _| {
            let track_guard = shared.track.try_lock();
            let track = track_guard.as_ref().and_then(|t| t.as_ref().cloned());
            drop(track_guard);
            let playing = shared.playing.load(Ordering::Relaxed);
            let speed = load_f64(&shared.speed);
            let mvol = load_f32(&shared.music_volume);
            let svol = load_f32(&shared.sfx_volume);
            let start_bits = shared.pos.load(Ordering::Relaxed);
            let mut pos = f64::from_bits(start_bits);
            let mut voices = shared.voices.try_lock();
            let click = shared.click.try_lock();
            for frame in data.chunks_mut(channels) {
                let (mut l, mut r) = (0.0f32, 0.0f32);
                if let (true, Some(t)) = (playing, track.as_ref()) {
                    let step = speed * t.rate as f64 / device_rate;
                    if pos >= 0.0 {
                        let i = pos as usize;
                        if i + 1 < t.frames() {
                            let f = (pos - i as f64) as f32;
                            l = t.samples[i * 2] * (1.0 - f) + t.samples[i * 2 + 2] * f;
                            r = t.samples[i * 2 + 1] * (1.0 - f) + t.samples[i * 2 + 3] * f;
                        }
                    }
                    l *= mvol;
                    r *= mvol;
                    pos += step;
                }
                if let (Some(vs), Some(c)) = (voices.as_mut(), click.as_ref()) {
                    for v in vs.iter_mut() {
                        if let Some(s) = c.get(v.pos) {
                            l += s * v.gain * svol;
                            r += s * v.gain * svol;
                        }
                        v.pos += 1;
                    }
                }
                let (l, r) = (l.clamp(-1.0, 1.0), r.clamp(-1.0, 1.0));
                for (ch, out) in frame.iter_mut().enumerate() {
                    let v = match ch {
                        0 => l,
                        1 => r,
                        _ => 0.0,
                    };
                    *out = T::from_sample(v);
                }
            }
            if let (Some(vs), Some(c)) = (voices.as_mut(), click.as_ref()) {
                let len = c.len();
                vs.retain(|v| v.pos < len);
            }
            if playing {
                // Only publish the advanced position if nobody repositioned us meanwhile.
                let _ = shared.pos.compare_exchange(start_bits, pos.to_bits(), Ordering::Relaxed, Ordering::Relaxed);
            }
        },
        |e| log::warn!("audio stream error: {e}"),
        None,
    )?;
    Ok(stream)
}

//! Playing a decoded sound in the window, on the default output device
//! through `cpal` (ALSA or PipeWire on Linux).
//!
//! The sound is held whole in memory and pulled by the device's callback,
//! a frame at a time: its channels mapped onto the device's and its rate
//! converted ([`resample`]). Play, pause, stop and seek only set shared
//! flags and the frame to play next; the callback never waits on the
//! window. The stream lives on a thread of its own (a `cpal` stream may
//! not move between threads), opened the first time something plays.
//!
//! Without an output device (a headless run, a machine without sound) the
//! player keeps time silently, so the controls behave the same.

mod resample;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, StreamConfig};
use vg_content::audio::Sound;

use resample::{Resampler, map_channels};

/// How long opening the device may take before the player goes silent.
const OPEN_TIMEOUT: Duration = Duration::from_secs(3);

/// A decoded sound: interleaved samples.
struct Clip {
    samples: Vec<i16>,
    channels: usize,
    rate: u32,
}

impl Clip {
    fn frames(&self) -> u64 {
        (self.samples.len() / self.channels.max(1)) as u64
    }

    /// Frame `frame` as samples in [-1, 1].
    fn frame(&self, frame: u64, into: &mut Vec<f32>) {
        let start = frame as usize * self.channels;
        into.clear();
        into.extend(
            self.samples[start..start + self.channels]
                .iter()
                .map(|&s| f32::from(s) / 32768.0),
        );
    }
}

/// What the window and the device's callback share.
#[derive(Default)]
struct Shared {
    clip: Mutex<Option<Arc<Clip>>>,
    /// The next source frame to play.
    frame: AtomicU64,
    playing: AtomicBool,
    /// The callback takes the clip again and restarts its resampling (a
    /// new sound, or a seek).
    restart: AtomicBool,
    /// The player is gone: the stream's thread ends.
    closed: AtomicBool,
}

/// Where the sound goes.
enum Output {
    /// Nothing has played yet.
    Unopened,
    /// The device's stream, on its thread.
    Device(std::thread::Thread),
    /// No device: time is kept by the clock alone.
    Silent,
}

/// The window's player: one sound at a time.
pub struct Player {
    shared: Arc<Shared>,
    output: Output,
    /// For the silent clock: when playing (re)started, and from which frame.
    started: Option<(Instant, u64)>,
}

impl Default for Player {
    fn default() -> Player {
        Player {
            shared: Arc::default(),
            output: Output::Unopened,
            started: None,
        }
    }
}

impl Player {
    /// Plays `sound` from its start, in place of what was loaded; the
    /// output it goes to, for the status line.
    pub fn load(&mut self, sound: Sound) -> &'static str {
        if matches!(self.output, Output::Unopened) {
            self.output = open(&self.shared);
        }
        let clip = Clip {
            channels: usize::from(sound.channels.max(1)),
            rate: sound.rate.max(1),
            samples: sound.samples,
        };
        *self
            .shared
            .clip
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Arc::new(clip));
        self.shared.frame.store(0, Ordering::Relaxed);
        self.shared.restart.store(true, Ordering::Release);
        self.resume();
        match self.output {
            Output::Device(_) => "playing",
            _ => "no audio output: playing silently",
        }
    }

    /// Whether a sound is loaded.
    pub fn loaded(&self) -> bool {
        self.clip().is_some()
    }

    /// Whether the sound is playing (not paused, stopped or at its end).
    pub fn playing(&mut self) -> bool {
        self.position();
        self.shared.playing.load(Ordering::Acquire)
    }

    pub fn resume(&mut self) {
        if self.position() >= self.duration() {
            self.seek(0.0);
        }
        self.started = Some((Instant::now(), self.shared.frame.load(Ordering::Relaxed)));
        self.shared.playing.store(true, Ordering::Release);
    }

    pub fn pause(&mut self) {
        let frame = self.frame_now();
        self.shared.playing.store(false, Ordering::Release);
        self.started = None;
        self.shared.frame.store(frame, Ordering::Relaxed);
    }

    /// Pauses and goes back to the start.
    pub fn stop(&mut self) {
        self.pause();
        self.seek(0.0);
    }

    /// Goes to `seconds` into the sound.
    pub fn seek(&mut self, seconds: f64) {
        let Some(clip) = self.clip() else { return };
        let frame = ((seconds.max(0.0) * f64::from(clip.rate)) as u64).min(clip.frames());
        self.shared.frame.store(frame, Ordering::Relaxed);
        self.shared.restart.store(true, Ordering::Release);
        if self.started.is_some() {
            self.started = Some((Instant::now(), frame));
        }
    }

    /// Where playing is, in seconds; at the end, playing stops.
    pub fn position(&mut self) -> f64 {
        let Some(clip) = self.clip() else { return 0.0 };
        let frame = self.frame_now();
        if frame >= clip.frames() && matches!(self.output, Output::Silent) {
            self.shared.playing.store(false, Ordering::Release);
            self.started = None;
            self.shared.frame.store(clip.frames(), Ordering::Relaxed);
        }
        frame.min(clip.frames()) as f64 / f64::from(clip.rate)
    }

    /// The sound's length, in seconds.
    pub fn duration(&self) -> f64 {
        self.clip()
            .map_or(0.0, |clip| clip.frames() as f64 / f64::from(clip.rate))
    }

    fn clip(&self) -> Option<Arc<Clip>> {
        self.shared
            .clip
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// The frame playing now: the callback's, or the silent clock's.
    fn frame_now(&self) -> u64 {
        let stored = self.shared.frame.load(Ordering::Relaxed);
        match (&self.output, self.started, self.clip()) {
            (Output::Device(_), ..) | (_, None, _) | (_, _, None) => stored,
            (_, Some((since, from)), Some(clip)) => {
                from + (since.elapsed().as_secs_f64() * f64::from(clip.rate)) as u64
            }
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.shared.closed.store(true, Ordering::Release);
        if let Output::Device(thread) = &self.output {
            thread.unpark();
        }
    }
}

/// Opens the default output device on a thread that keeps its stream;
/// silent when there is none.
fn open(shared: &Arc<Shared>) -> Output {
    let (ready, opened) = std::sync::mpsc::channel();
    let shared = Arc::clone(shared);
    let spawned = std::thread::Builder::new()
        .name("audio output".into())
        .spawn(move || match start(&shared) {
            Ok(stream) => {
                let _ = ready.send(true);
                while !shared.closed.load(Ordering::Acquire) {
                    std::thread::park();
                }
                drop(stream);
            }
            Err(_) => {
                let _ = ready.send(false);
            }
        });
    let Ok(handle) = spawned else {
        return Output::Silent;
    };
    match opened.recv_timeout(OPEN_TIMEOUT) {
        Ok(true) => Output::Device(handle.thread().clone()),
        _ => Output::Silent,
    }
}

/// The playing stream on the default device.
fn start(shared: &Arc<Shared>) -> Result<cpal::Stream, Box<dyn std::error::Error>> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or("no default output device")?;
    let supported = device.default_output_config()?;
    let format = supported.sample_format();
    let config: StreamConfig = supported.into();
    let render = Render::new(
        Arc::clone(shared),
        usize::from(config.channels),
        config.sample_rate,
    );
    let stream = match format {
        // One arm per sample format the device may want.
        SampleFormat::F32 => build::<f32>(&device, &config, render)?,
        SampleFormat::I16 => build::<i16>(&device, &config, render)?,
        SampleFormat::I32 => build::<i32>(&device, &config, render)?,
        SampleFormat::U16 => build::<u16>(&device, &config, render)?,
        other => return Err(format!("device sample format {other:?} not supported").into()),
    };
    stream.play()?;
    Ok(stream)
}

/// A stream of device samples of type `T`, rendered as `f32`.
fn build<T>(
    device: &cpal::Device,
    config: &StreamConfig,
    mut render: Render,
) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample + FromSample<f32>,
{
    let mut scratch: Vec<f32> = Vec::new();
    let callback = move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
        scratch.resize(out.len(), 0.0);
        render.fill(&mut scratch);
        for (sample, &value) in out.iter_mut().zip(&scratch) {
            *sample = T::from_sample(value);
        }
    };
    // A stream error leaves the sound silent; there is no one to tell.
    device.build_output_stream(*config, callback, |_| {}, None)
}

/// The callback's side: the clip it plays and its resampling.
struct Render {
    shared: Arc<Shared>,
    channels: usize,
    rate: u32,
    clip: Option<(Arc<Clip>, Resampler)>,
    /// A source frame, and the same mapped onto the device's channels.
    source: Vec<f32>,
    mapped: Vec<f32>,
}

impl Render {
    fn new(shared: Arc<Shared>, channels: usize, rate: u32) -> Render {
        shared.restart.store(true, Ordering::Release);
        Render {
            shared,
            channels,
            rate,
            clip: None,
            source: Vec::new(),
            mapped: Vec::new(),
        }
    }

    /// Fills `out` (interleaved device frames); silence when nothing plays.
    fn fill(&mut self, out: &mut [f32]) {
        out.fill(0.0);
        if self.shared.restart.load(Ordering::Acquire) && !self.take_clip() {
            return;
        }
        if !self.shared.playing.load(Ordering::Acquire) {
            return;
        }
        let Some((clip, resampler)) = self.clip.as_mut() else {
            return;
        };
        let from = self.shared.frame.load(Ordering::Relaxed);
        let (mut next, frames, channels) = (from, clip.frames(), self.channels);
        let (source, mapped) = (&mut self.source, &mut self.mapped);
        let made = resampler.process(out, |frame: &mut [f32]| {
            if next >= frames {
                return false;
            }
            clip.frame(next, source);
            mapped.clear();
            map_channels(source, clip.channels, channels, mapped);
            frame.copy_from_slice(mapped);
            next += 1;
            true
        });
        // A seek in the meantime wins over where this call got to.
        let _ =
            self.shared
                .frame
                .compare_exchange(from, next, Ordering::Relaxed, Ordering::Relaxed);
        if made * channels < out.len() {
            self.shared.playing.store(false, Ordering::Release);
        }
    }

    /// Takes the shared clip and starts its resampling afresh; false when
    /// the window holds the clip just now (tried again next time).
    fn take_clip(&mut self) -> bool {
        let Ok(clip) = self.shared.clip.try_lock() else {
            return false;
        };
        self.clip = clip.as_ref().map(|clip| {
            (
                Arc::clone(clip),
                Resampler::new(self.channels, clip.rate, self.rate),
            )
        });
        self.shared.restart.store(false, Ordering::Release);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp(frames: usize, channels: u16) -> Sound {
        let samples = (0..frames * usize::from(channels))
            .map(|k| (k / usize::from(channels) * 64) as i16)
            .collect();
        Sound {
            rate: 48_000,
            channels,
            samples,
        }
    }

    /// A player that found no device, and a callback on its shared state.
    fn silent_with_render(sound: Sound, device_channels: usize) -> (Player, Render) {
        let mut player = Player {
            shared: Arc::default(),
            output: Output::Silent,
            started: None,
        };
        player.load(sound);
        let render = Render::new(Arc::clone(&player.shared), device_channels, 48_000);
        (player, render)
    }

    #[test]
    fn the_callback_plays_the_sound_through_to_its_end() {
        let (player, mut render) = silent_with_render(ramp(100, 1), 2);
        let mut out = vec![1.0f32; 2 * 64];
        render.fill(&mut out);
        // Mono onto both channels, three frames behind (the interpolation's
        // history), a ramp interpolating exactly.
        let expected = |frame: usize| (frame as f32 - 3.0).max(0.0) * 64.0 / 32768.0;
        assert!((out[2 * 10] - expected(10)).abs() < 1e-6 && out[2 * 10] == out[2 * 10 + 1]);
        assert!(player.shared.playing.load(Ordering::Relaxed));
        render.fill(&mut out);
        assert!(
            !player.shared.playing.load(Ordering::Relaxed),
            "the end stops it"
        );
        assert_eq!(player.shared.frame.load(Ordering::Relaxed), 100);
    }

    #[test]
    fn a_seek_restarts_the_callback_there_and_pause_silences_it() {
        let (mut player, mut render) = silent_with_render(ramp(48_000, 2), 2);
        let mut out = vec![0.0f32; 2 * 32];
        render.fill(&mut out);
        player.seek(0.5);
        assert_eq!(player.shared.frame.load(Ordering::Relaxed), 24_000);
        render.fill(&mut out);
        // A fresh resampler takes one source frame fewer than it makes.
        assert_eq!(player.shared.frame.load(Ordering::Relaxed), 24_000 + 31);
        player.pause();
        render.fill(&mut out);
        assert!(out.iter().all(|&sample| sample == 0.0));
    }

    #[test]
    fn a_player_with_nothing_loaded_is_idle() {
        let mut player = Player {
            shared: Arc::default(),
            output: Output::Silent,
            started: None,
        };
        assert!(!player.playing() && !player.loaded());
        player.stop();
        player.seek(3.0);
        assert_eq!((player.position(), player.duration()), (0.0, 0.0));
    }

    #[test]
    fn the_silent_clock_keeps_time_and_stops_at_the_end() {
        let mut player = Player {
            shared: Arc::default(),
            output: Output::Silent,
            started: None,
        };
        assert_eq!(player.position(), 0.0);
        player.load(ramp(480, 2));
        assert!((player.duration() - 0.01).abs() < 1e-9);
        player.pause();
        player.seek(0.005);
        assert!((player.position() - 0.005).abs() < 1e-9);
        player.resume();
        std::thread::sleep(Duration::from_millis(20));
        assert!(!player.playing(), "past its 10 ms");
        assert!((player.position() - 0.01).abs() < 1e-9);
        player.resume();
        assert!(
            player.playing() && player.position() < 0.005,
            "playing again from the start"
        );
    }
}

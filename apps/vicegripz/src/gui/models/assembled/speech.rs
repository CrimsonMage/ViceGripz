//! Speech on the character shown: a spoken line of the dump's dialogue
//! banks played on the window's audio output, its face clip
//! (`vg_content::speech`) driving the face at the sound's own time.
//!
//! The sound's clock is the master: the clip is sampled at the player's
//! position, and once the sound has ended by the wall clock from there.
//! How the line is laid over the face follows the title's executable as
//! the evaluator read it (feed 63, *Face layer blending*; each rule a
//! function here, cited):
//!
//! - speech plays in a face slot of its own (slot 9), over the mood, its
//!   layering clips and its blinks, which keep running
//!   ([`speech_overrides`]);
//! - it overrides the tracks its clip's `FacialFilter` passes, or every
//!   track the clip has when it has none (the dialogue clips); the
//!   filters themselves are not read, so a clip with one (the vocal
//!   efforts') overrides every track too, marked;
//! - when the sound ends, a clip whose `VisemeContinuePostAudio` is set
//!   plays out its tail; any other is blended out over the caller's time,
//!   0.33 s by default ([`slot_end`], [`BLEND_OUT`]);
//! - the slot blends in (its time is the request's; taken here from the
//!   clip's lead time property, 0.1667 s in the dialogue clips: inferred,
//!   [`blend_in`]).
//!
//! Not done: the face parameters' exponential ease back after the slot
//! stops (it acts on named float parameters, not the clip's controls),
//! and mood requests by priority (the viewer plays one mood).

use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Instant;

use eframe::egui;
use vg_content::anim::rig;
use vg_content::audio::{self, Sound};
use vg_content::map::Mapped;
use vg_content::scan;
use vg_content::speech::{self, FaceClip};

use super::super::super::audio_out::Player;
use super::super::super::kit;

/// Seconds a speech slot blends out over when its sound ends: the title's
/// default when the caller gives none (feed 63: a constant of its
/// executable, 0.33 s).
const BLEND_OUT: f32 = 0.33;
/// Seconds it blends in over where the clip has no lead time (inferred).
const BLEND_IN: f32 = 1.0 / 6.0;

/// The dump's audio archive (`audio.rpf`, scanned) and its dialogue
/// banks: each by its item, with how many lines it holds.
pub struct AudioArchive {
    file: Mapped,
    items: Vec<scan::Item>,
    banks: Vec<(u32, usize)>,
}

impl AudioArchive {
    /// The archive in `root`, its banks' headers read for face clips.
    fn open(cache: &Path, root: &Path) -> Option<AudioArchive> {
        let path = root.join("audio.rpf");
        let index = scan::load(cache, &path).ok()??;
        let file = Mapped::open(&path).ok()?;
        let banks = speech::dialogue_banks(file.bytes(), &index.items);
        Some(AudioArchive { file, items: index.items, banks })
    }

    /// The bytes of the bank at `item`.
    fn bank(&self, item: u32) -> Option<&[u8]> {
        let entry = self.items.get(item as usize)?;
        self.file.range(entry.offset, entry.size)
    }

    /// The lines of the bank at `item`, by name.
    fn lines(&self, item: u32) -> Vec<Line> {
        let Some(bank) = self.bank(item) else {
            return Vec::new();
        };
        let mut lines: Vec<Line> = audio::streams(bank).unwrap_or_default().iter().enumerate().filter_map(|(stream, s)| Some(Line { stream, name: speech::line_name(bank, s)? })).collect();
        lines.sort_by(|a, b| a.name.cmp(&b.name));
        lines
    }

    /// The sound and face clip of stream `stream` of the bank at `item`.
    fn load(&self, item: u32, stream: usize) -> Result<(FaceClip, Sound), String> {
        let bank = self.bank(item).ok_or("the bank lies outside its archive")?;
        let streams = audio::streams(bank).map_err(|e| e.to_string())?;
        let s = streams.get(stream).ok_or("no such stream")?;
        let clip = speech::face_clip(bank, s).ok_or("the stream carries no face clip that reads")?;
        let sound = audio::decode(bank, s).map_err(|e| e.to_string())?;
        Ok((clip, sound))
    }
}

/// A line of a dialogue bank: its stream, and the name its face clip
/// states.
#[derive(Debug, Clone, PartialEq)]
struct Line {
    stream: usize,
    name: String,
}

/// The line playing: its face clip, its sound's length, and when the
/// sound ended (the clip runs on from then by the wall clock).
struct Spoken {
    clip: FaceClip,
    sound_seconds: f32,
    ended: Option<Instant>,
}

/// A line a self-test asked for before the archive was open: the bank's
/// item, the line (`#<stream>` or its name) and the time to hold it at.
type Asked = (u32, String, Option<f32>);

/// Speech's state in the Characters panel.
pub struct Speech {
    archive: Option<Arc<AudioArchive>>,
    opening: Option<Receiver<Option<AudioArchive>>>,
    /// The archive is wanted (the panel's section is open, or a step).
    wanted: bool,
    tried: bool,
    /// The bank picked (in the dialogue banks' list), its lines, the line.
    bank: Option<usize>,
    lines: Vec<Line>,
    lines_for: Option<usize>,
    line: Option<usize>,
    loading: Option<Receiver<Result<(FaceClip, Sound), String>>>,
    spoken: Option<Spoken>,
    player: Player,
    /// A self-test holds the line at this many seconds into its clip.
    held: Option<f32>,
    asked: Option<Asked>,
    /// The section is opened once (a self-test asked for a line).
    reveal: bool,
    message: String,
}

impl Speech {
    pub fn new() -> Speech {
        Speech { archive: None, opening: None, wanted: false, tried: false, bank: None, lines: Vec::new(), lines_for: None, line: None, loading: None, spoken: None, player: Player::default(), held: None, asked: None, reveal: false, message: String::new() }
    }

    /// Whether nothing is being opened or loaded, and no line is asked.
    pub fn settled(&self) -> bool {
        self.opening.is_none() && self.loading.is_none() && self.asked.is_none()
    }

    /// Seconds into the line's clip now; `None` when no line plays (or its
    /// slot has ended and blended out).
    fn time(&mut self) -> Option<f32> {
        let spoken = self.spoken.as_mut()?;
        let over = slot_end(&spoken.clip, spoken.sound_seconds) + BLEND_OUT;
        if let Some(held) = self.held {
            return Some(held.clamp(0.0, over));
        }
        if self.player.playing() {
            spoken.ended = None;
            return Some(self.player.position() as f32);
        }
        let position = self.player.position() as f32;
        if position + 1e-3 < spoken.sound_seconds {
            // Paused partway: the face holds.
            return Some(position);
        }
        let ended = *spoken.ended.get_or_insert_with(Instant::now);
        let time = spoken.sound_seconds + ended.elapsed().as_secs_f32();
        (time <= over).then_some(time)
    }

    /// The line's controls now and the weight its slot has.
    pub fn now(&mut self) -> Option<(rig::Controls, f32)> {
        let time = self.time()?;
        let spoken = self.spoken.as_ref()?;
        let weight = blend_in(&spoken.clip, time) * blend_out(time, slot_end(&spoken.clip, spoken.sound_seconds));
        Some((spoken.clip.controls(time.min(spoken.clip.seconds())), weight))
    }

    /// Whether the face moves by the line on its own (playing, not held).
    pub fn live(&mut self) -> bool {
        self.held.is_none() && self.time().is_some()
    }

    /// Starts loading line `line` of the bank picked, held at `held`
    /// seconds or played.
    fn start(&mut self, held: Option<f32>, ctx: &egui::Context) {
        let (Some(archive), Some(bank), Some(line)) = (self.archive.clone(), self.bank, self.line) else {
            return;
        };
        let (Some(&(item, _)), Some(stream)) = (archive.banks.get(bank), self.lines.get(line).map(|l| l.stream)) else {
            return;
        };
        self.held = held;
        self.message = "decoding the line...".into();
        let (send, receive) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = send.send(archive.load(item, stream));
            ctx.request_repaint();
        });
        self.loading = Some(receive);
    }

    /// Takes a line loaded: its sound to the player (held there, or
    /// playing), its clip to the face.
    fn take_loaded(&mut self) {
        let result = match self.loading.as_ref().map(|r| r.try_recv()) {
            Some(Ok(result)) => result,
            Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => Err("the reading thread failed".to_owned()),
            _ => return,
        };
        self.loading = None;
        match result {
            Ok((clip, sound)) => {
                let sound_seconds = sound.seconds() as f32;
                let output = self.player.load(sound);
                if let Some(held) = self.held {
                    self.player.pause();
                    self.player.seek(f64::from(held));
                }
                self.message = format!("{}: {sound_seconds:.2} s of sound, a face clip of {:.2} s ({} controls at {:.0} a second); {output}", clip.line, clip.seconds(), clip.facial_tracks(), clip.frames_per_second());
                self.spoken = Some(Spoken { clip, sound_seconds, ended: None });
            }
            Err(e) => self.message = format!("the line does not play: {e}"),
        }
    }

    /// Stops the line: the face goes back to its mood.
    fn stop(&mut self) {
        self.player.stop();
        self.spoken = None;
        self.held = None;
    }

    /// Picks the line a self-test asked for, once the archive is open.
    fn resolve_asked(&mut self, ctx: &egui::Context) {
        // The line waits (kept) until the archive is open.
        let Some(archive) = self.archive.clone() else {
            return;
        };
        let Some((item, line, held)) = self.asked.take() else {
            return;
        };
        let Some(bank) = archive.banks.iter().position(|&(i, _)| i == item) else {
            self.message = format!("item {item} is no dialogue bank");
            return;
        };
        self.pick_bank(bank);
        let found = match line.strip_prefix('#') {
            Some(n) => n.parse().ok().and_then(|n: usize| self.lines.iter().position(|l| l.stream == n)),
            None => self.lines.iter().position(|l| l.name == line).or_else(|| self.lines.iter().position(|l| l.name.contains(line.as_str()))),
        };
        let Some(found) = found else {
            self.message = format!("no line {line} in bank {item}");
            return;
        };
        self.line = Some(found);
        self.start(held, ctx);
    }

    /// Picks the bank at `bank` of the list, its lines read.
    fn pick_bank(&mut self, bank: usize) {
        self.bank = Some(bank);
        if self.lines_for != Some(bank) {
            self.lines = self.archive.as_ref().and_then(|a| a.banks.get(bank)).map(|&(item, _)| self.archive.as_ref().map(|a| a.lines(item)).unwrap_or_default()).unwrap_or_default();
            self.lines_for = Some(bank);
            self.line = (!self.lines.is_empty()).then_some(0);
        }
    }

    /// Once a frame: the archive opened when wanted, a line asked or
    /// loaded taken.
    fn tick(&mut self, cache: &Path, root: &Path, ctx: &egui::Context) {
        // A thread that ended without an answer opened nothing.
        let received = self.opening.as_ref().map(|r| r.try_recv());
        if let Some(Ok(_) | Err(std::sync::mpsc::TryRecvError::Disconnected)) = &received {
            let opened = received.and_then(Result::ok).flatten();
            self.archive = opened.map(Arc::new);
            self.opening = None;
            self.tried = true;
            if self.archive.is_none() {
                self.message = "no scanned audio archive (audio.rpf) found".into();
                self.asked = None;
            }
        }
        if self.wanted && self.archive.is_none() && self.opening.is_none() && !self.tried {
            let (cache, root, ctx) = (cache.to_path_buf(), root.to_path_buf(), ctx.clone());
            let (send, receive) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = send.send(AudioArchive::open(&cache, &root));
                ctx.request_repaint();
            });
            self.opening = Some(receive);
        }
        self.resolve_asked(ctx);
        self.take_loaded();
        if self.bank.is_none() && self.archive.as_ref().is_some_and(|a| !a.banks.is_empty()) {
            self.pick_bank(0);
        }
    }
}

/// When a line's speech slot ends, in seconds into its clip (feed 63,
/// `VisemeContinuePostAudio`): at the clip's end if the clip says it plays
/// on after the sound, else when the sound ends (also where the clip does
/// not say: the dialogue clips but one in the feed's survey).
fn slot_end(clip: &FaceClip, sound_seconds: f32) -> f32 {
    if clip.continues_after_sound() == Some(true) { clip.seconds() } else { sound_seconds.min(clip.seconds()) }
}

/// The slot's weight as it blends out from `end`: 1 to 0 over
/// [`BLEND_OUT`] (feed 63: the slot is stopped with a blend-out of the
/// caller's time, 0.33 s by default).
fn blend_out(time: f32, end: f32) -> f32 {
    (1.0 - (time - end) / BLEND_OUT).clamp(0.0, 1.0)
}

/// The slot's weight as it blends in at the line's start: 0 to 1 over the
/// clip's lead time (inferred: feed 63 reads slots' blend-in times but
/// not this property's use), else [`BLEND_IN`].
fn blend_in(clip: &FaceClip, time: f32) -> f32 {
    let lead = clip.lead_time().filter(|t| *t > 0.0).unwrap_or(BLEND_IN);
    (time / lead).clamp(0.0, 1.0)
}

/// Lays the line's controls `speech` over `controls` at its slot's
/// `weight` (feed 63: speech overrides the tracks its `FacialFilter`
/// passes, every track its clip has without one): each control it sets
/// goes that share of the way from the face's value to the line's (a
/// control the face does not set takes the line's). Called after the
/// mood, layers and blinks, which keep running under it.
pub fn speech_overrides(controls: &mut rig::Controls, speech: &rig::Controls, weight: f32) {
    for (control, value) in speech {
        let base = controls.entry(*control).or_insert(*value);
        for k in 0..4 {
            base[k] += (value[k] - base[k]) * weight;
        }
    }
}

impl super::Assembled {
    /// Once a frame while characters are shown: speech's archive, lines
    /// and loading.
    pub(super) fn speech_tick(&mut self, cx: &super::Context, ctx: &egui::Context) {
        if self.kind == super::Kind::Ped {
            self.face.speech.tick(cx.cache, cx.root, ctx);
        }
    }

    /// The Speech section of the Characters panel: a dialogue bank, one
    /// of its lines, play and stop.
    pub(super) fn speech_controls(&mut self, ui: &mut egui::Ui) {
        let speech = &mut self.face.speech;
        let force = std::mem::take(&mut speech.reveal).then_some(true);
        kit::section_forced(ui, "asm-speech", "Speech", "", false, force, |ui| {
            speech.wanted = true;
            let Some(archive) = speech.archive.clone() else {
                ui.weak(if speech.tried { "no scanned audio archive (audio.rpf) found" } else { "reading the audio archive's dialogue banks..." });
                return;
            };
            Self::speech_pickers(ui, speech, &archive);
            ui.horizontal(|ui| {
                if kit::button_enabled(ui, speech.line.is_some() && speech.loading.is_none(), kit::glyph::PLAY, "Say", "Play the line on the window's audio output, the face moved by the face clip its stream carries").clicked() {
                    speech.start(None, ui.ctx());
                }
                if kit::button_enabled(ui, speech.spoken.is_some(), kit::glyph::STOP, "Stop", "Stop the line: the face goes back to its mood").clicked() {
                    speech.stop();
                }
            });
            ui.weak(&speech.message);
        });
    }

    /// The bank and line pickers of the Speech section.
    fn speech_pickers(ui: &mut egui::Ui, speech: &mut Speech, archive: &AudioArchive) {
        let mut bank = speech.bank;
        if Self::stepper(ui, "asm-speech-bank", &mut bank, archive.banks.len(), false, |k| format!("bank {} ({} lines)", archive.banks[k].0, archive.banks[k].1))
            && let Some(bank) = bank
        {
            speech.pick_bank(bank);
        }
        let names: Vec<&str> = speech.lines.iter().map(|l| l.name.as_str()).collect();
        let mut line = speech.line;
        if Self::stepper(ui, "asm-speech-line", &mut line, names.len(), false, |k| names[k].to_owned()) {
            speech.line = line;
        }
    }

    /// The self-test's step `speak:<bank item>:<#stream|line name>[:<seconds>]`
    /// (held that far into the line's clip, else played), `speak:off`.
    pub(super) fn speech_step(&mut self, words: &[&str]) {
        let speech = &mut self.face.speech;
        match words {
            ["off", ..] => speech.stop(),
            [item, line, rest @ ..] => {
                let Ok(item) = item.parse() else {
                    self.message = format!("speak: {item} is no item number");
                    return;
                };
                speech.wanted = true;
                speech.reveal = true;
                speech.asked = Some((item, (*line).to_owned(), rest.first().and_then(|s| s.parse().ok())));
            }
            _ => self.message = "speak:<bank item>:<#stream|line name>[:<seconds>]".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_blends_out_from_its_slots_end_and_overrides_the_face() {
        assert_eq!(blend_out(1.0, 2.0), 1.0);
        assert!((blend_out(2.0 + BLEND_OUT / 2.0, 2.0) - 0.5).abs() < 1e-6);
        assert!(blend_out(2.0 + BLEND_OUT, 2.0) < 1e-5);
        assert_eq!(blend_out(3.0, 2.0), 0.0);
        let mut controls = rig::Controls::from([(1, [0.2, 0.0, 0.0, 0.0]), (2, [0.5, 0.5, 0.0, 0.0])]);
        let speech = rig::Controls::from([(1, [1.0, 0.0, 0.0, 0.0]), (3, [-0.5, 0.0, 0.0, 0.0])]);
        speech_overrides(&mut controls, &speech, 0.5);
        assert!((controls[&1][0] - 0.6).abs() < 1e-6);
        assert_eq!(controls[&2], [0.5, 0.5, 0.0, 0.0], "a control the line does not set stays");
        assert_eq!(controls[&3], [-0.5, 0.0, 0.0, 0.0], "one the mood does not set takes the line's");
    }

    #[test]
    fn no_line_no_face() {
        let mut speech = Speech::new();
        assert!(speech.settled());
        assert!(speech.now().is_none());
        assert!(!speech.live());
    }
}

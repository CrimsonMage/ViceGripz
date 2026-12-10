//! Animation clips: the clip dictionaries of `anim.rpf`, their clips and
//! the animations they play, sampled into a pose of a skeleton's bones.
//!
//! A clip dictionary is a memory image of one or two system pages and no
//! graphics, without a page directory. Its root (all offsets in the
//! system segment): +0x38 its name (an [`at_string`]), +0x48 a map of its
//! clips (an [`at_map`]: buckets of entries `{key, value, next}`), +0x68
//! the hash of its name, +0x70 an array of its animation packs (16-byte
//! items: a pointer to the pack and the hash of its name; a null pointer
//! names another dictionary's pack). The hash at +0x68 being the hash of
//! the name at +0x38 is what tells a dictionary from other images.
//!
//! A **clip** (`+0x20` its kind, a small number; clips whose +0x20 is a
//! pointer blend others or match motions, and are not played here):
//! +0x28 its name (`pack:/<name>.clip`), +0x68 a list of the animations
//! it plays (0x38 bytes each: +0x00 the animation, +0x28 and +0x2c the
//! window of it played, in seconds, +0x30 the rate), +0x78 its duration.
//! A clip of kind 1 ([`CLIP_ONE_ANIMATION`], the face clips spoken lines
//! carry: `crate::speech`) plays one animation: +0x68 points at the
//! animation itself, +0x90 and +0x94 the window, +0x98 the rate; its
//! +0x78 holds 0, so its duration is the window's length over the rate.
//!
//! An **animation**: +0x24 its frames, +0x28 its duration ((frames - 1)
//! / frames a second), +0x50 an array of pointers to its sequences (each
//! a run of its frames; consecutive ones share a frame: `sequence.rs`),
//! +0x60 an array of its tracks (12 bytes: the hash of the bone's name
//! in lower case, the hash of the track's kind, its format: 0 a
//! quaternion, 2 a vector, 4 a number). The kinds a pose takes:
//! `bonerotation` and `bonetranslation`, a bone's turn and place against
//! its parent as a skeleton's own bones state them; bone hash 0 is the
//! whole body's motion over the ground (not applied).
//!
//! The names asked for are the public names of the engine's track kinds;
//! a dictionary's and a clip's names are read from the dictionary.

pub mod facial;
pub mod properties;
pub mod rig;
mod sequence;

pub use sequence::{Channel, Kind, Sequence, deltas};

use crate::image::SYSTEM_BASE;
use crate::schema::hash_lower;

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

fn f32_at(b: &[u8], at: usize) -> Option<f32> {
    u32_at(b, at).map(f32::from_bits)
}

/// The pointer at `at` as an offset into `system`, at any alignment.
fn target(system: &[u8], at: usize) -> Option<usize> {
    let offset = u64_at(system, at)?.checked_sub(SYSTEM_BASE)?;
    (offset < system.len() as u64).then_some(offset as usize)
}

/// An array `{pointer, u16 count, u16 capacity}` at `at`: where its items
/// start and how many there are.
fn array(system: &[u8], at: usize) -> Option<(usize, usize)> {
    let count = usize::from(u16_at(system, at + 8)?);
    if count == 0 {
        return Some((0, 0));
    }
    Some((target(system, at)?, count))
}

/// A string of 16 bytes: a pointer, a length and a capacity; or, where
/// the top bit of its last byte is set, up to 15 characters in place
/// with the length in that byte's low bits.
pub fn at_string(system: &[u8], at: usize) -> Option<String> {
    let last = *system.get(at + 15)?;
    let bytes = if last & 0x80 != 0 {
        system.get(at..at + usize::from(last & 0x7f))?
    } else {
        let length = usize::from(u16_at(system, at + 8)?);
        let start = target(system, at)?;
        system.get(start..start + length)?
    };
    let text = std::str::from_utf8(bytes).ok()?.trim_end_matches('\0');
    text.bytes().all(|b| b.is_ascii_graphic() || b == b' ').then(|| text.to_owned())
}

/// A map at `at`: a pointer to its buckets and their number at +8; each
/// bucket a pointer to a chain of entries `{u64 key, pointer value,
/// pointer next}`. Its (key, value) pairs.
pub fn at_map(system: &[u8], at: usize) -> Vec<(u64, usize)> {
    let mut out = Vec::new();
    let (Some(buckets), Some(count)) = (target(system, at), u32_at(system, at + 8)) else {
        return out;
    };
    for b in 0..count.min(1 << 16) as usize {
        let mut entry = target(system, buckets + 8 * b);
        // A chain is short; a loop in bad data is cut off.
        for _ in 0..4096 {
            let Some(e) = entry else {
                break;
            };
            if let (Some(key), Some(value)) = (u64_at(system, e), target(system, e + 8)) {
                out.push((key, value));
            }
            entry = target(system, e + 16);
        }
    }
    out
}

/// One animation a clip plays: where it is, and the window of it played.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Played {
    pub animation: usize,
    pub start: f32,
    pub end: f32,
    pub rate: f32,
}

/// A clip of a dictionary.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    /// Its name as stored (`pack:/<name>.clip`).
    pub name: String,
    /// Its kind as stored at +0x20 ([`CLIP_ONE_ANIMATION`], or a clip
    /// with a list of animations).
    pub kind: u32,
    pub duration: f32,
    pub played: Vec<Played>,
}

impl Clip {
    /// Its short name: the stored one without `pack:/` and the ending.
    pub fn short_name(&self) -> &str {
        let name = self.name.strip_prefix("pack:/").unwrap_or(&self.name);
        name.rsplit_once('.').map_or(name, |(stem, _)| stem)
    }
}

/// A clip dictionary read from its system segment.
#[derive(Debug, Clone, PartialEq)]
pub struct Dictionary {
    pub name: String,
    pub clips: Vec<Clip>,
}

/// The name and hash a root states, if it is a clip dictionary's (the
/// hash at +0x68 is that of the name at +0x38).
pub fn dictionary_name(system: &[u8]) -> Option<String> {
    if u64_at(system, 0)? != 0 {
        return None;
    }
    let name = at_string(system, 0x38)?;
    (!name.is_empty() && u32_at(system, 0x68)? == hash_lower(&name)).then_some(name)
}

impl Dictionary {
    pub fn read(system: &[u8]) -> Option<Dictionary> {
        let name = dictionary_name(system)?;
        let mut clips: Vec<Clip> = at_map(system, 0x48).into_iter().filter_map(|(_, at)| read_clip(system, at)).collect();
        clips.sort_by(|a, b| a.name.cmp(&b.name));
        clips.dedup_by(|a, b| a.name == b.name);
        Some(Dictionary { name, clips })
    }
}

/// Where a clip keeps its kind; a kind of this or more is a pointer (a
/// clip that blends others, not played here).
const CLIP_KIND_AT: usize = 0x20;
const CLIP_KIND_LIMIT: u32 = 16;
/// Where a clip keeps its name, its animations (a list, or for kind 1
/// the animation) and its duration.
const CLIP_NAME_AT: usize = 0x28;
const CLIP_ANIMATIONS_AT: usize = 0x68;
const CLIP_DURATION_AT: usize = 0x78;
/// A clip's kind when it plays one animation, kept at
/// [`CLIP_ANIMATIONS_AT`] with its window at [`ONE_WINDOW_AT`].
pub const CLIP_ONE_ANIMATION: u32 = 1;
/// A kind 1 clip's window (start, end, in seconds) and rate.
const ONE_WINDOW_AT: usize = 0x90;
const ONE_RATE_AT: usize = 0x98;

/// The clip at `at`, if it is one that plays animations.
fn read_clip(system: &[u8], at: usize) -> Option<Clip> {
    let kind = u32_at(system, at + CLIP_KIND_AT)?;
    if kind >= CLIP_KIND_LIMIT {
        return None;
    }
    let name = at_string(system, at + CLIP_NAME_AT)?;
    if kind == CLIP_ONE_ANIMATION {
        let played = Played { animation: target(system, at + CLIP_ANIMATIONS_AT)?, start: f32_at(system, at + ONE_WINDOW_AT)?, end: f32_at(system, at + ONE_WINDOW_AT + 4)?, rate: f32_at(system, at + ONE_RATE_AT)? };
        let duration = (played.end - played.start).max(0.0) / played.rate.max(1e-6);
        return Some(Clip { name, kind, duration, played: vec![played] });
    }
    let duration = f32_at(system, at + CLIP_DURATION_AT)?;
    let list = target(system, at + CLIP_ANIMATIONS_AT)?;
    let (items, count) = array(system, list)?;
    let played = (0..count)
        .filter_map(|i| {
            let e = items + 0x38 * i;
            Some(Played { animation: target(system, e)?, start: f32_at(system, e + 0x28)?, end: f32_at(system, e + 0x2c)?, rate: f32_at(system, e + 0x30)? })
        })
        .collect();
    Some(Clip { name, kind, duration, played })
}

/// What a track moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Track {
    /// The hash of the bone's name in lower case (0: the whole body).
    pub bone: u32,
    /// The hash of the track kind's name.
    pub kind: u32,
    /// 0 a quaternion, 2 a vector, 4 a number.
    pub format: u32,
}

/// The format of a quaternion track.
pub const QUATERNION: u32 = 0;
/// The format of a vector track.
pub const VECTOR: u32 = 2;

/// An animation: its frames and duration, its sequences and tracks.
#[derive(Debug, Clone, PartialEq)]
pub struct Animation {
    pub frames: usize,
    pub duration: f32,
    pub sequences: Vec<usize>,
    pub tracks: Vec<Track>,
}

impl Animation {
    pub fn read(system: &[u8], at: usize) -> Option<Animation> {
        let frames = usize::from(u16_at(system, at + 0x24)?);
        let duration = f32_at(system, at + 0x28)?;
        let (list, count) = array(system, at + 0x50)?;
        let sequences = (0..count).map(|i| target(system, list + 8 * i)).collect::<Option<_>>()?;
        let (list, count) = array(system, at + 0x60)?;
        let tracks = (0..count)
            .map(|i| {
                let t = list + 12 * i;
                Some(Track { bone: u32_at(system, t)?, kind: u32_at(system, t + 4)?, format: u32_at(system, t + 8)? })
            })
            .collect::<Option<_>>()?;
        Some(Animation { frames, duration, sequences, tracks })
    }

    /// Every track's value at `frame` (clamped): a quaternion (x, y, z,
    /// w), a vector in the first three, a number in the first. `None` if
    /// a sequence does not read.
    pub fn values(&self, system: &[u8], frame: usize) -> Option<Vec<[f32; 4]>> {
        let frame = frame.min(self.frames.saturating_sub(1));
        // Consecutive sequences share a frame: each starts on the last
        // frame of the one before.
        let mut first = 0;
        for (n, &at) in self.sequences.iter().enumerate() {
            let s = Sequence::read(system, at)?;
            let last = n + 1 == self.sequences.len();
            if frame < first + s.frames || last {
                return Some(self.assemble(&s, frame - first.min(frame)));
            }
            first += s.frames.saturating_sub(1);
        }
        None
    }

    /// The tracks' values at a frame of one sequence, from its channels.
    fn assemble(&self, s: &Sequence, frame: usize) -> Vec<[f32; 4]> {
        let mut parts = vec![Parts::default(); self.tracks.len()];
        for c in &s.channels {
            let Some(p) = parts.get_mut(usize::from(c.track)) else {
                continue;
            };
            let k = usize::from(c.component.min(3));
            match &c.kind {
                Kind::ConstantQuaternion(v) => p.whole = Some(unit_from_xyz(*v)),
                Kind::ConstantVector(v) => p.whole = Some([v[0], v[1], v[2], 0.0]),
                Kind::Rebuilt => p.rebuilt = Some(k),
                Kind::Four => p.four = true,
                Kind::Unknown => {}
                _ => p.stored[k] = Some(s.value(c, frame)),
            }
        }
        parts.iter().zip(&self.tracks).map(|(p, t)| p.value(t.format)).collect()
    }
}

/// What a sequence gives of one track at a frame.
#[derive(Debug, Clone, Copy, Default)]
struct Parts {
    whole: Option<[f32; 4]>,
    stored: [Option<f32>; 4],
    rebuilt: Option<usize>,
    four: bool,
}

impl Parts {
    fn value(&self, format: u32) -> [f32; 4] {
        if let Some(whole) = self.whole {
            return whole;
        }
        let stored = self.stored.map(|v| v.unwrap_or(0.0));
        if format != QUATERNION {
            return stored;
        }
        if self.four {
            return normalised(stored);
        }
        // Three stored, in order, around the one made from them.
        let missing = self.rebuilt.unwrap_or(3);
        let mut q = [0.0; 4];
        let mut next = 0;
        for (k, slot) in q.iter_mut().enumerate() {
            if k != missing {
                *slot = stored[next];
                next += 1;
            }
        }
        let squares: f32 = q.iter().map(|v| v * v).sum();
        q[missing] = (1.0 - squares).max(0.0).sqrt();
        normalised(q)
    }
}

fn unit_from_xyz(v: [f32; 3]) -> [f32; 4] {
    let w = (1.0 - v[0] * v[0] - v[1] * v[1] - v[2] * v[2]).max(0.0).sqrt();
    normalised([v[0], v[1], v[2], w])
}

fn normalised(q: [f32; 4]) -> [f32; 4] {
    let l = q.iter().map(|v| v * v).sum::<f32>().sqrt();
    if l > 1e-6 { q.map(|v| v / l) } else { [0.0, 0.0, 0.0, 1.0] }
}

/// A bone's turn and place against its parent, as a clip sets them
/// (either may be left as the skeleton has it).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BonePose {
    pub turn: Option<[f32; 4]>,
    pub place: Option<[f32; 3]>,
}

/// A pose: bones by the hash of their names in lower case.
pub type Pose = std::collections::HashMap<u32, BonePose>;

/// The pose a clip gives at `time` seconds into it (clamped): each of
/// its animations sampled at the frame nearest its own time
/// (`(time - start) / rate` into its window), its bones' turns and
/// places taken. The whole body's motion (bone 0) is left out.
pub fn pose(system: &[u8], clip: &Clip, time: f32) -> Pose {
    let rotation = hash_lower("bonerotation");
    let translation = hash_lower("bonetranslation");
    let mut out = Pose::new();
    let time = time.clamp(0.0, clip.duration.max(0.0));
    for played in &clip.played {
        let Some(animation) = Animation::read(system, played.animation) else {
            continue;
        };
        let Some(values) = animation.values(system, frame_at(&animation, played, time)) else {
            continue;
        };
        for (track, value) in animation.tracks.iter().zip(values) {
            if track.bone == 0 || !value.iter().all(|v| v.is_finite()) {
                continue;
            }
            let bone = out.entry(track.bone).or_default();
            if track.kind == rotation && track.format == QUATERNION {
                bone.turn = Some(value);
            } else if track.kind == translation && track.format == VECTOR {
                bone.place = Some([value[0], value[1], value[2]]);
            }
        }
    }
    out
}

/// The facial controls a face clip sets at `time` seconds into it
/// (clamped): its `facialtranslation` tracks by the hash of the
/// control's name, each a number (format 4) or a pair (format 3) in the
/// first components. What they move is a rig program's ([`rig`]).
pub fn controls(system: &[u8], clip: &Clip, time: f32) -> rig::Controls {
    let facial = hash_lower("facialtranslation");
    let mut out = rig::Controls::new();
    let time = time.clamp(0.0, clip.duration.max(0.0));
    for played in &clip.played {
        let Some(animation) = Animation::read(system, played.animation) else {
            continue;
        };
        if !animation.tracks.iter().any(|t| t.kind == facial) {
            continue;
        }
        let Some(values) = animation.values(system, frame_at(&animation, played, time)) else {
            continue;
        };
        for (track, value) in animation.tracks.iter().zip(values) {
            if track.kind == facial && track.format != QUATERNION && value.iter().all(|v| v.is_finite()) {
                out.insert(track.bone, value);
            }
        }
    }
    out
}

/// The frame of `animation` nearest `time` seconds into the clip that
/// plays it as `played`.
fn frame_at(animation: &Animation, played: &Played, time: f32) -> usize {
    let local = (played.start + time * played.rate.max(1e-6)).clamp(0.0, animation.duration.max(0.0));
    if animation.duration > 0.0 { (local / animation.duration * (animation.frames.saturating_sub(1)) as f32).round() as usize } else { 0 }
}

/// Clip dictionaries among an archive's images: each image start whose
/// system segment is a dictionary's, with its name.
pub fn catalogue(bytes: &[u8], items: &[crate::scan::Item]) -> Vec<(u32, String)> {
    let mut out = Vec::new();
    for (at, item) in items.iter().enumerate() {
        if item.kind != crate::scan::Kind::Pages || !item.packed {
            continue;
        }
        let Ok(Some(system)) = crate::image::load_system(bytes, items, at) else {
            continue;
        };
        if let Some(name) = dictionary_name(&system) {
            out.push((at as u32, name));
        }
    }
    out
}

/// Where the list of an archive's clip dictionaries is kept under `cache`.
pub fn catalogue_path(cache: &std::path::Path, archive: &std::path::Path) -> std::path::PathBuf {
    crate::cachekey::archive_file(cache, archive, "clips")
}

/// The list kept at `path` (a line per dictionary: its item and name).
pub fn load_catalogue(path: &std::path::Path) -> Option<Vec<(u32, String)>> {
    let text = std::fs::read_to_string(path).ok()?;
    text.lines().map(|l| l.split_once('\t').and_then(|(item, name)| Some((item.parse().ok()?, name.to_owned())))).collect()
}

/// Keeps the list at `path` (outside the repository).
pub fn save_catalogue(path: &std::path::Path, list: &[(u32, String)]) -> std::io::Result<()> {
    crate::ensure_outside_repo(path).map_err(std::io::Error::other)?;
    let text: String = list.iter().map(|(item, name)| format!("{item}\t{name}\n")).collect();
    let partial = path.with_extension("clips-partial");
    std::fs::write(&partial, text)?;
    std::fs::rename(partial, path)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::sequence::tests::{floats, sequence};
    use super::*;
    use crate::model::synthetic::Builder;

    fn string(b: &mut Builder, at: usize, text: &str) {
        let t = b.reserve(text.len() + 1);
        b.put(t, text.as_bytes());
        b.point(at, t);
        b.put(at + 8, &(text.len() as u16).to_le_bytes());
    }

    /// A dictionary with one clip that plays one animation of two
    /// sequences of three frames each (five frames in all): a bone turned
    /// about z from 0 to 90 degrees, rebuilt from x, y and w stored.
    fn dictionary() -> crate::image::Image {
        dictionary_of("bonerotation", "bonetranslation")
    }

    /// [`dictionary`] with its two tracks of the kinds named.
    fn dictionary_of(turn_kind: &str, place_kind: &str) -> crate::image::Image {
        let mut b = Builder::default();
        let root = b.reserve(0x80);
        string(&mut b, root + 0x38, "move_test@idle");
        b.put(root + 0x68, &hash_lower("move_test@idle").to_le_bytes());
        let buckets = b.reserve(8 * 2);
        b.point(root + 0x48, buckets);
        b.put(root + 0x50, &2u32.to_le_bytes());
        let entry = b.reserve(24);
        b.point(buckets + 8, entry);
        let clip = b.reserve(0x80);
        b.point(entry + 8, clip);
        string(&mut b, clip + 0x28, "pack:/idle.clip");
        b.put(clip + 0x78, &(4.0f32 / 30.0).to_le_bytes());
        let list = b.reserve(16);
        b.point(clip + 0x68, list);
        let played = b.reserve(0x38);
        b.point(list, played);
        b.put(list + 8, &1u16.to_le_bytes());
        let animation = b.reserve(0x70);
        b.point(played, animation);
        b.put(played + 0x2c, &floats(&[4.0 / 30.0, 1.0]));
        b.put(animation + 0x24, &5u16.to_le_bytes());
        b.put(animation + 0x28, &(4.0f32 / 30.0).to_le_bytes());
        let tracks = b.reserve(24);
        b.point(animation + 0x60, tracks);
        b.put(animation + 0x68, &2u16.to_le_bytes());
        let words = |v: [u32; 3]| v.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
        b.put(tracks, &words([hash_lower("skel_spine0"), hash_lower(turn_kind), QUATERNION]));
        b.put(tracks + 12, &words([hash_lower("skel_spine0"), hash_lower(place_kind), VECTOR]));
        // z per frame (x and y constant, w rebuilt): the turn about z
        // from 0 to 90 degrees.
        let angle = |f: usize| (f as f32) * std::f32::consts::FRAC_PI_2 / 4.0;
        let make = |frames: std::ops::Range<usize>| {
            let rows: Vec<Vec<u8>> = frames.map(|f| floats(&[(angle(f) / 2.0).sin()])).collect();
            sequence(
                3,
                &[(2, floats(&[0.0]), 0, 0), (2, floats(&[0.0]), 0, 1), (3, Vec::new(), 0, 2), (7, Vec::new(), 0, 3), (1, floats(&[0.1, 0.2, 0.3]), 1, 0)],
                &rows,
            )
        };
        let first = make(0..3);
        let second = make(2..5);
        let s1 = b.reserve(first.len());
        b.put(s1, &first);
        let s2 = b.reserve(second.len());
        b.put(s2, &second);
        b.array(animation + 0x50, &[s1, s2]);
        b.finish()
    }

    /// The system segment of a dictionary named `line` holding one clip of
    /// kind 1 (as a spoken line's face clip): one animation of `frames`
    /// frames at 60 a second, played whole at rate 1, with two
    /// `facialtranslation` tracks: control `a`, a number going 0, 0.1,
    /// 0.2, ... a frame, and control `b`, a pair held at (0.5, -0.25); its
    /// properties `VisemeContinuePostAudio` (set) and the lead time
    /// (0.25 s).
    pub(crate) fn one_animation_dictionary(line: &str, frames: usize) -> Vec<u8> {
        let mut b = Builder::default();
        let root = b.reserve(0x80);
        string(&mut b, root + 0x38, line);
        b.put(root + 0x68, &hash_lower(line).to_le_bytes());
        let buckets = b.reserve(8);
        b.point(root + 0x48, buckets);
        b.put(root + 0x50, &1u32.to_le_bytes());
        let entry = b.reserve(24);
        b.point(buckets, entry);
        let clip = b.reserve(0xc0);
        b.point(entry + 8, clip);
        b.put(clip + CLIP_KIND_AT, &CLIP_ONE_ANIMATION.to_le_bytes());
        string(&mut b, clip + CLIP_NAME_AT, &format!("pack:/{line}.clip"));
        let seconds = (frames - 1) as f32 / 60.0;
        b.put(clip + ONE_WINDOW_AT, &floats(&[0.0, seconds, 1.0]));
        let flag = properties::Attribute { name: hash_lower("Value"), kind: properties::FLAG, value: 1 };
        let lead = properties::Attribute { name: crate::speech::LEAD_TIME, kind: properties::FLOAT, value: 0.25f32.to_bits() };
        properties::tests::put_properties(&mut b, clip, &[(hash_lower("VisemeContinuePostAudio"), flag, false), (crate::speech::LEAD_TIME, lead, true)]);
        let animation = b.reserve(0x70);
        b.point(clip + CLIP_ANIMATIONS_AT, animation);
        b.put(animation + 0x24, &(frames as u16).to_le_bytes());
        b.put(animation + 0x28, &seconds.to_le_bytes());
        let tracks = b.reserve(24);
        b.point(animation + 0x60, tracks);
        b.put(animation + 0x68, &2u16.to_le_bytes());
        let facial = hash_lower("facialtranslation");
        let words = |v: [u32; 3]| v.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
        b.put(tracks, &words([hash_lower("a"), facial, 4]));
        b.put(tracks + 12, &words([hash_lower("b"), facial, 3]));
        let rows: Vec<Vec<u8>> = (0..frames).map(|f| floats(&[f as f32 * 0.1])).collect();
        let s = sequence(frames, &[(3, Vec::new(), 0, 0), (2, floats(&[0.5]), 1, 0), (2, floats(&[-0.25]), 1, 1)], &rows);
        let at = b.reserve(s.len());
        b.put(at, &s);
        b.array(animation + 0x50, &[at]);
        b.finish().system
    }

    #[test]
    fn a_clip_of_one_animation_plays_it_over_its_window() {
        let system = one_animation_dictionary("line_test_01", 11);
        let d = Dictionary::read(&system).unwrap();
        assert_eq!(d.name, "line_test_01");
        let clip = &d.clips[0];
        assert_eq!((clip.kind, clip.short_name(), clip.played.len()), (CLIP_ONE_ANIMATION, "line_test_01", 1));
        assert!((clip.duration - 10.0 / 60.0).abs() < 1e-6, "{}", clip.duration);
        let at = |t: f32| controls(&system, clip, t);
        assert!((at(5.0 / 60.0)[&hash_lower("a")][0] - 0.5).abs() < 1e-6);
        assert!((at(1.0)[&hash_lower("a")][0] - 1.0).abs() < 1e-6, "clamped to the end");
        assert_eq!(at(0.0)[&hash_lower("b")], [0.5, -0.25, 0.0, 0.0]);
    }

    #[test]
    fn a_dictionary_reads_its_clips_and_a_clip_poses_its_bones() {
        let image = dictionary();
        let d = Dictionary::read(&image.system).unwrap();
        assert_eq!(d.name, "move_test@idle");
        assert_eq!(d.clips.len(), 1);
        assert_eq!(d.clips[0].short_name(), "idle");
        let at = |t: f32| pose(&image.system, &d.clips[0], t)[&hash_lower("skel_spine0")];
        let start = at(0.0);
        let end = at(1.0);
        let middle = at(2.0 / 30.0);
        let close = |a: [f32; 4], b: [f32; 4]| (0..4).all(|k| (a[k] - b[k]).abs() < 1e-4);
        let s = std::f32::consts::FRAC_1_SQRT_2;
        assert!(close(start.turn.unwrap(), [0.0, 0.0, 0.0, 1.0]), "{start:?}");
        assert!(close(end.turn.unwrap(), [0.0, 0.0, s, s]), "{end:?}");
        let half = (std::f32::consts::FRAC_PI_8).sin_cos();
        assert!(close(middle.turn.unwrap(), [0.0, 0.0, half.0, half.1]), "{middle:?}");
        assert_eq!(start.place, Some([0.1, 0.2, 0.3]));
        // Not a dictionary: a hash that is not the name's.
        let mut bad = image.system.clone();
        bad[0x68] ^= 1;
        assert!(Dictionary::read(&bad).is_none());
    }

    #[test]
    fn a_face_clip_gives_its_controls_and_no_bones() {
        let image = dictionary_of("bonerotation", "facialtranslation");
        let d = Dictionary::read(&image.system).unwrap();
        let controls = controls(&image.system, &d.clips[0], 0.0);
        assert_eq!(controls.len(), 1);
        assert_eq!(controls[&hash_lower("skel_spine0")], [0.1, 0.2, 0.3, 0.0]);
        // The pose takes no facial track as a bone's place.
        assert_eq!(pose(&image.system, &d.clips[0], 0.0)[&hash_lower("skel_spine0")].place, None);
        // A body clip has no controls.
        let body = dictionary();
        assert!(super::controls(&body.system, &Dictionary::read(&body.system).unwrap().clips[0], 0.0).is_empty());
    }

    #[test]
    fn strings_are_in_place_or_behind_a_pointer() {
        let mut bytes = vec![0u8; 32];
        bytes[..4].copy_from_slice(b"idle");
        bytes[15] = 0x80 | 4;
        assert_eq!(at_string(&bytes, 0).as_deref(), Some("idle"));
        let mut b = Builder::default();
        // The root's first bytes are the image's own (its page map).
        b.reserve(0x40);
        let at = b.reserve(16);
        string(&mut b, at, "pack:/walk.clip");
        assert_eq!(at_string(&b.finish().system, at).as_deref(), Some("pack:/walk.clip"));
    }
}

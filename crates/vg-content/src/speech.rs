//! Lip sync: the face clip a spoken line carries inside its own audio
//! stream, and the dialogue banks that hold such lines.
//!
//! Every stream of a dialogue bank (and of the vocal efforts': pain,
//! exertion, laughs) has a tag 0x5C (`vg_game::adat::FaceClipImage`): an
//! `RSC8` header and the system segment of a clip dictionary of one clip,
//! both named for the line (`pack:/<line>.clip`). The clip is of kind 1
//! (`anim::CLIP_ONE_ANIMATION`): one animation at 60 frames a second whose
//! tracks are the face's `facialtranslation` controls (90 in most lines,
//! 88 in some): the same control set as the face clips of the animation
//! archive, so the same rig programs (`anim::rig`) turn them into the face
//! rig's bones. It is the whole face (lids, brows, eyes, jaw, lips) as
//! performed, not visemes.
//!
//! - **The join**: a dialogue stream's id is the hash of the line's name
//!   in lower case cut to its 29 bits ([`stream_id`]); the dictionary
//!   keeps the whole hash at its +0x68. (The vocal efforts' stream ids are
//!   not that hash: their lines are joined by the stream alone.)
//! - **Timing**: the clip starts with the sound and runs about 0.4 s past
//!   its end (0.40 to 0.42 s in most banks surveyed; some banks 0.06,
//!   0.15 or up to 0.5 s): the face settling after the line (inferred
//!   from the numbers and the title's `VisemeContinuePostAudio`
//!   setting's name). The audio's clock drives the clip.
//! - **Properties** (`anim::properties`): `VisemeContinuePostAudio`
//!   (attribute `Value`, a flag: the clip plays out its tail after the
//!   sound, else it is blended out when the sound ends; set on the vocal
//!   efforts' clips and on few dialogue clips), `FacialFilter` (attribute
//!   `FilterId`, a hash: the frame filter that says which tracks the clip
//!   overrides; the vocal efforts' clips carry one, the dialogue clips
//!   none), the clip's frame rate (60) and a time in seconds (0.1667 for
//!   dialogue, 0.0833 for efforts) under names not recovered. What the
//!   title does with them is from its executable (the evaluator's feed 63:
//!   `docs/vicegripz.md`, *Faces that talk*).

use vg_game::adat::{self, FaceClipImage};

use crate::anim::properties::{self, Property};
use crate::anim::{self, Animation, Clip, Dictionary, rig};
use crate::audio::Stream;
use crate::schema::hash_lower;
use crate::scan;

/// The bits of a stream id: a dialogue stream's id is the line name's
/// hash cut to these.
pub const STREAM_ID_MASK: u32 = 0x1fff_ffff;

/// The stream id of the spoken line named `line`.
pub fn stream_id(line: &str) -> u32 {
    hash_lower(line) & STREAM_ID_MASK
}

/// The property `VisemeContinuePostAudio` and its attribute `Value`.
const CONTINUE_POST_AUDIO: (&str, &str) = ("VisemeContinuePostAudio", "Value");
/// The property `FacialFilter` and its attribute `FilterId`.
const FACIAL_FILTER: (&str, &str) = ("FacialFilter", "FilterId");
/// The hash of a property's name not recovered, and of its one attribute:
/// a time in seconds (0.1667 in the dialogue clips; the title keeps it in
/// milliseconds on the line as it prepares it; its use is not traced).
pub const LEAD_TIME: u32 = 0xaaa6_af06;

/// A spoken line's face clip, read from its stream's tag 0x5C.
#[derive(Debug, Clone, PartialEq)]
pub struct FaceClip {
    /// The tag's header words as stored: version, size, count.
    pub header: [u32; 3],
    /// The image's system segment.
    pub system: Vec<u8>,
    /// The dictionary's name: the line's.
    pub line: String,
    /// The dictionary's hash as stored (+0x68): the line name's.
    pub hash: u32,
    /// Its one clip, and the animation that clip plays.
    pub clip: Clip,
    pub animation: Animation,
    /// The clip's properties as stored.
    pub properties: Vec<Property>,
}

impl FaceClip {
    /// The face clip in a tag 0x5C's bytes; `None` if it is not a
    /// dictionary of a clip that plays an animation.
    pub fn parse(tag: &[u8]) -> Option<FaceClip> {
        let image = FaceClipImage::parse(tag)?;
        let system = image.image.to_vec();
        let dictionary = Dictionary::read(&system)?;
        let hash = u32::from_le_bytes(system.get(0x68..0x6c)?.try_into().ok()?);
        let clip = dictionary.clips.into_iter().next()?;
        let animation = Animation::read(&system, clip.played.first()?.animation)?;
        let at = anim::at_map(&system, 0x48).first()?.1;
        let properties = properties::read(&system, at);
        Some(FaceClip { header: [image.version, image.size, image.count], system, line: dictionary.name, hash, clip, animation, properties })
    }

    /// The attribute `attribute` of the property `property` (names, hashed
    /// in lower case).
    fn attribute(&self, (property, attribute): (&str, &str)) -> Option<properties::Attribute> {
        let (property, attribute) = (hash_lower(property), hash_lower(attribute));
        self.properties.iter().find(|p| p.name == property)?.attribute(attribute)
    }

    /// Whether the clip plays out its tail after the sound ends
    /// (`VisemeContinuePostAudio`); `None` where the clip does not say.
    pub fn continues_after_sound(&self) -> Option<bool> {
        self.attribute(CONTINUE_POST_AUDIO).filter(|a| a.kind == properties::FLAG).map(|a| a.value != 0)
    }

    /// The frame filter that says which tracks the clip overrides
    /// (`FacialFilter`), by its hash; `None`: every track it has.
    pub fn facial_filter(&self) -> Option<u32> {
        self.attribute(FACIAL_FILTER).map(|a| a.value)
    }

    /// The time in seconds of the property [`LEAD_TIME`], where it has it.
    pub fn lead_time(&self) -> Option<f32> {
        let property = self.properties.iter().find(|p| p.name == LEAD_TIME)?;
        property.attribute(LEAD_TIME).filter(|a| a.kind == properties::FLOAT).map(|a| f32::from_bits(a.value))
    }

    /// Its length in seconds (the clip's: about 0.4 s longer than the
    /// line's sound).
    pub fn seconds(&self) -> f32 {
        self.clip.duration
    }

    /// The animation's frames a second.
    pub fn frames_per_second(&self) -> f32 {
        if self.animation.duration > 0.0 { self.animation.frames.saturating_sub(1) as f32 / self.animation.duration } else { 0.0 }
    }

    /// Its tracks of the kind `facialtranslation`: the face's controls.
    pub fn facial_tracks(&self) -> usize {
        let facial = hash_lower("facialtranslation");
        self.animation.tracks.iter().filter(|t| t.kind == facial).count()
    }

    /// The face's controls `time` seconds into the clip (clamped).
    pub fn controls(&self, time: f32) -> rig::Controls {
        anim::controls(&self.system, &self.clip, time)
    }
}

/// The bytes of `tag` in the bank `bank`.
fn piece(bank: &[u8], tag: adat::Tag) -> Option<&[u8]> {
    bank.get(tag.offset as usize..tag.offset as usize + tag.size as usize)
}

/// The face clip of `stream`, a stream of the bank `bank`; `None` if it
/// carries none (or it does not read).
pub fn face_clip(bank: &[u8], stream: &Stream) -> Option<FaceClip> {
    FaceClip::parse(piece(bank, stream.face?)?)
}

/// The line's name a stream's face clip states, without reading the clip
/// (its dictionary's name); `None` without one.
pub fn line_name(bank: &[u8], stream: &Stream) -> Option<String> {
    let image = FaceClipImage::parse(piece(bank, stream.face?)?)?;
    anim::dictionary_name(image.image)
}

/// The streams of a bank's header (the first bytes of `bank`) that carry
/// a face clip; 0 if it is no bank.
pub fn face_clip_count(bank: &[u8]) -> usize {
    let Ok(length) = adat::header_len(bank) else {
        return 0;
    };
    let Some(Ok(parsed)) = bank.get(..length).map(adat::Bank::parse) else {
        return 0;
    };
    parsed.streams.iter().filter(|s| s.tag(adat::TAG_FACE_CLIP).is_some()).count()
}

/// The dialogue banks among an archive's items: each audio bank one of
/// whose streams carries a face clip, by its item, with how many do.
pub fn dialogue_banks(bytes: &[u8], items: &[scan::Item]) -> Vec<(u32, usize)> {
    items
        .iter()
        .enumerate()
        .filter(|(_, item)| item.kind == scan::Kind::AudioBank && !item.packed)
        .filter_map(|(at, item)| {
            let bank = bytes.get(item.offset as usize..(item.offset + item.size) as usize)?;
            let count = face_clip_count(bank);
            (count > 0).then_some((at as u32, count))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::tests::one_animation_dictionary;

    /// A tag 0x5C around `image`, as the title stores it.
    fn tag(image: &[u8]) -> Vec<u8> {
        let mut out = adat::FACE_CLIP_MAGIC.to_vec();
        for word in [0x1f41u32, image.len() as u32 + 4, 1] {
            out.extend_from_slice(&word.to_le_bytes());
        }
        out.extend_from_slice(image);
        out
    }

    #[test]
    fn a_face_clip_reads_out_of_its_tag() {
        let clip = FaceClip::parse(&tag(&one_animation_dictionary("hello_there_01", 61))).unwrap();
        assert_eq!(clip.header, [0x1f41, clip.system.len() as u32 + 4, 1]);
        assert_eq!(clip.line, "hello_there_01");
        assert_eq!(clip.hash & STREAM_ID_MASK, stream_id("Hello_There_01"));
        assert_eq!(clip.facial_tracks(), 2);
        assert!((clip.seconds() - 1.0).abs() < 1e-6);
        assert!((clip.frames_per_second() - 60.0).abs() < 1e-3);
        assert!((clip.controls(0.5)[&hash_lower("a")][0] - 3.0).abs() < 1e-5);
        assert_eq!(clip.continues_after_sound(), Some(true));
        assert_eq!(clip.lead_time(), Some(0.25));
        assert_eq!(clip.facial_filter(), None);
        // Not an image: refused.
        assert!(FaceClip::parse(b"RSC8").is_none());
    }

    #[test]
    fn a_bank_says_which_streams_carry_a_face_clip() {
        let image = one_animation_dictionary("hello_there_01", 4);
        let face = tag(&image);
        let id = stream_id("hello_there_01");
        // A bank's header (no tables before the stream words): the line's
        // stream with its face clip tag, and a stream with no tags.
        let mut bank = adat::MAGIC.to_vec();
        for word in [0u32, 2, 16 + 8 + 8, id | 1 << 29, 7] {
            bank.extend_from_slice(&word.to_le_bytes());
        }
        let face_tag = u64::from(adat::TAG_FACE_CLIP) << 56 | (face.len() as u64) << 28 | 0x100;
        bank.extend_from_slice(&face_tag.to_le_bytes());
        bank.resize(0x100, 0);
        bank.extend_from_slice(&face);
        assert_eq!(face_clip_count(&bank), 1);
        let streams = crate::audio::streams(&bank).unwrap();
        assert_eq!(line_name(&bank, &streams[0]).as_deref(), Some("hello_there_01"));
        assert_eq!(face_clip(&bank, &streams[0]).unwrap().line, "hello_there_01");
        assert!(face_clip(&bank, &streams[1]).is_none());
        assert_eq!(face_clip_count(b"not a bank"), 0);
    }

    /// On a real dump (`VG_DUMP`, its `audio.rpf` scanned into the default
    /// cache): a sample of the dialogue banks' streams carry face clips of
    /// the face's controls at 60 frames a second, joined to their streams
    /// by the line's name, about 0.4 s longer than their sound.
    #[test]
    #[ignore]
    fn a_dumps_dialogue_streams_carry_their_face_clips() {
        let dump = std::path::PathBuf::from(std::env::var("VG_DUMP").expect("VG_DUMP"));
        let path = dump.join("audio.rpf");
        let index = scan::load(&scan::default_cache().unwrap(), &path).unwrap().expect("audio.rpf scanned");
        let file = crate::map::Mapped::open(&path).unwrap();
        let banks = dialogue_banks(file.bytes(), &index.items);
        assert!(banks.len() > 100, "{} dialogue banks", banks.len());
        let (mut streams, mut clips, mut joined, mut settling, mut continuing) = (0usize, 0usize, 0usize, Vec::new(), 0usize);
        let mut led = 0usize;
        for &(item, _) in banks.iter().step_by(40) {
            let entry = index.items[item as usize];
            let bank = file.range(entry.offset, entry.size).unwrap();
            for stream in crate::audio::streams(bank).unwrap().iter().filter(|s| s.format.is_some()) {
                streams += 1;
                let Some(clip) = face_clip(bank, stream) else {
                    continue;
                };
                clips += 1;
                joined += usize::from(clip.hash & STREAM_ID_MASK == stream.id);
                continuing += usize::from(clip.continues_after_sound() == Some(true));
                led += usize::from(clip.lead_time().is_some_and(|t| t > 0.0 && t < 1.0));
                assert!(matches!(clip.facial_tracks(), 88 | 90), "{}: {} tracks", clip.line, clip.facial_tracks());
                assert!((clip.frames_per_second() - 60.0).abs() < 0.01, "{}", clip.line);
                settling.push(f64::from(clip.seconds()) - stream.seconds().unwrap());
            }
        }
        settling.sort_by(f64::total_cmp);
        let near = settling.iter().filter(|d| (0.399..=0.4175).contains(*d)).count();
        println!("{clips} face clips of {streams} streams, {joined} joined by name, {continuing} play on after the sound, {led} with a lead time; clip minus sound {:.3} to {:.3} s, {near} within 0.40-0.42", settling[0], settling[settling.len() - 1]);
        // Those that play on are the vocal efforts' (all of theirs, most of
        // them joined by name too) and a few dialogue lines': a small share.
        assert!(continuing * 20 <= clips, "{continuing} of {clips}");
        assert!(clips * 100 >= streams * 99, "{clips} of {streams}");
        assert!(joined * 100 >= clips * 95, "{joined} of {clips}");
        assert!(led * 100 >= clips * 95, "{led} of {clips}");
        let median = settling[settling.len() / 2];
        assert!((0.40..=0.42).contains(&median), "{median}");
        assert!(near * 4 >= settling.len() * 3, "{near} of {}", settling.len());
        assert!(settling[0] > -0.1 && settling[settling.len() - 1] < 0.6);
    }
}

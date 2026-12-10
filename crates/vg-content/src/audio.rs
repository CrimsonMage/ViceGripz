//! The streams of an audio bank (`vg_game::adat`) as sound: listed
//! with their format, decoded to 16-bit samples, written as WAV.

use opus_pure::OpusDecoder;
use vg_game::adat::{self, Bank, Format, Layout, Tag};

use crate::Error;

/// One stream of a bank, as listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stream {
    /// A hash of its name.
    pub id: u32,
    pub format: Option<Format>,
    /// Where its data lies in the bank.
    pub data: Option<Tag>,
    /// Several channels interleaved in sections (`adat::Layout`): the
    /// stream decodes to all of them.
    pub interleaved: bool,
    /// For a channel of an interleaved stream (listed with no tags of its
    /// own): where it lies.
    pub channel: Option<Channel>,
    /// A spoken line's face clip (tag 0x5C, `crate::speech`).
    pub face: Option<Tag>,
}

/// Where a channel of an interleaved stream lies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Channel {
    /// The interleaved stream's layout and data tags.
    pub layout: Tag,
    pub data: Tag,
    /// Which of its channels this is.
    pub index: u8,
}

/// The codecs decoded here.
const CODECS: [u8; 4] = [
    adat::CODEC_OPUS,
    adat::CODEC_PCM16,
    adat::CODEC_FLOAT,
    adat::CODEC_XMA,
];

/// Opus always decodes at this rate.
pub const OPUS_RATE: u32 = 48_000;
/// The longest Opus frame, in samples per channel.
const MAX_FRAME: usize = 5760;

impl Stream {
    /// Its length in seconds, by its format.
    pub fn seconds(&self) -> Option<f64> {
        let f = self.format.filter(|f| f.channels > 0)?;
        let rate = if f.codec == adat::CODEC_OPUS {
            OPUS_RATE
        } else {
            u32::from(f.rate)
        };
        (rate > 0).then(|| f64::from(f.samples) / f64::from(f.channels) / f64::from(rate))
    }

    /// Why it cannot be decoded here, if it cannot.
    pub fn unreadable(&self) -> Option<&'static str> {
        match (self.format, self.data) {
            (None, _) => Some("no format"),
            (_, None) => Some("no data"),
            (Some(f), _) if self.interleaved || self.channel.is_some() => (f.codec
                != adat::CODEC_OPUS)
                .then_some("interleaved channels of a codec other than Opus"),
            (Some(f), _) if !CODECS.contains(&f.codec) => Some("a codec this reader does not know"),
            (Some(f), _) if !(1..=2).contains(&f.channels) => Some("more than two channels"),
            _ => None,
        }
    }
}

/// The streams of the bank that starts `bytes`. The channels of an
/// interleaved stream, listed without tags of their own, get its format
/// for one channel and are decoded from its data.
pub fn streams(bytes: &[u8]) -> Result<Vec<Stream>, Error> {
    let len = adat::header_len(bytes)?;
    let bank = Bank::parse(bytes.get(..len).ok_or(adat::Error::Truncated)?)?;
    let piece = |tag: Tag| bytes.get(tag.offset as usize..tag.offset as usize + tag.size as usize);
    let mut streams: Vec<Stream> = bank
        .streams
        .iter()
        .map(|s| Stream {
            id: s.id,
            format: s
                .tag(adat::TAG_FORMAT)
                .and_then(piece)
                .and_then(Format::parse),
            data: s.tag(adat::TAG_DATA),
            interleaved: s.tag(adat::TAG_INTERLEAVED).is_some(),
            channel: None,
            face: s.tag(adat::TAG_FACE_CLIP),
        })
        .collect();
    for s in &bank.streams {
        let (Some(layout_tag), Some(data)) = (s.tag(adat::TAG_INTERLEAVED), s.tag(adat::TAG_DATA))
        else {
            continue;
        };
        let Some(layout) = piece(layout_tag).and_then(Layout::parse) else {
            continue;
        };
        attach_channels(&mut streams, s.id, &layout, layout_tag, data);
    }
    Ok(streams)
}

/// Gives the interleaved stream `id` its format for all channels, and each
/// channel's own stream its format for one and where it lies.
fn attach_channels(streams: &mut [Stream], id: u32, layout: &Layout, layout_tag: Tag, data: Tag) {
    let first = layout.channels[0];
    let channels: u32 = layout
        .channels
        .iter()
        .map(|c| u32::from(c.channels.max(1)))
        .sum();
    let frames = first.samples / u32::from(first.channels.max(1));
    if let Some(container) = streams.iter_mut().find(|s| s.id == id && s.interleaved) {
        container.format = Some(Format {
            samples: frames * channels,
            rate: first.rate,
            codec: first.codec,
            channels: channels.min(255) as u8,
        });
    }
    for (index, channel) in layout.channels.iter().enumerate() {
        let Some(member) = streams
            .iter_mut()
            .find(|s| s.id == channel.id && s.data.is_none())
        else {
            continue;
        };
        member.format = Some(Format {
            samples: channel.samples,
            rate: channel.rate,
            codec: channel.codec,
            channels: channel.channels.max(1),
        });
        member.data = Some(data);
        member.channel = Some(Channel {
            layout: layout_tag,
            data,
            index: index as u8,
        });
    }
}

/// Decoded sound: 16-bit samples, channels interleaved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sound {
    pub rate: u32,
    pub channels: u16,
    pub samples: Vec<i16>,
}

impl Sound {
    pub fn seconds(&self) -> f64 {
        self.samples.len() as f64 / f64::from(self.channels.max(1)) / f64::from(self.rate.max(1))
    }

    /// A WAV file of it.
    pub fn wav(&self) -> Vec<u8> {
        let data = (self.samples.len() * 2) as u32;
        let block = self.channels * 2;
        let mut out = Vec::with_capacity(44 + data as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&self.channels.to_le_bytes());
        out.extend_from_slice(&self.rate.to_le_bytes());
        out.extend_from_slice(&(self.rate * u32::from(block)).to_le_bytes());
        out.extend_from_slice(&block.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data.to_le_bytes());
        for s in &self.samples {
            out.extend_from_slice(&s.to_le_bytes());
        }
        out
    }
}

/// Samples per channel an Opus decoder gives before the sound starts:
/// the lookahead of the encoder library at its usual settings. The bank
/// does not store the number; this one is assumed.
const OPUS_LEAD: usize = 312;

/// Decodes `stream` of the bank that starts `bytes`.
pub fn decode(bytes: &[u8], stream: &Stream) -> Result<Sound, Error> {
    if let Some(why) = stream.unreadable() {
        return Err(Error::Unsupported(why.into()));
    }
    let (Some(format), Some(tag)) = (stream.format, stream.data) else {
        return Err(Error::Corrupt("a stream without format or data"));
    };
    if let Some(channel) = stream.channel {
        return interleaved(
            bytes,
            channel.layout,
            channel.data,
            Some(usize::from(channel.index)),
        );
    }
    if stream.interleaved {
        let layout = bank_tag(bytes, stream, adat::TAG_INTERLEAVED)?;
        return interleaved(bytes, layout, tag, None);
    }
    let data = bytes
        .get(tag.offset as usize..tag.offset as usize + tag.size as usize)
        .ok_or(Error::Corrupt("a stream's data lies outside its bank"))?;
    let (rate, samples) = match format.codec {
        adat::CODEC_OPUS => (OPUS_RATE, opus(data, &format)?),
        adat::CODEC_XMA => (u32::from(format.rate), xma(data, &format)?),
        adat::CODEC_PCM16 => (u32::from(format.rate), pcm16(data)),
        _ => (u32::from(format.rate), float(data)),
    };
    Ok(Sound {
        rate,
        channels: format.channels.into(),
        samples,
    })
}

/// The tag `kind` of `stream`, found again in the bank's header.
fn bank_tag(bytes: &[u8], stream: &Stream, kind: u8) -> Result<Tag, Error> {
    let len = adat::header_len(bytes)?;
    let bank = Bank::parse(bytes.get(..len).ok_or(adat::Error::Truncated)?)?;
    bank.streams
        .iter()
        .find(|s| s.id == stream.id)
        .and_then(|s| s.tag(kind))
        .ok_or(Error::Corrupt("an interleaved stream without its layout"))
}

/// An interleaved stream's channel streams (all, or only `only`), each
/// decoded with one Opus decoder across the sections: the lead-in is
/// dropped at the start, and at each section's start the samples it
/// repeats. A channel stream may itself hold two channels.
fn interleaved(
    bytes: &[u8],
    layout_tag: Tag,
    data_tag: Tag,
    only: Option<usize>,
) -> Result<Sound, Error> {
    let piece = |tag: Tag| bytes.get(tag.offset as usize..tag.offset as usize + tag.size as usize);
    let layout = piece(layout_tag)
        .and_then(Layout::parse)
        .ok_or(Error::Corrupt("an interleaved stream's layout"))?;
    let data = piece(data_tag).ok_or(Error::Corrupt("a stream's data lies outside its bank"))?;
    let parts = layout
        .parts(data)
        .ok_or(Error::Corrupt("an interleaved stream's sections"))?;
    let wanted: Vec<usize> = match only {
        Some(index) => vec![index],
        None => (0..layout.channels.len()).collect(),
    };
    let mut decoded = Vec::with_capacity(wanted.len());
    for &index in &wanted {
        let (Some(format), Some(channel_parts)) = (layout.channels.get(index), parts.get(index))
        else {
            return Err(Error::Corrupt("no such channel"));
        };
        let width = usize::from(format.channels.max(1));
        let mut samples = opus_channel(data, channel_parts, width)?;
        samples.truncate(format.samples as usize);
        decoded.push((width, samples));
    }
    let frames = decoded
        .iter()
        .map(|(width, s)| s.len() / width)
        .min()
        .unwrap_or(0);
    let channels: usize = decoded.iter().map(|(width, _)| width).sum();
    let mut samples = Vec::with_capacity(frames * channels);
    for frame in 0..frames {
        for (width, s) in &decoded {
            samples.extend_from_slice(&s[frame * width..(frame + 1) * width]);
        }
    }
    Ok(Sound {
        rate: OPUS_RATE,
        channels: channels as u16,
        samples,
    })
}

/// One channel stream of an interleaved Opus stream, `width` channels.
fn opus_channel(data: &[u8], parts: &[adat::ChannelPart], width: usize) -> Result<Vec<i16>, Error> {
    let bad = |_| Error::Corrupt("Opus packet");
    let mut decoder = OpusDecoder::new(OPUS_RATE as i32, width).map_err(bad)?;
    let mut frame = vec![0f32; MAX_FRAME * width];
    let mut out = Vec::new();
    // Samples the previous section declares but does not hold: they open
    // this one, in the place of the lead-in a seek would skip.
    let mut owed = 0;
    for (k, part) in parts.iter().enumerate() {
        let mut decoded = Vec::new();
        for packet in adat::opus_packets(&data[part.bytes.clone()]) {
            let n = decoder.decode(packet, MAX_FRAME, &mut frame).map_err(bad)?;
            decoded.extend(frame[..n * width].iter().map(|s| to_i16(*s)));
        }
        // The skip counts every channel's samples, as the format does. It
        // is the lead-in for a decoder starting at this section; one that
        // has decoded the section before needs it only where that section
        // holds the same samples, so what it owes is kept.
        let skip = (part.skip as usize).saturating_sub(owed);
        let drop = skip + if k == 0 { OPUS_LEAD * width } else { 0 };
        owed = (part.samples as usize).saturating_sub(decoded.len());
        out.extend_from_slice(&decoded[drop.min(decoded.len())..]);
    }
    Ok(out)
}

/// Every packet, less the lead-in, cut to the format's sample count.
fn opus(data: &[u8], format: &Format) -> Result<Vec<i16>, Error> {
    let channels = usize::from(format.channels);
    let bad = |_| Error::Corrupt("Opus packet");
    let mut decoder = OpusDecoder::new(OPUS_RATE as i32, channels).map_err(bad)?;
    let mut frame = vec![0f32; MAX_FRAME * channels];
    let mut samples = Vec::with_capacity(format.samples as usize + MAX_FRAME * channels);
    for packet in adat::opus_packets(data) {
        let n = decoder.decode(packet, MAX_FRAME, &mut frame).map_err(bad)?;
        samples.extend(frame[..n * channels].iter().map(|s| to_i16(*s)));
    }
    samples.drain(..(OPUS_LEAD * channels).min(samples.len()));
    samples.truncate(format.samples as usize);
    Ok(samples)
}

fn to_i16(sample: f32) -> i16 {
    (sample.clamp(-1.0, 1.0) * 32767.0) as i16
}

/// Every frame of the stream's XMA2 packets, cut to the format's sample
/// count; a frame that does not decode is silence, and a stream of which
/// none does is an error.
fn xma(data: &[u8], format: &Format) -> Result<Vec<i16>, Error> {
    use vg_formats::xma;
    let mut decoder = xma::Decoder::new(usize::from(format.channels), u32::from(format.rate));
    let first = xma::packet(data, 0).ok_or(Error::Corrupt("no XMA packet"))?;
    let mut at = Some(32 + first.first_frame_bit as usize);
    let (mut samples, mut frames, mut good) = (Vec::new(), 0u32, 0u32);
    while let Some(frame) = at.and_then(|bit| xma::read_frame(data, bit)) {
        frames += 1;
        let decoded = decoder.decode(&frame.data, frame.bits, &mut samples);
        good += u32::from(decoded.is_ok());
        at = frame.next;
    }
    decoder.flush(&mut samples);
    if frames == 0 || good == 0 {
        return Err(Error::Corrupt("no XMA frame decodes"));
    }
    samples.truncate(format.samples as usize * usize::from(format.channels));
    Ok(samples)
}

fn pcm16(data: &[u8]) -> Vec<i16> {
    data.chunks_exact(2)
        .map(|s| i16::from_le_bytes([s[0], s[1]]))
        .collect()
}

/// Float samples can pass full scale; they are cut to it.
fn float(data: &[u8]) -> Vec<i16> {
    data.chunks_exact(4)
        .map(|s| to_i16(f32::from_le_bytes([s[0], s[1], s[2], s[3]])))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use opus_pure::{Application, OpusEncoder};

    /// A bank with one mono Opus stream of a 440 Hz tone, and the number
    /// of samples encoded.
    fn bank() -> (Vec<u8>, usize) {
        let mut encoder = OpusEncoder::new(48_000, 1, Application::Audio).unwrap();
        let mut data = Vec::new();
        let mut block = Vec::new();
        let frames = 50;
        for f in 0..frames {
            let pcm: Vec<f32> = (0..960)
                .map(|i| {
                    (((f * 960 + i) as f32) * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.5
                })
                .collect();
            let mut packet = vec![0u8; 1500];
            let n = encoder.encode(&pcm, 960, &mut packet).unwrap();
            if block.len() + 2 + n > adat::OPUS_BLOCK {
                block.resize(adat::OPUS_BLOCK, 0);
                data.append(&mut block);
            }
            block.extend_from_slice(&(n as u16).to_le_bytes());
            block.extend_from_slice(&packet[..n]);
        }
        block.resize(adat::OPUS_BLOCK, 0);
        data.append(&mut block);

        let samples = frames * 960;
        let mut format = vec![0u8; 32];
        format[..4].copy_from_slice(&(samples as u32).to_le_bytes());
        format[8..10].copy_from_slice(&32000u16.to_le_bytes());
        format[28] = adat::CODEC_OPUS;
        format[29] = 1;

        let mut bytes = adat::MAGIC.to_vec();
        for word in [0u32, 2, 16 + 8 + 16, 0x77 | 2 << 29, 0x88] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        let tag = |kind: u8, offset: u64, size: u64| {
            (u64::from(kind) << 56 | size << 28 | offset).to_le_bytes()
        };
        bytes.extend_from_slice(&tag(adat::TAG_FORMAT, 0x40, 32));
        bytes.extend_from_slice(&tag(adat::TAG_DATA, 0x800, data.len() as u64));
        bytes.resize(0x40, 0);
        bytes.extend_from_slice(&format);
        bytes.resize(0x800, 0);
        bytes.extend_from_slice(&data);
        (bytes, samples)
    }

    #[test]
    fn a_tone_comes_back_out_of_a_bank() {
        let (bytes, samples) = bank();
        let list = streams(&bytes).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, 0x77);
        assert_eq!(list[0].unreadable(), None);
        assert!((list[0].seconds().unwrap() - 1.0).abs() < 1e-9);
        assert_eq!(list[1].unreadable(), Some("no format"));
        assert!(decode(&bytes, &list[1]).is_err());

        let sound = decode(&bytes, &list[0]).unwrap();
        assert_eq!((sound.rate, sound.channels), (48_000, 1));
        // The encoder's lead-in is cut, and what the last packet lacks of it.
        assert_eq!(sound.samples.len(), samples - OPUS_LEAD);
        // A tone of half scale: its RMS is near 0.35 of full scale, and it
        // crosses zero about 880 times a second.
        let body = &sound.samples[4800..];
        let rms = (body.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / body.len() as f64)
            .sqrt()
            / 32768.0;
        assert!((0.25..0.45).contains(&rms), "{rms}");
        let crossings = body.windows(2).filter(|w| (w[0] < 0) != (w[1] < 0)).count();
        let per_second = crossings as f64 / (body.len() as f64 / 48_000.0);
        assert!((840.0..920.0).contains(&per_second), "{per_second}");

        // The same bank with plain 16-bit samples in its data.
        let mut plain = bytes.clone();
        plain[0x40 + 28] = adat::CODEC_PCM16;
        plain[0x800..0x804].copy_from_slice(&[0x34, 0x12, 0xff, 0xff]);
        let pcm = decode(&plain, &streams(&plain).unwrap()[0]).unwrap();
        assert_eq!(
            (pcm.rate, pcm.samples[0], pcm.samples[1]),
            (32_000, 0x1234, -1)
        );
        plain[0x40 + 28] = adat::CODEC_FLOAT;
        plain[0x800..0x804].copy_from_slice(&0.5f32.to_le_bytes());
        let float = decode(&plain, &streams(&plain).unwrap()[0]).unwrap();
        assert_eq!(float.samples[0], 16383);
        // Bytes that are no XMA packets give an error or sound, no panic.
        plain[0x40 + 28] = adat::CODEC_XMA;
        let _ = decode(&plain, &streams(&plain).unwrap()[0]);
        plain[0x800..0x1000].fill(0xff);
        let _ = decode(&plain, &streams(&plain).unwrap()[0]);
        // Codec 9 is not known.
        plain[0x40 + 28] = 9;
        assert!(streams(&plain).unwrap()[0].unreadable().is_some());

        let wav = sound.wav();
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(wav.len(), 44 + sound.samples.len() * 2);
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 48_000);
    }

    /// Opus packet blocks of `frames` 20 ms frames of a tone at `pitch`.
    fn tone_blocks(pitch: f32, frames: usize) -> Vec<Vec<u8>> {
        let mut encoder = OpusEncoder::new(48_000, 1, Application::Audio).unwrap();
        let (mut blocks, mut block) = (Vec::new(), Vec::new());
        for f in 0..frames {
            let pcm: Vec<f32> = (0..960)
                .map(|i| {
                    (((f * 960 + i) as f32) * pitch * std::f32::consts::TAU / 48_000.0).sin() * 0.5
                })
                .collect();
            let mut packet = vec![0u8; 1500];
            let n = encoder.encode(&pcm, 960, &mut packet).unwrap();
            if block.len() + 2 + n > adat::OPUS_BLOCK {
                block.resize(adat::OPUS_BLOCK, 0);
                blocks.push(std::mem::take(&mut block));
            }
            block.extend_from_slice(&(n as u16).to_le_bytes());
            block.extend_from_slice(&packet[..n]);
        }
        block.resize(adat::OPUS_BLOCK, 0);
        blocks.push(block);
        blocks
    }

    /// One section of interleaved data: its header block, then each
    /// channel's blocks; `pad_to` blocks in all when given.
    fn section(channels: &[&[Vec<u8>]], samples: u32, pad_to: Option<usize>) -> Vec<u8> {
        let mut out = Vec::new();
        for blocks in channels {
            for word in [u32::MAX, blocks.len() as u32, 0, samples, 0, 0] {
                out.extend_from_slice(&word.to_le_bytes());
            }
        }
        for _ in channels.iter().flat_map(|blocks| blocks.iter()) {
            out.extend_from_slice(&0u32.to_le_bytes());
        }
        out.resize(adat::OPUS_BLOCK, 0);
        for blocks in channels {
            for block in blocks.iter() {
                out.extend_from_slice(block);
            }
        }
        if let Some(blocks) = pad_to {
            out.resize(blocks * adat::OPUS_BLOCK, 0);
        }
        out
    }

    #[test]
    fn a_section_short_of_its_count_is_continued_not_skipped() {
        let blocks = tone_blocks(440.0, 100);
        let data: Vec<u8> = blocks.concat();
        let cut = blocks.len() / 2 * adat::OPUS_BLOCK;
        let frames = |bytes: &[u8]| adat::opus_packets(bytes).count() * 960;
        let (first, second) = (frames(&data[..cut]), frames(&data[cut..]));
        let whole = [adat::ChannelPart {
            bytes: 0..data.len(),
            skip: 0,
            samples: (first + second) as u32,
        }];
        let whole = opus_channel(&data, &whole, 1).unwrap();
        let part = |bytes, skip: usize, samples: usize| adat::ChannelPart {
            bytes,
            skip: skip as u32,
            samples: samples as u32,
        };
        // The first section declares 960 samples it does not hold, and the
        // second opens with them: nothing is dropped.
        let owing = [
            part(0..cut, 0, first + 960),
            part(cut..data.len(), 960, second + 960),
        ];
        assert_eq!(opus_channel(&data, &owing, 1).unwrap(), whole);
        // A section that holds all it declares: the next one's skip goes.
        let even = [part(0..cut, 0, first), part(cut..data.len(), 960, second)];
        assert_eq!(
            opus_channel(&data, &even, 1).unwrap().len(),
            whole.len() - 960
        );
    }

    #[test]
    fn interleaved_channels_decode_together_and_alone() {
        let (low, high) = (tone_blocks(440.0, 100), tone_blocks(660.0, 100));
        let (low_a, low_b) = low.split_at(low.len() / 2);
        let (high_a, high_b) = high.split_at(high.len() / 2);
        // Sections as long as the longer half and a block more: the last
        // section is the shorter one, as in the title's banks.
        let section_blocks = 2 + low_b.len() + high_b.len();
        let mut data = section(&[low_a, high_a], 48_000, Some(section_blocks));
        data.extend(section(&[low_b, high_b], 48_000, None));
        let mut layout = Vec::new();
        for word in [2u32, (section_blocks * adat::OPUS_BLOCK) as u32, 2] {
            layout.extend_from_slice(&word.to_le_bytes());
        }
        for id in [0x11u32, 0x22] {
            layout.extend_from_slice(&id.to_le_bytes());
            layout.extend_from_slice(&96_000u32.to_le_bytes());
            layout.extend_from_slice(&[0, 0, 0x80, 0xbb, adat::CODEC_OPUS, 1, 0xff, 0xff]);
        }
        // A bank of three streams: the interleaved one with its layout and
        // data tags, then its two channels with none.
        let mut bytes = adat::MAGIC.to_vec();
        for word in [0u32, 3, 16 + 12 + 16, 2 << 29, 0x11, 0x22] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        let tag = |kind: u8, offset: u64, size: u64| {
            (u64::from(kind) << 56 | size << 28 | offset).to_le_bytes()
        };
        bytes.extend_from_slice(&tag(adat::TAG_INTERLEAVED, 0x400, layout.len() as u64));
        bytes.extend_from_slice(&tag(adat::TAG_DATA, 0x800, data.len() as u64));
        bytes.resize(0x400, 0);
        bytes.extend_from_slice(&layout);
        bytes.resize(0x800, 0);
        bytes.extend_from_slice(&data);

        let list = streams(&bytes).unwrap();
        assert!(list.iter().all(|s| s.unreadable().is_none()), "{list:?}");
        assert_eq!(list[0].format.map(|f| f.channels), Some(2));
        let both = decode(&bytes, &list[0]).unwrap();
        assert_eq!(both.channels, 2);
        let crossings = |samples: Vec<i16>| {
            let body = &samples[4800..];
            let n = body.windows(2).filter(|w| (w[0] < 0) != (w[1] < 0)).count();
            n as f64 / (body.len() as f64 / 48_000.0)
        };
        let channel = |k: usize| {
            both.samples
                .iter()
                .skip(k)
                .step_by(2)
                .copied()
                .collect::<Vec<i16>>()
        };
        assert!((840.0..920.0).contains(&crossings(channel(0))));
        assert!((1280.0..1360.0).contains(&crossings(channel(1))));
        // Each channel's own stream decodes to that channel alone.
        let alone = decode(&bytes, &list[2]).unwrap();
        assert_eq!(alone.channels, 1);
        assert_eq!(alone.samples, channel(1));
    }
}

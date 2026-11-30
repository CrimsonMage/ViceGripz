//! `check`: decode textures and count what fails.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::Result;
use vg_content::textures::TextureFile;
use vg_content::{Kind, pixels, stats};

#[derive(Default)]
struct Tally {
    entries: u64,
    decoded: u64,
    mips: u64,
    /// By format: entries tried, entries with every readable mip decoded.
    formats: BTreeMap<u32, (u64, u64)>,
    failures: BTreeMap<String, u64>,
}

/// Decodes every mip that can be read of the entry (first slice).
fn decode(file: &TextureFile, entry: &vg_game::ttpf::Entry) -> Result<u64, String> {
    let plan = file.plan(entry).map_err(|e| e.to_string())?;
    let mut mips = 0;
    for mip in plan.mips() {
        file.decode(entry, mip, 0)
            .map_err(|e| format!("{e} ({})", pixels::format_name(entry.format)))?;
        mips += 1;
    }
    Ok(mips)
}

fn check_file(path: &Path, every: usize, tally: &mut Tally) -> Result<()> {
    let file = TextureFile::open(path)?;
    for entry in file.entries().iter().step_by(every.max(1)) {
        tally.entries += 1;
        let by_format = tally.formats.entry(entry.format).or_default();
        by_format.0 += 1;
        match decode(&file, entry) {
            Ok(mips) => {
                tally.decoded += 1;
                tally.mips += mips;
                by_format.1 += 1;
            }
            Err(reason) => *tally.failures.entry(reason).or_default() += 1,
        }
    }
    Ok(())
}

#[derive(Default)]
struct AudioTally {
    banks: u64,
    streams: u64,
    /// Streams by codec number (`None`: no format tag).
    codecs: BTreeMap<Option<u8>, u64>,
    unreadable: BTreeMap<&'static str, u64>,
    tried: u64,
    decoded: u64,
    seconds: f64,
    failures: BTreeMap<String, u64>,
}

/// Lists the streams of every audio bank a scan found in `file` and
/// decodes every `every`th readable one.
fn check_audio(file: &Path, cache: &Path, every: usize, tally: &mut AudioTally) -> Result<()> {
    let Some(index) = vg_content::scan::load(cache, file)? else {
        println!("{}: not scanned", file.display());
        return Ok(());
    };
    let mapped = vg_content::map::Mapped::open(file)?;
    let banks = index
        .items
        .iter()
        .filter(|i| i.kind == vg_content::scan::Kind::AudioBank);
    for item in banks {
        let Some(bank) = mapped.range(item.offset, item.size) else {
            continue;
        };
        tally.banks += 1;
        for stream in vg_content::audio::streams(bank)? {
            tally.streams += 1;
            *tally
                .codecs
                .entry(stream.format.map(|f| f.codec))
                .or_default() += 1;
            if let Some(why) = stream.unreadable() {
                *tally.unreadable.entry(why).or_default() += 1;
                continue;
            }
            if !(tally.streams as usize).is_multiple_of(every.max(1)) {
                continue;
            }
            tally.tried += 1;
            match vg_content::audio::decode(bank, &stream) {
                Ok(sound) => {
                    tally.decoded += 1;
                    tally.seconds += sound.seconds();
                }
                Err(e) => *tally.failures.entry(e.to_string()).or_default() += 1,
            }
        }
    }
    Ok(())
}

fn print_audio(tally: &AudioTally, every: usize) {
    if tally.banks == 0 {
        return;
    }
    println!(
        "audio banks      {} ({} streams)",
        tally.banks, tally.streams
    );
    for (codec, n) in &tally.codecs {
        match codec {
            Some(c) => println!("  codec {c:<13} {n}"),
            None => println!("  no format tag      {n}"),
        }
    }
    for (why, n) in &tally.unreadable {
        println!("  not decoded {n}: {why}");
    }
    println!(
        "streams tried    {} (every {every}), decoded {} ({:.0} s of sound)",
        tally.tried, tally.decoded, tally.seconds
    );
    for (reason, n) in &tally.failures {
        println!("  failed {n}: {reason}");
    }
}

pub fn run(path: &Path, every: usize, cache: &Path) -> Result<()> {
    let files = if path.is_dir() {
        stats::files(path)?
    } else {
        vec![path.to_path_buf()]
    };
    let mut tally = Tally::default();
    let mut audio = AudioTally::default();
    for file in files {
        match Kind::of_file(&file)? {
            Kind::Textures => {}
            Kind::Archive => {
                check_audio(&file, cache, every, &mut audio)?;
                continue;
            }
            Kind::Other => continue,
        }
        let before = (tally.entries, tally.decoded);
        if let Err(e) = check_file(&file, every, &mut tally) {
            println!("{}: {e}", file.display());
            continue;
        }
        println!(
            "{}: {} of {} decoded",
            file.display(),
            tally.decoded - before.1,
            tally.entries - before.0
        );
    }
    println!("entries tried    {} (every {every})", tally.entries);
    println!("decoded          {} ({} mips)", tally.decoded, tally.mips);
    for (format, (tried, ok)) in &tally.formats {
        println!("  {:<19} {ok} of {tried}", pixels::format_name(*format));
    }
    for (reason, n) in &tally.failures {
        println!("  failed {n}: {reason}");
    }
    print_audio(&audio, every);
    Ok(())
}

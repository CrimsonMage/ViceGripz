//! The shader records of a file (`vg_game::sgd5`: found by their
//! marker, so the archive that holds them needs no readable index), and a
//! record as text: its container, its native programs and their
//! instructions (`vg_gfx10`).

use std::fmt::Write;
use std::path::Path;

use vg_game::sgd5;
use vg_gfx10::gfx10::{self, Instruction};
use vg_gfx10::{Container, HwStage, NativeProgram, native_programs};

use crate::Error;
use crate::map::Mapped;

/// A shader record, as listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    /// Offset of the record's marker in the file.
    pub offset: usize,
    pub name: Option<String>,
    /// The record's type byte (meaning not known).
    pub kind: u8,
    /// Bytes packed in the file and of the container they unpack to.
    pub packed: usize,
    pub unpacked: usize,
}

pub struct ShaderFile {
    file: Mapped,
}

/// Listing the records reads the whole file once; callers search files
/// up to this size unasked.
pub const SEARCH_LIMIT: u64 = 2 << 30;

/// A record's name is at most 255 bytes, with its length, a NUL, the type
/// byte and a size before the marker.
const BEFORE_MARKER: usize = 255 + 7;
const AFTER_MARKER: usize = 12;

impl ShaderFile {
    pub fn open(path: &Path) -> Result<ShaderFile, Error> {
        Ok(ShaderFile {
            file: Mapped::open(path)?,
        })
    }

    pub fn path(&self) -> &Path {
        self.file.path()
    }

    /// Every record, in file order. Reads the whole file once.
    pub fn programs(&self) -> Vec<Program> {
        sgd5::records(self.file.bytes())
            .map(|r| Program {
                offset: r.offset,
                name: r.name.map(str::to_owned),
                kind: r.kind,
                packed: r.packed_len(),
                unpacked: r.unpacked_len(),
            })
            .collect()
    }

    /// The container of `program`, unpacked.
    pub fn container(&self, program: &Program) -> Result<Vec<u8>, Error> {
        let bytes = self.file.bytes();
        let start = program.offset.saturating_sub(BEFORE_MARKER);
        let end = (program.offset + AFTER_MARKER + program.packed).min(bytes.len());
        let window = bytes
            .get(start..end)
            .ok_or(Error::Corrupt("no such record"))?;
        sgd5::records(window)
            .find(|r| r.offset == program.offset - start)
            .ok_or(Error::Corrupt("no record at this offset"))?
            .unpack()
            .ok_or(Error::Corrupt("the record's stream does not unpack"))
    }

    /// The hardware stages of the native programs in `program`.
    pub fn stages(&self, program: &Program) -> Result<Vec<HwStage>, Error> {
        let bytes = self.container(program)?;
        Ok(native(&bytes)?.iter().map(|n| n.stage).collect())
    }

    /// `program` as text: parts, native programs, and with `instructions`
    /// their decoded code.
    pub fn describe(&self, program: &Program, instructions: bool) -> Result<String, Error> {
        let bytes = self.container(program)?;
        let mut text = String::new();
        let name = program.name.as_deref().unwrap_or("(no name)");
        let _ = writeln!(text, "{name}");
        let _ = writeln!(
            text,
            "record at {:#x}, type {:#04x}, {} B packed, {} B container",
            program.offset, program.kind, program.packed, program.unpacked
        );
        for n in &native(&bytes)? {
            describe_native(&mut text, n, instructions);
        }
        Ok(text)
    }
}

fn shader_error(e: vg_gfx10::ShaderError) -> Error {
    Error::Unsupported(e.to_string())
}

fn native(container: &[u8]) -> Result<Vec<NativeProgram>, Error> {
    let container = Container::parse(container).map_err(shader_error)?;
    match container.code_part() {
        Some(part) => native_programs(part.data).map_err(shader_error),
        None => Ok(Vec::new()),
    }
}

fn describe_native(text: &mut String, n: &NativeProgram, instructions: bool) {
    let _ = writeln!(
        text,
        "\n{:?}: {} B of code, {} lanes, {} VGPRs, {} root parameters, {} resources",
        n.stage,
        n.code.len(),
        if n.wave64 { 64 } else { 32 },
        n.vgprs,
        n.layout.len(),
        n.used.len()
    );
    if !instructions {
        return;
    }
    match gfx10::decode(&n.code) {
        Ok(list) => {
            for i in &list {
                let _ = writeln!(text, "{}", instruction(i, n.wave64));
            }
        }
        Err(e) => {
            let _ = writeln!(text, "  (not decoded: {e})");
        }
    }
    let _ = writeln!(text, "root parameters and resources:");
    for p in &n.layout {
        let _ = writeln!(text, "  {p:?}");
    }
    for u in &n.used {
        let _ = writeln!(text, "  {u:?}");
    }
}

fn instruction(i: &Instruction, wave64: bool) -> String {
    let words: Vec<_> = i.words.iter().map(|w| format!("{w:08X}")).collect();
    let text = match i.name() {
        Some(_) => i.text(wave64),
        None => format!("<{:?} {:#x}>", i.encoding, i.opcode),
    };
    format!("  {:06x}: {:<44} {text}", i.offset, words.join(" "))
}

/// The names of the materials' shaders the shader archives under `path`
/// (a folder, or one archive) hold, by the hash a material names its
/// shader with: from the shaders' descriptions (`sgd5::shader_blocks`),
/// and the programs named `<shader>:<entry>`. Shown, never kept.
pub fn names(path: &Path) -> std::collections::HashMap<u32, String> {
    let mut out = std::collections::HashMap::new();
    let files = if path.is_dir() {
        crate::stats::files(path).unwrap_or_default()
    } else {
        vec![path.to_path_buf()]
    };
    for file in files {
        let small = std::fs::metadata(&file).is_ok_and(|m| m.len() <= SEARCH_LIMIT);
        if !small || crate::Kind::of_file(&file).ok() != Some(crate::Kind::Archive) {
            continue;
        }
        let Ok(shaders) = ShaderFile::open(&file) else {
            continue;
        };
        let programs = shaders.programs();
        for program in &programs {
            if let Some((shader, _)) = program.name.as_deref().and_then(|n| n.split_once(':')) {
                out.insert(crate::schema::hash(&shader.to_lowercase()), shader.to_owned());
            }
        }
        // Every material shader's description names it, whether or not a
        // program does.
        for block in sgd5::shader_blocks(shaders.file.bytes(), programs.len() as u32) {
            out.entry(crate::schema::hash(&block.name.to_lowercase())).or_insert_with(|| block.name.to_owned());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    /// An SGD5 record as the engine stores it, around a stored deflate
    /// block.
    fn record(name: &str, kind: u8, payload: &[u8]) -> Vec<u8> {
        let mut packed = vec![1];
        packed.extend_from_slice(&(payload.len() as u16).to_le_bytes());
        packed.extend_from_slice(&(!(payload.len() as u16)).to_le_bytes());
        packed.extend_from_slice(payload);
        let n = (packed.len() + 12) as u32;
        let mut out = vec![name.len() as u8 + 1];
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&[0, kind]);
        out.extend_from_slice(&n.to_le_bytes());
        out.extend_from_slice(&0x000D_DCE7u32.to_le_bytes());
        out.extend_from_slice(&n.to_le_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&packed);
        out
    }

    #[test]
    fn records_are_listed_and_unpacked_by_offset() {
        let mut bytes = vec![0x11; 700];
        bytes.extend_from_slice(sgd5::MAGIC);
        bytes.extend(record("VS_first_00aa_Wrapped", 0x32, b"one"));
        bytes.extend(record("CS_second_00bb_Wrapped", 0x3c, &[9; 500]));
        bytes.extend_from_slice(&[0x22; 64]);
        let mut f = tempfile::NamedTempFile::new().unwrap();
        f.write_all(&bytes).unwrap();

        let file = ShaderFile::open(f.path()).unwrap();
        let list = file.programs();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name.as_deref(), Some("VS_first_00aa_Wrapped"));
        assert_eq!((list[1].kind, list[1].unpacked), (0x3c, 500));
        assert_eq!(list[1].packed, 505);
        assert_eq!(file.container(&list[0]).unwrap(), b"one");
        assert_eq!(file.container(&list[1]).unwrap(), vec![9; 500]);
        // Not a shader container: reported, not a panic.
        assert!(matches!(file.stages(&list[0]), Err(Error::Unsupported(_))));
        assert!(matches!(
            file.describe(&list[1], true),
            Err(Error::Unsupported(_))
        ));
        let gone = Program {
            offset: 40,
            ..list[0].clone()
        };
        assert!(matches!(file.container(&gone), Err(Error::Corrupt(_))));
    }
}

//! What the shader lab records of each translated program
//! (`index.jsonl` beside the IR pack, one JSON line per program): its
//! name and stage, whether it translated, the approximations it makes,
//! and its **bindings**: each WGSL binding's D3D class (`t`/`u`/`b`/`s`,
//! `c` the root constants, `h` a descriptor heap, `r` a root view),
//! register and space where the program states them, kind, stride, and
//! **where the value arrives on the console** (`key`): the root
//! constants, a root view by user-data register, or a descriptor table by
//! the user-data register holding its pointer and the byte offset into
//! it. The lab's README ("Cache format") is the reference.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::BufRead as _;
use std::path::Path;

/// Where a binding's value arrives on the console (the lab's `key`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// The root constants, as user-data registers (`user_data[i]`).
    UserData,
    /// A view in the descriptor table whose pointer is in user-data
    /// register `ud`, `offset` bytes in (32 bytes a descriptor).
    Table { ud: u32, offset: u32 },
    /// A root view: its address in user-data register `ud`.
    Root { ud: u32 },
    /// A descriptor heap indexed at run time, its base in register `ud`.
    Heap { ud: u32 },
    /// A sampler whose four descriptor words are in the program.
    Sampler { words: [u32; 4] },
    /// The lab's choice between table views met at a merge: per option the
    /// user-data register and the offset of a `Table` view.
    Choice { options: Vec<(u32, u32)> },
    /// Anything the reader does not take apart (kept as the lab wrote it).
    Other(String),
}

impl Source {
    /// The lab's text for a key: `UserData`, `Table { ud: 9, offset: 96 }`,
    /// `Root { ud: 11 }`, `Heap { ud: 15, kind: ... }`,
    /// `Sampler { words: [182, 0, 0, 0] }`.
    pub fn parse(text: &str) -> Source {
        let numbers = |text: &str| -> Vec<u32> {
            text.split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty()).filter_map(|s| s.parse().ok()).collect()
        };
        let head = text.split_whitespace().next().unwrap_or("");
        // A heap's key ends with its kind, whose words hold no numbers
        // before the register.
        let first = |text: &str| numbers(text.split(',').next().unwrap_or("")).first().copied();
        match (head, numbers(text).as_slice()) {
            ("UserData", _) => Source::UserData,
            ("Table", [ud, offset]) => Source::Table { ud: *ud, offset: *offset },
            ("Root", [ud]) => Source::Root { ud: *ud },
            ("Heap", _) if first(text).is_some() => Source::Heap { ud: first(text).unwrap_or(0) },
            ("Sampler", [a, b, c, d]) => Source::Sampler { words: [*a, *b, *c, *d] },
            ("Choice", [_, ..]) if numbers(text).len() % 2 == 0 => Source::Choice { options: numbers(text).chunks_exact(2).map(|p| (p[0], p[1])).collect() },
            _ => Source::Other(text.to_owned()),
        }
    }
}

/// One binding of a program, as the lab lists it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct Binding {
    /// The WGSL binding number (its group follows from the kind: the
    /// heaps in group 2, the views' strides in group 1, the rest 0).
    pub binding: u32,
    pub class: String,
    pub register: Option<u32>,
    pub space: Option<u32>,
    pub kind: String,
    pub stride: u32,
    pub written: bool,
    #[serde(rename = "key")]
    pub key_text: String,
    /// An image's memory bound as a storage buffer (the lab's runtime
    /// contract 6, from its round 5 packs): a header, then the texels
    /// addressed linearly, for the program's image atomics.
    #[serde(default)]
    pub image_memory: Option<ImageMemory>,
    /// The console's own descriptor words of a table or heap (the lab's
    /// runtime contract 9, from round 5 packs): what the program reads a
    /// descriptor's fields from as numbers.
    #[serde(default)]
    pub descriptor_table: Option<DescriptorTable>,
    /// Its group where the lab states it (from its 0a0a63e packs: the
    /// choice strides at group 1); else 0 or 2 by its kind.
    #[serde(default)]
    pub group: Option<u32>,
    /// A descriptor-choice buffer array's first word in the choice
    /// strides (`choice_view_info`, contract 11 from 0a0a63e), one word
    /// per option.
    #[serde(default)]
    pub view_info_base: Option<u32>,
}

/// Where a descriptor table binding's words come from: the user-data
/// register holding its pointer, and whether it is a heap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
pub struct DescriptorTable {
    pub ud: u32,
    pub heap: bool,
}

/// The shape of an image whose memory a binding holds.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct ImageMemory {
    pub dim: String,
    pub texel_bytes: u32,
    pub header_bytes: u32,
}

impl Binding {
    /// Where its value arrives on the console.
    pub fn source(&self) -> Source {
        Source::parse(&self.key_text)
    }
}

/// The lab's approximation key of the f16 interpolant layout its round 5
/// packs use (contract 10): dwords 0-1's halves in the location's own
/// components (no split needed).
pub const F16_IN_COMPONENTS: &str = "f16 interpolants: halves of dwords 0-1 at components 2*dword+half of the location";

/// One program's record.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
pub struct Program {
    #[serde(rename = "key")]
    pub key_hex: String,
    pub program: u32,
    pub name: String,
    pub stage: String,
    pub ok: bool,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub approximations: BTreeMap<String, u64>,
    #[serde(default)]
    pub bindings: Vec<Binding>,
    /// The loop headers (offsets) whose exit test never changes, as the
    /// lab finds them (from its round 5g packs; `None` in older ones).
    #[serde(default)]
    pub invariant_loop_exits: Option<Vec<u64>>,
    /// Each descriptor word the program reads and what serves its bits
    /// (the lab's `desc_reads`, from its 8dfe7cf packs; `None` in older
    /// ones).
    #[serde(default)]
    pub desc_reads: Option<Vec<DescRead>>,
    /// A mesh program's compute form, where the lab made one (contract 10,
    /// from its 8dfe7cf packs): its pack entry, the dump buffer's binding
    /// and words a workgroup, the locations in dump order and the most
    /// vertices and primitives a workgroup emits.
    #[serde(default)]
    pub compute_program: Option<u32>,
    #[serde(default)]
    pub dump_binding: Option<DumpBinding>,
    #[serde(default)]
    pub dump_stride_words: Option<u32>,
    #[serde(default)]
    pub dump_locations: Option<Vec<u32>>,
    #[serde(default)]
    pub mesh_max: Option<[u32; 2]>,
    /// The line's format (the lab's `meta_version`; absent: 1).
    #[serde(default)]
    pub meta_version: Option<u32>,
    /// What each binding is, from version 2 (`roles.rs`).
    #[serde(default)]
    pub roles: Option<Vec<super::roles::Role>>,
}

/// How a program's bindings are told apart: by register, in packs whose
/// lines carry no roles, or by the role of each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Labels<'a> {
    Registers,
    /// The binding's role (`None`: the lab lists none for it).
    Role(Option<&'a super::roles::Role>),
}

/// Where a compute form's dump buffer is bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
pub struct DumpBinding {
    pub group: u32,
    pub binding: u32,
}

/// One descriptor word a program reads, as the lab records it: the
/// descriptor (`T#`, `V#`), the word, the bits it observes from the
/// descriptor table and their fields, and what serves them (`query`,
/// `desc_table` or `unobserved`).
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
pub struct DescRead {
    #[serde(default)]
    pub source: serde_json::Value,
    pub descriptor: String,
    pub word: u32,
    #[serde(default)]
    pub table_bits: String,
    #[serde(default)]
    pub table_fields: Vec<String>,
    pub served: String,
}

impl DescRead {
    /// The bits read from the descriptor table (0 where none).
    pub fn table_mask(&self) -> u32 {
        u32::from_str_radix(self.table_bits.trim_start_matches("0x"), 16).unwrap_or(0)
    }
}

impl Program {
    /// The binding numbered `binding` of group 0 or 2 (the groups the lab
    /// lists by number alone).
    pub fn binding(&self, binding: u32) -> Option<&Binding> {
        self.bindings.iter().find(|b| b.binding == binding && b.group != Some(1))
    }

    /// How binding `binding` of `group` is told apart (`Labels`).
    pub fn labels(&self, group: u32, binding: u32) -> Labels<'_> {
        match &self.roles {
            Some(roles) if self.meta_version.is_some_and(|v| v >= super::roles::ROLES_VERSION) => Labels::Role(roles.iter().find(|r| r.group == group && r.binding == binding)),
            _ => Labels::Registers,
        }
    }

    /// The binding numbered `binding` of group 1, where the lab lists one
    /// (the choice strides); group 1 is otherwise `view_info`, unlisted.
    pub fn group_one_binding(&self, binding: u32) -> Option<&Binding> {
        self.bindings.iter().find(|b| b.binding == binding && b.group == Some(1))
    }

    /// The choice strides (`choice_view_info`, contract 11): for each
    /// descriptor-choice buffer array, word `view_info_base + k` holds the
    /// stride of option k's table view, as this program records that view
    /// where it binds it plainly too (0 where it does not: a view this
    /// path binds zeros to, read the same at any stride).
    pub fn choice_strides(&self) -> Vec<u32> {
        let mut words = Vec::new();
        for choice in &self.bindings {
            let (Source::Choice { options }, Some(base)) = (choice.source(), choice.view_info_base) else { continue };
            for (k, (ud, offset)) in options.into_iter().enumerate() {
                let stride = self.bindings.iter().find(|b| b.source() == (Source::Table { ud, offset })).map_or(0, |b| b.stride);
                let at = base as usize + k;
                if words.len() <= at {
                    words.resize(at + 1, 0);
                }
                words[at] = stride;
            }
        }
        words
    }
}

/// The key a line is about, from its start (`{"key":"<16 hex>"`), without
/// parsing the rest of it.
fn line_key(line: &str) -> Option<u64> {
    let hex = line.strip_prefix("{\"key\":\"")?.get(..16)?;
    u64::from_str_radix(hex, 16).ok()
}

/// The records of the programs of `keys` (every native program of each
/// container), read from the index at `path`; lines of other keys are
/// skipped unparsed.
pub fn read(path: &Path, keys: &HashSet<u64>) -> Result<HashMap<(u64, u32), Program>, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut out = HashMap::new();
    for line in std::io::BufReader::new(file).lines() {
        let line = line.map_err(|e| format!("{}: {e}", path.display()))?;
        if !line_key(&line).is_some_and(|k| keys.contains(&k)) {
            continue;
        }
        let program: Program = serde_json::from_str(&line).map_err(|e| format!("{}: {e}", path.display()))?;
        let key = u64::from_str_radix(&program.key_hex, 16).map_err(|e| e.to_string())?;
        out.insert((key, program.program), program);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_taken_apart() {
        assert_eq!(Source::parse("UserData"), Source::UserData);
        assert_eq!(Source::parse("Table { ud: 9, offset: 96 }"), Source::Table { ud: 9, offset: 96 });
        assert_eq!(Source::parse("Root { ud: 11 }"), Source::Root { ud: 11 });
        assert_eq!(Source::parse("Heap { ud: 15, kind: \"Texture { dim: \\\"2d\\\", array: false, ms: false }\" }"), Source::Heap { ud: 15 });
        assert_eq!(Source::parse("Sampler { words: [182, 12582912, 407896064, 2147483648] }"), Source::Sampler { words: [182, 12582912, 407896064, 2147483648] });
        assert!(matches!(Source::parse("Choice { a, b }"), Source::Other(_)));
        assert_eq!(Source::parse("Choice { opts: [(8, 2496), (9, 0)], kind: \"Buffer\" }"), Source::Choice { options: vec![(8, 2496), (9, 0)] });
    }

    #[test]
    fn a_line_is_read_only_for_a_wanted_key() {
        let line = r#"{"key":"00000000000000ab","program":0,"name":"PS_x","stage":"Ps","ok":true,"approximations":{"a":2},"bindings":[{"binding":0,"class":"c","register":null,"space":null,"kind":"Buffer","stride":0,"written":false,"atomic":false,"key":"UserData"}]}"#;
        assert_eq!(line_key(line), Some(0xab));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.jsonl");
        std::fs::write(&path, format!("{line}\n{}\n", line.replace("ab\"", "cd\""))).unwrap();
        let read = read(&path, &HashSet::from([0xab])).unwrap();
        assert_eq!(read.len(), 1);
        let program = &read[&(0xab, 0)];
        assert_eq!((program.name.as_str(), program.ok), ("PS_x", true));
        assert_eq!(program.binding(0).map(Binding::source), Some(Source::UserData));
    }

    #[test]
    fn choice_strides_are_the_options_table_views_strides() {
        let line = r#"{"key":"00000000000000ab","program":0,"name":"PS_x","stage":"Ps","ok":true,"bindings":[
            {"binding":2,"class":"t","register":3,"space":0,"kind":"Buffer","stride":48,"written":false,"key":"Table { ud: 8, offset: 2496 }"},
            {"binding":50,"class":"x","register":null,"space":null,"kind":"Buffer","stride":0,"written":false,"key":"Choice { opts: [(8, 2496), (9, 0)], kind: \"Buffer\" }","stride_from":"choice_view_info","view_info_base":0,"view_info_count":2},
            {"binding":2,"group":1,"class":"h","register":null,"space":null,"kind":"Buffer","stride":4,"written":false,"key":"ChoiceViewInfo","words":2}]}"#.replace('\n', "");
        let program: Program = serde_json::from_str(&line).unwrap();
        assert_eq!(program.choice_strides(), vec![48, 0]);
        // Binding 2 of group 0 is the table view, of group 1 the strides.
        assert_eq!(program.binding(2).map(|b| b.stride), Some(48));
        assert_eq!(program.group_one_binding(2).map(|b| b.key_text.as_str()), Some("ChoiceViewInfo"));
    }

    #[test]
    fn descriptor_reads_are_read() {
        let text = r#"{"source":{"ud":8,"offset":1600},"descriptor":"V#","word":3,"query_bits":"0x00000000","query_fields":[],"table_bits":"0x00511000","table_fields":["format"],"served":"desc_table"}"#;
        let read: DescRead = serde_json::from_str(text).unwrap();
        assert_eq!((read.descriptor.as_str(), read.word, read.table_mask(), read.served.as_str()), ("V#", 3, 0x0051_1000, "desc_table"));
    }

    #[test]
    fn roles_label_bindings_only_from_their_version() {
        let line = r#"{"key":"00000000000000ab","program":0,"name":"MS_x","stage":"Ms","ok":true,"meta_version":2,"roles":[{"group":0,"binding":9,"role":"records_current","stride":64,"layout":"turn_columns_translation_w"}]}"#;
        let program: Program = serde_json::from_str(line).unwrap();
        assert!(matches!(program.labels(0, 9), Labels::Role(Some(r)) if r.role == super::super::roles::Kind::RecordsCurrent));
        assert_eq!(program.labels(0, 3), Labels::Role(None));
        let older: Program = serde_json::from_str(&line.replace(r#""meta_version":2,"#, "")).unwrap();
        assert_eq!(older.labels(0, 9), Labels::Registers);
    }

    #[test]
    fn an_image_memory_binding_is_read() {
        let text = r#"{"binding":3,"class":"u","register":1,"space":1,"kind":"Buffer","stride":0,"written":true,"atomic":true,"key":"Table { ud: 9, offset: 0 }","image_memory":{"dim":"2d","texel_bytes":8,"header_bytes":256}}"#;
        let binding: Binding = serde_json::from_str(text).unwrap();
        assert_eq!(binding.image_memory, Some(ImageMemory { dim: "2d".into(), texel_bytes: 8, header_bytes: 256 }));
    }
}

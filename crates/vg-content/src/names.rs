//! A dictionary of names, gathered at run time from what the plain
//! payloads say, to name the hashes the files hold.
//!
//! The files keep the names of types, members, models, scenario types
//! and much else only as hashes (`schema::hash`, one-at-a-time; content
//! names over the name in lower case). The names themselves are said in
//! places: the plain XML and text payloads the scan finds in any
//! archive, and each drawable's own image (its name as text). This
//! module collects every identifier-like string of those, hashes it both
//! as written and in lower case, and keeps the table in the cache folder
//! (never in the repository). It also notes, per XML payload, which of
//! the hashes a caller asks about (archetypes, scenario types) the file
//! names and in which element, so a viewer can say where a thing is
//! defined.
//!
//! Collisions: a 32-bit hash names a wrong thing now and then. A model's
//! own name is taken before a word of an XML payload, which is taken
//! before one of a text payload; tokens without a letter or shorter than
//! three characters are not kept, and a text payload is read only if it
//! is text through and through (pixel data the scan calls text is not).

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::schema::{hash, hash_lower};

/// Where a name was read, in the order of trust.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Source {
    /// A drawable's own name in its image.
    Model = 0,
    /// A plain XML payload.
    Xml = 1,
    /// A plain text payload.
    Text = 2,
    /// Composed of the words of the plain payloads (`compose.rs`).
    Composed = 3,
    /// A member of an archive the scan has no payload at, decoded by the
    /// native table reader (`gather.rs`, harvest).
    Member = 4,
}

impl Source {
    fn of(n: u8) -> Source {
        match n {
            0 => Source::Model,
            1 => Source::Xml,
            3 => Source::Composed,
            4 => Source::Member,
            _ => Source::Text,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Source::Model => "a model's image",
            Source::Xml => "a plain XML payload",
            Source::Text => "a plain text payload",
            Source::Composed => "words of the plain payloads, composed",
            Source::Member => "a member the native tables give",
        }
    }
}

/// The two ways a name is hashed.
const LOWER: u8 = 1;
const EXACT: u8 = 2;

/// Shortest and longest token kept.
const SHORTEST: usize = 3;
const LONGEST: usize = 160;

fn is_name_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'@' | b'/' | b'.' | b':' | b'-')
}

fn is_separator(b: u8) -> bool {
    matches!(b, b'@' | b'/' | b'.' | b':' | b'-')
}

fn worth_keeping(t: &str) -> bool {
    (SHORTEST..=LONGEST).contains(&t.len()) && t.bytes().any(|b| b.is_ascii_alphabetic())
}

/// The identifier-like strings of `bytes`: runs of letters, digits and
/// `_ @ / . : -`, each whole and each of its parts between `@ / . : -`
/// (a path's folders, a clip set's words), trimmed of separators at the
/// ends.
pub fn tokens(bytes: &[u8]) -> Vec<&str> {
    let mut out = Vec::new();
    for run in bytes.split(|&b| !is_name_byte(b)) {
        let start = run.iter().position(|&b| !is_separator(b)).unwrap_or(run.len());
        let end = run.iter().rposition(|&b| !is_separator(b)).map_or(start, |e| e + 1);
        let Ok(whole) = std::str::from_utf8(&run[start..end.max(start)]) else {
            continue;
        };
        if worth_keeping(whole) {
            out.push(whole);
        }
        if whole.bytes().any(is_separator) {
            out.extend(whole.split(|c: char| c.is_ascii() && is_separator(c as u8)).filter(|p| worth_keeping(p)));
        }
    }
    out
}

/// Whether `bytes` read as text: nearly every byte printable, white
/// space, a zero (lists of names padded with zeros) or part of a UTF-8
/// sequence, and at least half of them printable. Pixel data that
/// starts with letters is not (its alpha bytes are 0xff).
pub fn is_text(bytes: &[u8]) -> bool {
    let printable = |b: u8| (0x20..0x7f).contains(&b) || matches!(b, b'\t' | b'\n' | b'\r');
    let good = bytes.iter().filter(|&&b| printable(b) || b == 0 || (0x80..0xf5).contains(&b)).count();
    let shown = bytes.iter().filter(|&&b| printable(b)).count();
    !bytes.is_empty() && good * 100 >= bytes.len() * 98 && shown * 2 >= bytes.len()
}

/// Names by hash, being gathered.
#[derive(Debug, Default)]
pub struct Collector {
    /// By (hash, LOWER or EXACT): the name and where it was read.
    map: HashMap<(u32, u8), (Box<str>, Source)>,
}

impl Collector {
    /// Adds a name, hashed as written and in lower case. A name read
    /// from a less trusted source does not replace one there.
    pub fn add(&mut self, name: &str, source: Source) {
        let lower = hash_lower(name);
        self.put((lower, LOWER), name, source);
        self.put((hash(name), EXACT), name, source);
    }

    /// Keeps the more trusted name for a hash; between two of one
    /// source the first in order, so the dictionary does not depend on
    /// which thread read what first.
    fn put(&mut self, key: (u32, u8), name: &str, source: Source) {
        match self.map.get_mut(&key) {
            Some(old) if (old.1, &*old.0) <= (source, name) => {}
            Some(old) => *old = (name.into(), source),
            None => {
                self.map.insert(key, (name.into(), source));
            }
        }
    }

    /// Takes in what another collector gathered.
    pub fn merge(&mut self, other: Collector) {
        if self.map.is_empty() {
            self.map = other.map;
            return;
        }
        for ((h, how), (name, source)) in other.map {
            self.put((h, how), &name, source);
        }
    }

    /// Adds every token of `bytes`.
    pub fn add_text(&mut self, bytes: &[u8], source: Source) {
        for t in tokens(bytes) {
            self.add(t, source);
        }
    }

    pub fn finish(self) -> Dictionary {
        let mut rows: Vec<((u32, u8), (Box<str>, Source))> = self.map.into_iter().collect();
        rows.sort_unstable_by_key(|r| r.0);
        let mut out = Dictionary::default();
        for ((h, how), (name, source)) in rows {
            out.push(h, how | (source as u8) << 4, &name);
        }
        out
    }
}

/// One name of a [`Dictionary`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Entry {
    hash: u32,
    start: u32,
    len: u16,
    /// LOWER or EXACT, and the source above bit 4.
    how: u8,
}

/// Names by hash, ready to be asked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dictionary {
    /// In the order of (hash, how).
    entries: Vec<Entry>,
    text: String,
}

impl Dictionary {
    fn push(&mut self, hash: u32, how: u8, name: &str) {
        let len = name.len().min(usize::from(u16::MAX));
        self.entries.push(Entry {
            hash,
            start: self.text.len() as u32,
            len: len as u16,
            how,
        });
        self.text.push_str(&name[..len]);
    }

    fn find(&self, hash: u32, how: u8) -> Option<&Entry> {
        let at = self.entries.partition_point(|e| (e.hash, e.how & 3) < (hash, how));
        self.entries.get(at).filter(|e| e.hash == hash && e.how & 3 == how)
    }

    fn text_of(&self, e: &Entry) -> &str {
        self.text.get(e.start as usize..e.start as usize + usize::from(e.len)).unwrap_or("")
    }

    /// A name whose lower-case hash is `hash` (content: models, scenario
    /// types, ...).
    pub fn lower(&self, hash: u32) -> Option<&str> {
        self.find(hash, LOWER).map(|e| self.text_of(e))
    }

    /// A name whose hash as written is `hash` (types and members).
    pub fn exact(&self, hash: u32) -> Option<&str> {
        self.find(hash, EXACT).map(|e| self.text_of(e))
    }

    /// Where the lower-case name of `hash` was read.
    pub fn source(&self, hash: u32) -> Option<Source> {
        self.find(hash, LOWER).map(|e| Source::of(e.how >> 4))
    }

    /// Names kept (each counted once per way it is hashed).
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Every name kept by its lower-case hash, as written.
    pub fn lower_names(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().filter(|e| e.how & 3 == LOWER).map(|e| self.text_of(e))
    }

    /// Names kept by their lower-case hash from each source, by source.
    pub fn by_source(&self) -> [usize; 5] {
        let mut out = [0; 5];
        for e in self.entries.iter().filter(|e| e.how & 3 == LOWER) {
            out[Source::of(e.how >> 4) as usize] += 1;
        }
        out
    }

    /// Whether composed names were added (`add_composed`).
    pub fn has_composed(&self) -> bool {
        self.entries.iter().any(|e| Source::of(e.how >> 4) == Source::Composed)
    }

    /// Adds composed names (lower case), each by its lower-case hash,
    /// where no name is kept for it.
    pub fn add_composed(&mut self, names: &[(u32, String)]) {
        self.add_composed_as(names, LOWER);
    }

    /// Adds composed names of types, each by its hash as written, where no
    /// name is kept for it.
    pub fn add_composed_types(&mut self, names: &[(u32, String)]) {
        self.add_composed_as(names, EXACT);
    }

    fn add_composed_as(&mut self, names: &[(u32, String)], how: u8) {
        let mut rows: Vec<(u32, u8, String)> = self.entries.iter().map(|e| (e.hash, e.how, self.text_of(e).to_owned())).collect();
        for (h, name) in names.iter().filter(|(h, _)| self.find(*h, how).is_none()) {
            rows.push((*h, how | (Source::Composed as u8) << 4, name.clone()));
        }
        rows.sort_by_key(|r| (r.0, r.1 & 3));
        let mut out = Dictionary::default();
        for (h, how, name) in rows {
            out.push(h, how, &name);
        }
        *self = out;
    }

    /// Takes in the names of `other` where none is kept for their hash.
    pub fn absorb(&mut self, other: &Dictionary) {
        let mut rows: Vec<(u32, u8, String)> = self.entries.iter().map(|e| (e.hash, e.how, self.text_of(e).to_owned())).collect();
        rows.extend(other.entries.iter().filter(|e| self.find(e.hash, e.how & 3).is_none()).map(|e| (e.hash, e.how, other.text_of(e).to_owned())));
        rows.sort_by_key(|r| (r.0, r.1 & 3));
        let mut out = Dictionary::default();
        for (h, how, name) in rows {
            out.push(h, how, &name);
        }
        *self = out;
    }

    /// Keeps the names `keep(hash, source)` wants; the rest is let go.
    pub fn retain(&mut self, keep: impl Fn(u32, Source) -> bool) {
        let old = std::mem::take(self);
        for e in &old.entries {
            if keep(e.hash, Source::of(e.how >> 4)) {
                self.push(e.hash, e.how, old.text_of(e));
            }
        }
        self.entries.shrink_to_fit();
        self.text.shrink_to_fit();
    }
}

/// A hash an XML payload names, and where in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Reference {
    /// The hash named (of the name in lower case).
    pub named: u32,
    /// The hash as written of the file's root element, of the element
    /// (or the attribute) the name stands in, and of the list it is an
    /// item of (0 where there is none).
    pub root: u32,
    pub element: u32,
    pub list: u32,
}

/// The name of the element whose start tag begins at `at` (just after
/// the `<`).
fn tag_name(bytes: &[u8], at: usize) -> &str {
    let end = bytes[at..].iter().position(|&b| !(b.is_ascii_alphanumeric() || b == b'_' || b == b':')).map_or(bytes.len(), |e| at + e);
    std::str::from_utf8(&bytes[at..end]).unwrap_or("")
}

/// The root element's name: the first start tag that is no declaration
/// or comment.
pub fn root_element(bytes: &[u8]) -> &str {
    let mut at = 0;
    while let Some(lt) = bytes[at..].iter().position(|&b| b == b'<') {
        let start = at + lt + 1;
        if bytes.get(start).is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_') {
            return tag_name(bytes, start);
        }
        at = start;
    }
    ""
}

/// Where the token at `at` stands: the attribute it is the value of
/// (inside a tag), else the element whose text it is; and the element
/// that holds that one's start, the list it is an item of (the parent
/// of an `Item`).
fn context(bytes: &[u8], at: usize) -> (String, String) {
    let before = &bytes[..at];
    let lt = before.iter().rposition(|&b| b == b'<');
    let gt = before.iter().rposition(|&b| b == b'>');
    let inside_tag = matches!((lt, gt), (Some(l), Some(g)) if l > g) || (lt.is_some() && gt.is_none());
    if inside_tag {
        // An attribute: the name before `="`.
        let eq = before.iter().rposition(|&b| b == b'=');
        let name_end = eq.unwrap_or(at);
        let name_start = before[..name_end].iter().rposition(|&b| b.is_ascii_whitespace()).map_or(0, |s| s + 1);
        let attribute = std::str::from_utf8(&before[name_start..name_end]).unwrap_or("").to_owned();
        let element = lt.map_or("", |l| tag_name(bytes, l + 1)).to_owned();
        return (attribute, element);
    }
    // The open tags before it, innermost last.
    let mut open: Vec<&str> = Vec::new();
    let mut i = 0;
    while let Some(l) = before[i..].iter().position(|&b| b == b'<') {
        let s = i + l + 1;
        let close = before.get(s) == Some(&b'/');
        let name = tag_name(bytes, s + usize::from(close));
        let end = before[s..].iter().position(|&b| b == b'>').map_or(before.len(), |e| s + e);
        let empty = end > 0 && before.get(end - 1) == Some(&b'/');
        if close {
            if let Some(p) = open.iter().rposition(|n| *n == name) {
                open.truncate(p);
            }
        } else if !name.is_empty() && !empty {
            open.push(name);
        }
        i = end.max(s);
    }
    let element = open.last().copied().unwrap_or("").to_owned();
    let list = open.iter().rev().find(|n| !n.eq_ignore_ascii_case("item") && **n != element.as_str()).copied().unwrap_or("").to_owned();
    (element, list)
}

/// The hashes `wanted` an XML payload names: per token whose lower-case
/// hash is wanted, where it stands. The names of the root and the
/// elements are added to `names` (they are tokens of the file anyway).
pub fn references(bytes: &[u8], wanted: &dyn Fn(u32) -> bool) -> Vec<Reference> {
    let root = hash(root_element(bytes));
    let mut out: Vec<Reference> = Vec::new();
    let base = bytes.as_ptr() as usize;
    for t in tokens(bytes) {
        let named = hash_lower(t);
        if !wanted(named) {
            continue;
        }
        let at = t.as_ptr() as usize - base;
        let (element, list) = context(bytes, at);
        let r = Reference {
            named,
            root,
            element: hash(&element),
            list: if list.is_empty() { 0 } else { hash(&list) },
        };
        if !out.contains(&r) {
            out.push(r);
        }
    }
    out
}

/// What the objects of the world carry, per archetype: the types of
/// their extensions and the scenario types of the points those hold
/// ([`crate::marks::carried`]), gathered over every directory.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Carried {
    /// The archetype's hash.
    pub archetype: u32,
    /// Extension types (hashes), each once.
    pub extensions: Vec<u32>,
    /// Scenario types of the points its extensions hold, with how many.
    pub scenarios: Vec<(u32, u32)>,
}

/// The dictionary and what it was gathered with.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Names {
    pub dictionary: Dictionary,
    pub references: Vec<Reference>,
    pub carried: Vec<Carried>,
    /// Payloads read: XML, text, model images, directories.
    pub read: [u64; 4],
    /// The scenario types the scenario info files define, by type: the
    /// lower-case hash of the file's name without folders and extension
    /// (`sit`, `lean`, `animals_bird`), in the order of the types (kept
    /// after the rest; read through the native tables, `gather.rs`).
    pub scenario_files: Vec<(u32, u32)>,
    /// The props the scenario types place at their points, in the order
    /// of the types (`scenario_info::props`; kept after the files).
    pub point_props: Vec<crate::scenario_info::PointProp>,
}

impl Names {
    /// The props the scenario type `scenario` places at its points.
    pub fn props_of(&self, scenario: u32) -> &[crate::scenario_info::PointProp] {
        let first = self.point_props.partition_point(|p| p.scenario < scenario);
        let count = self.point_props[first..].iter().take_while(|p| p.scenario == scenario).count();
        &self.point_props[first..first + count]
    }

    /// The file that defines the scenario type `scenario`: its name's
    /// lower-case hash.
    pub fn scenario_file(&self, scenario: u32) -> Option<u32> {
        let at = self.scenario_files.partition_point(|s| s.0 < scenario);
        self.scenario_files.get(at).filter(|s| s.0 == scenario).map(|s| s.1)
    }

    /// What an archetype carries, if anything.
    pub fn carried_by(&self, archetype: u32) -> Option<&Carried> {
        let at = self.carried.partition_point(|c| c.archetype < archetype);
        self.carried.get(at).filter(|c| c.archetype == archetype)
    }

    /// The references to `named`.
    pub fn references_to(&self, named: u32) -> impl Iterator<Item = &Reference> {
        let at = self.references.partition_point(|r| r.named < named);
        self.references[at..].iter().take_while(move |r| r.named == named)
    }

    /// A reference in words: `root (list / element)`.
    pub fn reference_text(&self, r: &Reference) -> String {
        let name = |h: u32| self.dictionary.exact(h).map_or_else(|| format!("{h:08x}"), str::to_owned);
        let mut path = Vec::new();
        if r.list != 0 {
            path.push(name(r.list));
        }
        path.push(name(r.element));
        format!("{} ({})", name(r.root), path.join(" / "))
    }

    /// Sorts what was gathered so it can be asked.
    pub fn settle(&mut self) {
        self.references.sort_unstable_by_key(|r| (r.named, r.root, r.element, r.list));
        self.references.dedup();
        self.carried.sort_unstable_by_key(|c| c.archetype);
    }
}

/// Merges what records of one archetype carry.
pub fn merge_carried(found: impl IntoIterator<Item = Carried>) -> Vec<Carried> {
    let mut by: HashMap<u32, (Vec<u32>, HashMap<u32, u32>)> = HashMap::new();
    for c in found {
        let entry = by.entry(c.archetype).or_default();
        entry.0.extend(c.extensions);
        for (s, n) in c.scenarios {
            *entry.1.entry(s).or_default() += n;
        }
    }
    let mut out: Vec<Carried> = by
        .into_iter()
        .map(|(archetype, (mut extensions, scenarios))| {
            extensions.sort_unstable();
            extensions.dedup();
            let mut scenarios: Vec<(u32, u32)> = scenarios.into_iter().collect();
            scenarios.sort_unstable();
            Carried { archetype, extensions, scenarios }
        })
        .collect();
    out.sort_unstable_by_key(|c| c.archetype);
    out
}

pub(crate) const MAGIC: &[u8; 8] = b"VVNAMES1";

/// Where the names gathered for a world whose archives have the
/// fingerprint `key` are kept.
pub fn path(cache: &Path, key: u64) -> PathBuf {
    cache.join(format!("names-{key:016x}.dict"))
}

/// A fingerprint of a set of archives: their file names, sizes and
/// times (not their folders: a dump moved or renamed keeps its
/// dictionary).
pub fn fingerprint(archives: &[PathBuf]) -> u64 {
    fingerprint_by(archives, |a| a.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
}

/// The fingerprint the dictionary was kept under before: by the
/// archives' whole paths.
pub fn legacy_fingerprint(archives: &[PathBuf]) -> u64 {
    fingerprint_by(archives, |a| a.to_string_lossy().into_owned())
}

fn fingerprint_by(archives: &[PathBuf], name: impl Fn(&Path) -> String) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |bytes: &[u8]| {
        for &b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    };
    for a in archives {
        eat(name(a).as_bytes());
        if let Ok(meta) = std::fs::metadata(a) {
            eat(&meta.len().to_le_bytes());
            let t = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
            eat(&t.to_le_bytes());
        }
    }
    h
}

/// Where the dictionary of a set of archives is kept under `cache`; one
/// kept under the old name is taken over.
pub fn locate(cache: &Path, archives: &[PathBuf]) -> PathBuf {
    let new = path(cache, fingerprint(archives));
    crate::cachekey::adopt(&path(cache, legacy_fingerprint(archives)), &new);
    new
}

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

/// Writes `names` to `path`.
pub fn save(path: &Path, names: &Names) -> std::io::Result<()> {
    let d = &names.dictionary;
    let mut out = MAGIC.to_vec();
    for n in names.read {
        out.extend_from_slice(&n.to_le_bytes());
    }
    for n in [d.entries.len(), d.text.len(), names.references.len(), names.carried.len()] {
        out.extend_from_slice(&(n as u64).to_le_bytes());
    }
    for e in &d.entries {
        put_u32(&mut out, e.hash);
        put_u32(&mut out, e.start);
        out.extend_from_slice(&e.len.to_le_bytes());
        out.push(e.how);
        out.push(0);
    }
    out.extend_from_slice(d.text.as_bytes());
    for r in &names.references {
        for v in [r.named, r.root, r.element, r.list] {
            put_u32(&mut out, v);
        }
    }
    for c in &names.carried {
        for v in [c.archetype, c.extensions.len() as u32, c.scenarios.len() as u32] {
            put_u32(&mut out, v);
        }
        c.extensions.iter().for_each(|&v| put_u32(&mut out, v));
        for &(s, n) in &c.scenarios {
            put_u32(&mut out, s);
            put_u32(&mut out, n);
        }
    }
    // Kept after the rest: a reader before them stops short of them.
    out.extend_from_slice(SCENARIO_FILES);
    out.extend_from_slice(&(names.scenario_files.len() as u64).to_le_bytes());
    for &(s, f) in &names.scenario_files {
        put_u32(&mut out, s);
        put_u32(&mut out, f);
    }
    out.extend_from_slice(POINT_PROPS);
    out.extend_from_slice(&(names.point_props.len() as u64).to_le_bytes());
    for p in &names.point_props {
        let floats = p.offset.iter().chain(&p.rotation).map(|v| v.to_bits());
        [p.scenario, p.model].into_iter().chain(floats).for_each(|v| put_u32(&mut out, v));
    }
    let partial = path.with_extension("partial");
    std::fs::File::create(&partial)?.write_all(&out)?;
    std::fs::rename(partial, path)
}

/// A reader of little-endian numbers that stops at the end.
struct Cursor<'a>(&'a [u8]);

impl Cursor<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let (head, rest) = (self.0.get(..n)?, self.0.get(n..)?);
        self.0 = rest;
        Some(head)
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
}

/// Reads the names kept at `path`; `None` if there are none or they do
/// not read.
pub fn load(path: &Path) -> Option<Names> {
    let mut bytes = Vec::new();
    std::fs::File::open(path).ok()?.read_to_end(&mut bytes).ok()?;
    parse(&bytes)
}

fn parse(bytes: &[u8]) -> Option<Names> {
    let mut c = Cursor(bytes);
    (c.take(8)? == MAGIC).then_some(())?;
    let mut names = Names::default();
    for n in &mut names.read {
        *n = c.u64()?;
    }
    let [entries, text, references, carried] = [c.u64()?, c.u64()?, c.u64()?, c.u64()?].map(|n| n as usize);
    let d = &mut names.dictionary;
    d.entries.reserve(entries.min(bytes.len() / 12));
    for _ in 0..entries {
        let (hash, start) = (c.u32()?, c.u32()?);
        let rest = c.take(4)?;
        d.entries.push(Entry { hash, start, len: u16::from_le_bytes([rest[0], rest[1]]), how: rest[2] });
    }
    d.text = String::from_utf8(c.take(text)?.to_vec()).ok()?;
    for _ in 0..references {
        names.references.push(Reference { named: c.u32()?, root: c.u32()?, element: c.u32()?, list: c.u32()? });
    }
    for _ in 0..carried {
        let (archetype, e, s) = (c.u32()?, c.u32()? as usize, c.u32()? as usize);
        let extensions = (0..e).map(|_| c.u32()).collect::<Option<Vec<u32>>>()?;
        let scenarios = (0..s).map(|_| Some((c.u32()?, c.u32()?))).collect::<Option<Vec<(u32, u32)>>>()?;
        names.carried.push(Carried { archetype, extensions, scenarios });
    }
    if c.take(4) == Some(SCENARIO_FILES) {
        let count = c.u64()? as usize;
        names.scenario_files = (0..count).map(|_| Some((c.u32()?, c.u32()?))).collect::<Option<Vec<_>>>()?;
    }
    if c.take(4) == Some(POINT_PROPS) {
        let count = c.u64()? as usize;
        let mut prop = || {
            let (scenario, model) = (c.u32()?, c.u32()?);
            let mut floats = [0.0f32; 6];
            for v in &mut floats {
                *v = f32::from_bits(c.u32()?);
            }
            Some(crate::scenario_info::PointProp { scenario, model, offset: [floats[0], floats[1], floats[2]], rotation: [floats[3], floats[4], floats[5]] })
        };
        names.point_props = (0..count).map(|_| prop()).collect::<Option<Vec<_>>>()?;
    }
    Some(names)
}

/// The tag of the scenario files' section.
const SCENARIO_FILES: &[u8] = b"SCEN";
/// The tag of the scenario types' props' section (after the files').
const POINT_PROPS: &[u8] = b"PROP";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_identifiers_and_their_parts() {
        let found = tokens(b"<Item key=\"prop_made_up_01a\">pack:/walk@stand@made_up/clip_a.clip</Item> 42 ab x_1");
        assert!(found.contains(&"prop_made_up_01a"));
        assert!(found.contains(&"Item"));
        assert!(found.contains(&"pack:/walk@stand@made_up/clip_a.clip"));
        for part in ["pack", "walk", "stand", "made_up", "clip_a", "clip"] {
            assert!(found.contains(&part), "{part} in {found:?}");
        }
        // Too short, or no letter.
        assert!(!found.contains(&"42") && !found.contains(&"ab"));
        assert!(found.contains(&"x_1"));
    }

    #[test]
    fn text_is_told_from_pixels() {
        assert!(is_text(b"<Root>\n  <A>made up</A>\n</Root>\n"));
        assert!(is_text("caf\u{e9} cr\u{e8}me".as_bytes()));
        assert!(!is_text(&[0x5f, 0x52, 0x3c, 0xff].repeat(50)));
        assert!(!is_text(b""));
        assert!(is_text(b"pack:/made@up/a.clip\0\0\0\0pack:/made@up/b.clip\0\0\0\0"));
        assert!(!is_text(&[0u8; 64]));
    }

    #[test]
    fn names_answer_by_either_hash_and_the_trusted_source_wins() {
        let mut c = Collector::default();
        c.add("Made_Up_Name", Source::Text);
        c.add("made_up_name", Source::Model);
        c.add("CMadeUpType", Source::Xml);
        let d = c.finish();
        assert_eq!(d.lower(hash_lower("MADE_UP_NAME")), Some("made_up_name"));
        assert_eq!(d.source(hash_lower("made_up_name")), Some(Source::Model));
        assert_eq!(d.exact(hash("Made_Up_Name")), Some("Made_Up_Name"));
        assert_eq!(d.exact(hash("CMadeUpType")), Some("CMadeUpType"));
        assert_eq!(d.lower(hash("CMadeUpType")), None, "a type is asked by its exact hash");
        let mut kept = d.clone();
        kept.retain(|h, _| h == hash_lower("made_up_name"));
        assert_eq!(kept.lower(hash_lower("made_up_name")), Some("made_up_name"));
        assert_eq!(kept.exact(hash("CMadeUpType")), None);
    }

    #[test]
    fn references_say_where_a_name_stands() {
        let xml = br#"<?xml version="1.0"?>
<CMadeUpManager>
  <Things>
    <Item key="prop_thing_01a"><Kind>WATER</Kind></Item>
    <Item><modelName>prop_other_02b</modelName></Item>
  </Things>
</CMadeUpManager>"#;
        let wanted = [hash_lower("prop_thing_01a"), hash_lower("prop_other_02b")];
        let found = references(xml, &|h| wanted.contains(&h));
        assert_eq!(root_element(xml), "CMadeUpManager");
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(found[0], Reference { named: wanted[0], root: hash("CMadeUpManager"), element: hash("key"), list: hash("Item") });
        assert_eq!(found[1], Reference { named: wanted[1], root: hash("CMadeUpManager"), element: hash("modelName"), list: hash("Things") });
    }

    #[test]
    fn names_are_kept_and_read_back() {
        let mut c = Collector::default();
        c.add("made_up", Source::Xml);
        let mut names = Names {
            dictionary: c.finish(),
            references: vec![Reference { named: 3, root: 1, element: 2, list: 0 }],
            carried: merge_carried([
                Carried { archetype: 9, extensions: vec![5, 4], scenarios: vec![(7, 1)] },
                Carried { archetype: 9, extensions: vec![4], scenarios: vec![(7, 2), (8, 1)] },
            ]),
            scenario_files: vec![(7, 11), (8, 12)],
            point_props: vec![crate::scenario_info::PointProp { scenario: 7, model: 21, offset: [0.5, 0.0, 0.9], rotation: [0.0, 0.0, -90.0] }],
            read: [1, 2, 3, 4],
        };
        names.settle();
        assert_eq!(names.carried_by(9).map(|c| (c.extensions.clone(), c.scenarios.clone())), Some((vec![4, 5], vec![(7, 3), (8, 1)])));
        assert_eq!(names.references_to(3).count(), 1);
        assert_eq!((names.props_of(7).len(), names.props_of(8).len()), (1, 0));
        let dir = tempfile::tempdir().unwrap();
        let file = path(dir.path(), 0xabc);
        save(&file, &names).unwrap();
        assert_eq!(load(&file), Some(names));
    }
}

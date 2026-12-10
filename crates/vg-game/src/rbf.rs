//! `RBF0`: the engine's binary XML (the hair databases, among other
//! data files). After an 8-byte header (`RBF0`, the marker `fb ff`, a
//! u16 version) the file is a run of tokens, each starting with two
//! bytes:
//!
//! ```text
//! ff ff              closes the open element
//! fd ff  u32 n, n bytes   raw data of the open element (a string with
//!                    its NUL, or an array such as `vector2_array`)
//! i  t               a value of name i and type t; the first use of a
//!                    name (i = the number of names so far) is followed
//!                    by u16 n and the name's n bytes
//! ```
//!
//! A value's type `t` says what follows: 0x00 an element opens (three
//! u16, the last its attribute count, not needed to read it), 0x10 an
//! integer (i64), 0x20 true, 0x30 false (nothing follows), 0x40 a float
//! (f64), 0x50 three f32, 0x60 a string (u16 n, n bytes). A name keeps
//! no type of its own: the same name may hold an integer in one element
//! and a float in the next. The root element's close ends the file.

/// The four bytes a file starts with.
pub const MAGIC: &[u8; 4] = b"RBF0";
/// Bytes before the first token: the magic, the marker, the version.
const HEADER: usize = 8;
/// The marker after the magic.
const MARKER: [u8; 2] = [0xfb, 0xff];
/// The first byte of a close and of raw data (each then 0xff).
const CLOSE: u8 = 0xff;
const DATA: u8 = 0xfd;
/// Value types.
const OPEN: u8 = 0x00;
const INTEGER: u8 = 0x10;
const TRUE: u8 = 0x20;
const FALSE: u8 = 0x30;
const FLOAT: u8 = 0x40;
const VECTOR: u8 = 0x50;
const TEXT: u8 = 0x60;
/// The deepest nesting read (the files seen nest five deep).
const MOST_DEPTH: usize = 64;

/// A value an element holds.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Integer(i64),
    Float(f64),
    Flag(bool),
    Vector([f32; 3]),
    Text(String),
}

/// An element: its name, its values in file order, the elements inside
/// it, and its raw data blocks.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Element {
    pub name: String,
    pub values: Vec<(String, Value)>,
    pub children: Vec<Element>,
    pub data: Vec<Vec<u8>>,
}

impl Element {
    /// The first element inside named `name`.
    pub fn child(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.name == name)
    }

    /// The elements inside named `name`, in order.
    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Element> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }

    /// The first value named `name`.
    pub fn value(&self, name: &str) -> Option<&Value> {
        self.values.iter().find(|(n, _)| n == name).map(|(_, v)| v)
    }

    /// The value `name` as a number, an integer or a float.
    pub fn number(&self, name: &str) -> Option<f64> {
        match self.value(name)? {
            Value::Integer(v) => Some(*v as f64),
            Value::Float(v) => Some(*v),
            _ => None,
        }
    }

    /// The value `name` as three floats.
    pub fn vector(&self, name: &str) -> Option<[f32; 3]> {
        match self.value(name)? {
            Value::Vector(v) => Some(*v),
            _ => None,
        }
    }

    /// The first data block as a string, up to its NUL.
    pub fn text(&self) -> Option<&str> {
        let data = self.data.first()?;
        let end = data.iter().position(|&b| b == 0).unwrap_or(data.len());
        std::str::from_utf8(&data[..end]).ok()
    }

    /// The first data block as little-endian f32s.
    pub fn floats(&self) -> Vec<f32> {
        self.data.first().map_or_else(Vec::new, |data| data.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect())
    }
}

/// A cursor over the file's bytes.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let taken = self.bytes.get(self.at..self.at.checked_add(count)?)?;
        self.at += count;
        Some(taken)
    }

    fn byte(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn f32(&mut self) -> Option<f32> {
        Some(f32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    /// A u16-counted string.
    fn short_text(&mut self) -> Option<String> {
        let count = usize::from(self.u16()?);
        Some(String::from_utf8_lossy(self.take(count)?).into_owned())
    }

    /// The payload of a value of type `kind` (an element's open has none
    /// here: it is read by the caller). A flat match over the format's
    /// value types: its branch count is the list's length.
    fn value(&mut self, kind: u8) -> Option<Value> {
        Some(match kind {
            INTEGER => Value::Integer(self.u64()? as i64),
            TRUE => Value::Flag(true),
            FALSE => Value::Flag(false),
            FLOAT => Value::Float(f64::from_bits(self.u64()?)),
            VECTOR => Value::Vector([self.f32()?, self.f32()?, self.f32()?]),
            TEXT => Value::Text(self.short_text()?),
            _ => return None,
        })
    }
}

/// Reads a file's root element; none where it is not one or does not
/// read to its end.
pub fn read(bytes: &[u8]) -> Option<Element> {
    if bytes.get(..4)? != MAGIC || bytes.get(4..6)? != MARKER {
        return None;
    }
    let mut reader = Reader { bytes, at: HEADER };
    let mut names: Vec<String> = Vec::new();
    // The open elements, the innermost last.
    let mut open: Vec<Element> = Vec::new();
    loop {
        let (first, second) = (reader.byte()?, reader.byte()?);
        if first == CLOSE && second == CLOSE {
            let closed = open.pop()?;
            match open.last_mut() {
                Some(parent) => parent.children.push(closed),
                None => return Some(closed),
            }
            continue;
        }
        if first == DATA && second == CLOSE {
            let count = reader.u32()? as usize;
            let data = reader.take(count)?.to_vec();
            open.last_mut()?.data.push(data);
            continue;
        }
        let name = named(&mut reader, &mut names, first)?;
        if second == OPEN {
            reader.take(6)?;
            (open.len() < MOST_DEPTH).then_some(())?;
            open.push(Element { name, ..Element::default() });
        } else {
            let value = reader.value(second)?;
            open.last_mut()?.values.push((name, value));
        }
    }
}

/// The name of index `index`: a known one, or the next one, read here.
fn named(reader: &mut Reader, names: &mut Vec<String>, index: u8) -> Option<String> {
    let index = usize::from(index);
    if index == names.len() {
        names.push(reader.short_text()?);
    }
    names.get(index).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A writer of the tokens, for synthetic files.
    #[derive(Default)]
    struct Writer {
        bytes: Vec<u8>,
        names: Vec<String>,
    }

    impl Writer {
        fn new() -> Writer {
            let mut w = Writer::default();
            w.bytes.extend_from_slice(b"RBF0\xfb\xff\x01\x00");
            w
        }

        fn name(&mut self, name: &str, kind: u8) {
            match self.names.iter().position(|n| n == name) {
                Some(k) => self.bytes.extend_from_slice(&[k as u8, kind]),
                None => {
                    self.bytes.extend_from_slice(&[self.names.len() as u8, kind]);
                    self.bytes.extend_from_slice(&(name.len() as u16).to_le_bytes());
                    self.bytes.extend_from_slice(name.as_bytes());
                    self.names.push(name.into());
                }
            }
        }

        fn open(&mut self, name: &str) {
            self.name(name, OPEN);
            self.bytes.extend_from_slice(&[0; 6]);
        }

        fn close(&mut self) {
            self.bytes.extend_from_slice(&[CLOSE, CLOSE]);
        }

        fn data(&mut self, data: &[u8]) {
            self.bytes.extend_from_slice(&[DATA, CLOSE]);
            self.bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
            self.bytes.extend_from_slice(data);
        }

        fn raw(&mut self, name: &str, kind: u8, payload: &[u8]) {
            self.name(name, kind);
            self.bytes.extend_from_slice(payload);
        }
    }

    fn sample() -> Vec<u8> {
        let mut w = Writer::new();
        w.open("Database");
        w.open("Items");
        for (k, name) in ["First", "Second"].iter().enumerate() {
            w.open("Item");
            w.raw("key", TEXT, &[&(name.len() as u16).to_le_bytes()[..], name.as_bytes()].concat());
            w.open("UniqueName");
            w.data(&[name.as_bytes(), b"\0"].concat());
            w.close();
            // The same name an integer in one item, a float in the next.
            if k == 0 {
                w.raw("Amount", INTEGER, &1i64.to_le_bytes());
            } else {
                w.raw("Amount", FLOAT, &0.25f64.to_le_bytes());
            }
            w.raw("Colour", VECTOR, &[1.0f32, 0.5, 0.25].iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<_>>());
            w.raw("Plain", FALSE, &[]);
            w.open("Points");
            w.data(&[0.0f32, 1.0].iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<_>>());
            w.close();
            w.close();
        }
        w.close();
        w.close();
        w.bytes
    }

    #[test]
    fn a_file_reads_into_its_elements_values_and_data() {
        let root = read(&sample()).unwrap();
        assert_eq!(root.name, "Database");
        let items: Vec<&Element> = root.child("Items").unwrap().children_named("Item").collect();
        assert_eq!(items.len(), 2);
        assert_eq!(items[1].child("UniqueName").and_then(Element::text), Some("Second"));
        assert_eq!(items[0].value("key"), Some(&Value::Text("First".into())));
        assert_eq!((items[0].number("Amount"), items[1].number("Amount")), (Some(1.0), Some(0.25)));
        assert_eq!(items[0].vector("Colour"), Some([1.0, 0.5, 0.25]));
        assert_eq!(items[0].value("Plain"), Some(&Value::Flag(false)));
        assert_eq!(items[1].child("Points").unwrap().floats(), vec![0.0, 1.0]);
    }

    #[test]
    fn a_cut_file_or_another_magic_does_not_read() {
        let bytes = sample();
        assert!(read(&bytes[..bytes.len() - 2]).is_none(), "the root never closes");
        let mut other = bytes.clone();
        other[0] = b'X';
        assert!(read(&other).is_none());
        let mut unknown = Writer::new();
        unknown.open("Root");
        unknown.raw("Odd", 0x70, &[]);
        unknown.close();
        assert!(read(&unknown.bytes).is_none(), "an unknown type");
    }
}

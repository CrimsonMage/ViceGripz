//! The title's road paths: the nodes and links its traffic drives on.
//!
//! A world archive holds the paths as page directories whose root is a
//! `CPathRegion` (one directory a region of the map): an array of
//! `CPathNode` records and an array of `CPathNodeLink` records. A node
//! has an address, a region number and an index in it (16 bits each);
//! a link joins the address it starts from to the one it leads to, which
//! may lie in another region. A node's links follow each other in the
//! array from the node's first link, as long as they start from it.
//!
//! Most members are not named by any public name the reader knows; they
//! are found by their hashes in the directory's own description, and
//! what each means is a reading of the values over the whole map (one
//! dump: 703 regions, 164,712 nodes, 342,452 links):
//!
//! - a node's speed is a half float in metres a second, in steps of 5
//!   miles an hour (4.47, 13.41, 17.88, 22.35, ...): the speed limit;
//! - flag bit 3 marks water (the nodes at sea level, 97%), bit 0 a kind
//!   of track whose nodes have their own groups and a speed of 24.6;
//! - a link's two lane counts are 1 and 1 on most links and 0 on one
//!   side of a one-way link, swapped on the link back; the second counts
//!   the lanes along the link: on divided roads the opposite carriageway
//!   then lies on the left of the way driven (1,433 of 1,460 sampled
//!   one-way links of fast roads; the title drives on the right); its
//!   width is a lane's (about 4 m); its length is in whole metres.
//!
//! The pass over an archive's directories looks at each one's first page
//! and loads only the regions; what it finds is kept in the cache folder
//! (`<archive>.roads`).

use std::collections::HashMap;
use std::path::Path;

use crate::scan::{self, Item, Kind};
use crate::schema::{self, Element, Struct, hash, kind};
use crate::world::Archive;
use crate::{Error, image};

const MAGIC: &[u8; 8] = b"VVROADS1";

/// The root type of a region's directory.
pub const REGION: &str = "CPathRegion";
const NODE: &str = "CPathNode";
const LINK: &str = "CPathNodeLink";

/// Members no public name matches, by the hashes the files describe
/// them with (see the module's comment for what they hold).
mod member {
    /// A node's own address.
    pub const ADDRESS: u32 = 0x65f1_b6a3;
    /// A node's street name (a hash; 0 for none).
    pub const STREET: u32 = 0xd2cf_a3bc;
    /// A node's speed limit, a half float.
    pub const SPEED: u32 = 0x3b40_7343;
    /// A node's first link, an index in its region's links.
    pub const FIRST_LINK: u32 = 0x83b2_f509;
    /// A link's addresses: where it starts and where it leads.
    pub const FROM: u32 = 0xa022_7ad4;
    pub const TO: u32 = 0x8883_06fe;
    /// A link's lane width (metres).
    pub const WIDTH: u32 = 0x028e_a656;
    /// A link's lane counts: against it, along it.
    pub const LANES_AGAINST: u32 = 0x5e32_3133;
    pub const LANES_ALONG: u32 = 0xd851_53a7;
    /// A link's length in whole metres.
    pub const LENGTH: u32 = 0x75b2_cea8;
    /// An address's index in its region (the region is `Region`).
    pub const INDEX: u32 = 0x3dbc_f2f4;
}

/// A member type the paths use: a half float.
const HALF: u8 = 0x20;
/// A member type the paths use: a set of flag bits in 32 bits.
const FLAGS: u8 = 0x65;

/// Flag bits of a node.
pub mod flag {
    /// A track of its own groups (no road).
    pub const TRACK: u32 = 1 << 0;
    /// Water: a boat's path.
    pub const WATER: u32 = 1 << 3;
}

/// What drives on a node's path, by its flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    Road,
    Water,
    Track,
}

/// A node, in the world's space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Node {
    pub position: [f32; 3],
    pub flags: u32,
    /// The speed limit, metres a second.
    pub speed: f32,
    pub density: u8,
    pub group: u8,
    pub street: u32,
    /// Its links: `links[first .. first + count]` of [`Roads`].
    pub first: u32,
    pub count: u16,
}

impl Node {
    pub fn way(&self) -> Way {
        if self.flags & flag::WATER != 0 {
            Way::Water
        } else if self.flags & flag::TRACK != 0 {
            Way::Track
        } else {
            Way::Road
        }
    }
}

/// A link from a node to another.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Link {
    /// The node it leads to, among [`Roads::nodes`]; [`Link::NOWHERE`]
    /// where that node's region is not among those read.
    pub to: u32,
    /// A lane's width (metres).
    pub width: f32,
    /// The lanes driven along the link, from its node to `to`.
    pub along: u8,
    /// The lanes driven the other way (0 on a one-way link).
    pub against: u8,
    /// Its length in metres.
    pub length: f32,
}

impl Link {
    pub const NOWHERE: u32 = u32::MAX;
}

/// The paths of the regions read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Roads {
    pub nodes: Vec<Node>,
    pub links: Vec<Link>,
}

impl Roads {
    /// The links of node `n`.
    pub fn links_of(&self, n: u32) -> &[Link] {
        let Some(node) = self.nodes.get(n as usize) else {
            return &[];
        };
        let first = node.first as usize;
        self.links.get(first..first + usize::from(node.count)).unwrap_or(&[])
    }

    /// The nodes within `radius` of `centre` seen from above.
    pub fn within(&self, centre: [f32; 2], radius: f32) -> Vec<u32> {
        let r2 = radius * radius;
        let near = |n: &Node| (n.position[0] - centre[0]).powi(2) + (n.position[1] - centre[1]).powi(2) <= r2;
        self.nodes.iter().enumerate().filter(|(_, n)| near(n)).map(|(i, _)| i as u32).collect()
    }
}

/// A node's or a link's address: region and index.
type Address = (u16, u16);

/// A region as read: its nodes with their addresses, and its links with
/// theirs (resolved to node numbers once every region is read).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Region {
    pub nodes: Vec<(Address, Node)>,
    /// (from, to, the link with `to` unresolved).
    pub links: Vec<(Address, Address, Link)>,
}

/// Where a struct's member of hash `name` lies, of type `of_kind`.
fn at(s: &Struct, name: u32, of_kind: u8) -> Option<usize> {
    s.members.iter().find(|m| m.name == name && m.kind == of_kind).map(|m| m.offset as usize)
}

fn bytes_at<const N: usize>(record: &[u8], at: usize) -> Option<[u8; N]> {
    record.get(at..at + N)?.try_into().ok()
}

fn f32_at(record: &[u8], at: usize) -> Option<f32> {
    bytes_at::<4>(record, at).map(f32::from_le_bytes)
}

fn u32_at(record: &[u8], at: usize) -> Option<u32> {
    bytes_at::<4>(record, at).map(u32::from_le_bytes)
}

fn u16_at(record: &[u8], at: usize) -> Option<u16> {
    bytes_at::<2>(record, at).map(u16::from_le_bytes)
}

/// A half float's value.
fn half(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exponent = i32::from((bits >> 10) & 0x1f);
    let mantissa = f32::from(bits & 0x3ff);
    match exponent {
        0 => sign * mantissa * 2f32.powi(-24),
        31 => sign * f32::INFINITY,
        _ => sign * (1.0 + mantissa / 1024.0) * 2f32.powi(exponent - 15),
    }
}

/// Where an address's region and index lie in it.
struct AddressFields {
    region: usize,
    index: usize,
}

impl AddressFields {
    fn of(structs: &[Struct], name: u32) -> Option<AddressFields> {
        let s = structs.iter().find(|s| s.name == name)?;
        Some(AddressFields { region: at(s, hash("Region"), kind::U16)?, index: at(s, member::INDEX, kind::U16)? })
    }

    fn read(&self, record: &[u8], at: usize) -> Option<Address> {
        Some((u16_at(record, at + self.region)?, u16_at(record, at + self.index)?))
    }
}

/// The member of `s` of hash `name` that holds an address (a struct in
/// place), with the address's fields.
fn address_member(structs: &[Struct], s: &Struct, name: u32) -> Option<(usize, AddressFields)> {
    let m = s.members.iter().find(|m| m.name == name && m.kind == kind::STRUCT)?;
    Some((m.offset as usize, AddressFields::of(structs, m.of)?))
}

/// Where a node's fields lie.
struct NodeFields {
    size: usize,
    position: usize,
    address: (usize, AddressFields),
    flags: Option<usize>,
    speed: Option<usize>,
    first: Option<usize>,
    street: Option<usize>,
    density: Option<usize>,
    group: Option<usize>,
}

impl NodeFields {
    fn of(structs: &[Struct], s: &Struct) -> Option<NodeFields> {
        Some(NodeFields {
            size: s.size as usize,
            position: at(s, hash("Position"), kind::VEC3)?,
            address: address_member(structs, s, member::ADDRESS)?,
            flags: at(s, hash("Flags"), FLAGS),
            speed: at(s, member::SPEED, HALF),
            first: at(s, member::FIRST_LINK, kind::I16),
            street: at(s, member::STREET, kind::NAME),
            density: at(s, hash("Density"), kind::U8),
            group: at(s, hash("Group"), kind::U8),
        })
    }

    fn read(&self, r: &[u8]) -> Option<(Address, Node, Option<u16>)> {
        let p = self.position;
        let byte = |at: Option<usize>| at.and_then(|a| r.get(a).copied()).unwrap_or(0);
        let node = Node {
            position: [f32_at(r, p)?, f32_at(r, p + 4)?, f32_at(r, p + 8)?],
            flags: self.flags.and_then(|a| u32_at(r, a)).unwrap_or(0),
            speed: self.speed.and_then(|a| u16_at(r, a)).map_or(0.0, half),
            density: byte(self.density),
            group: byte(self.group),
            street: self.street.and_then(|a| u32_at(r, a)).unwrap_or(0),
            first: 0,
            count: 0,
        };
        let first = self.first.and_then(|a| u16_at(r, a)).filter(|&f| (f as i16) >= 0);
        Some((self.address.1.read(r, self.address.0)?, node, first))
    }
}

/// Where a link's fields lie.
struct LinkFields {
    size: usize,
    from: (usize, AddressFields),
    to: (usize, AddressFields),
    width: Option<usize>,
    against: Option<usize>,
    along: Option<usize>,
    length: Option<usize>,
}

impl LinkFields {
    fn of(structs: &[Struct], s: &Struct) -> Option<LinkFields> {
        Some(LinkFields {
            size: s.size as usize,
            from: address_member(structs, s, member::FROM)?,
            to: address_member(structs, s, member::TO)?,
            width: at(s, member::WIDTH, kind::F32),
            against: at(s, member::LANES_AGAINST, kind::U8),
            along: at(s, member::LANES_ALONG, kind::U8),
            length: at(s, member::LENGTH, kind::U8),
        })
    }

    fn read(&self, r: &[u8]) -> Option<(Address, Address, Link)> {
        let byte = |at: Option<usize>| at.and_then(|a| r.get(a).copied()).unwrap_or(0);
        let link = Link {
            to: Link::NOWHERE,
            width: self.width.and_then(|a| f32_at(r, a)).unwrap_or(0.0),
            against: byte(self.against),
            along: byte(self.along),
            length: f32::from(byte(self.length)),
        };
        Some((self.from.1.read(r, self.from.0)?, self.to.1.read(r, self.to.0)?, link))
    }
}

/// The records of the array of `root` (lying at `place`) whose elements
/// are structs of type `element`.
fn records<'a>(system: &'a [u8], root: &Struct, place: usize, element: &Struct) -> Vec<&'a [u8]> {
    let Some((_, offset, _)) = root.arrays().find(|(_, _, e)| *e == Element::Struct(element.name)) else {
        return Vec::new();
    };
    let size = element.size as usize;
    schema::elements(system, place + offset, false, Element::Struct(element.name), size)
        .into_iter()
        .filter_map(|(_, at)| system.get(at..at + size))
        .collect()
}

/// The region the directory at the start of `system` holds, if its root
/// is one.
pub fn read_region(system: &[u8]) -> Option<Region> {
    let structs = schema::structs_in(system)?;
    let find = |name: &str| structs.iter().find(|s| s.name == hash(name));
    let (root, node, link) = (find(REGION)?, find(NODE)?, find(LINK)?);
    let blocks = image::blocks_in(system)?;
    let place = blocks.iter().find(|b| b.kind == root.name && b.segment == image::Segment::System)?.offset;
    let node_fields = NodeFields::of(&structs, node)?;
    let link_fields = LinkFields::of(&structs, link)?;
    debug_assert!(node_fields.size > 0 && link_fields.size > 0);
    let links: Vec<(Address, Address, Link)> = records(system, root, place, link).into_iter().filter_map(|r| link_fields.read(r)).collect();
    let mut nodes = Vec::new();
    for r in records(system, root, place, node) {
        let Some((address, mut n, first)) = node_fields.read(r) else {
            continue;
        };
        if let Some(first) = first {
            let count = links.iter().skip(usize::from(first)).take_while(|l| l.0 == address).count();
            (n.first, n.count) = (u32::from(first), count as u16);
        }
        nodes.push((address, n));
    }
    Some(Region { nodes, links })
}

/// The regions joined: node numbers in order of the regions, each node's
/// links in [`Roads::links`] and resolved to the node they lead to.
pub fn join(regions: &[Region]) -> Roads {
    let mut by_address: HashMap<Address, u32> = HashMap::new();
    for (address, _) in regions.iter().flat_map(|r| &r.nodes) {
        let next = by_address.len() as u32;
        by_address.entry(*address).or_insert(next);
    }
    let mut roads = Roads::default();
    for region in regions {
        for (_, node) in &region.nodes {
            let first = node.first as usize;
            let own = region.links.get(first..first + usize::from(node.count)).unwrap_or(&[]);
            let start = roads.links.len() as u32;
            roads.links.extend(own.iter().map(|(_, to, l)| Link { to: by_address.get(to).copied().unwrap_or(Link::NOWHERE), ..*l }));
            roads.nodes.push(Node { first: start, count: own.len() as u16, ..*node });
        }
    }
    roads
}

/// Directories looked at between two calls of `progress`.
const CHUNK: usize = 20_000;

/// The roads of `archive`: read from the cache, or by one pass over its
/// directories kept there. `progress` hears how many items are done and
/// stops the pass by returning `false` (then nothing is kept). `None` if
/// stopped.
pub fn open(cache: &Path, archive: &Archive, progress: &mut dyn FnMut(usize) -> bool) -> Result<Option<Roads>, Error> {
    let path = crate::cachekey::archive_file(cache, &archive.path, "roads");
    let (size, modified) = crate::cachekey::stamp(&archive.path)?;
    if let Some(found) = load(&path, [size, modified, archive.items.len() as u64]) {
        return Ok(Some(found));
    }
    let (bytes, items) = (archive.file.bytes(), &archive.items);
    let mut regions = Vec::new();
    for start in (0..items.len()).step_by(CHUNK) {
        let end = (start + CHUNK).min(items.len());
        regions.extend((start..end).filter_map(|at| region_at(bytes, items, at)));
        if !progress(end) {
            return Ok(None);
        }
    }
    let roads = join(&regions);
    crate::ensure_outside_repo(&path).map_err(|e| Error::Unsupported(e.to_string()))?;
    save(&path, [size, modified, items.len() as u64], &roads)?;
    Ok(Some(roads))
}

/// The region the directory at item `at` holds: its first page is looked
/// at before the whole is loaded.
fn region_at(bytes: &[u8], items: &[Item], at: usize) -> Option<Region> {
    let item = &items[at];
    if item.kind != Kind::Directory || !item.packed {
        return None;
    }
    let first = scan::streams(bytes, &Item { count: 1, ..*item }).ok()?;
    let head = first.first()?;
    if !schema::structs_in(head)?.iter().any(|s| s.name == hash(REGION)) {
        return None;
    }
    read_region(&image::load_system(bytes, items, at).ok()??)
}

/// Bytes a node and a link take in the cache.
const NODE_BYTES: usize = 32;
const LINK_BYTES: usize = 16;

fn save(path: &Path, stamp: [u64; 3], roads: &Roads) -> std::io::Result<()> {
    let mut out = MAGIC.to_vec();
    for w in stamp.iter().chain(&[roads.nodes.len() as u64, roads.links.len() as u64]) {
        out.extend_from_slice(&w.to_le_bytes());
    }
    for n in &roads.nodes {
        for v in n.position.iter().chain(&[n.speed]) {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for w in [n.flags, n.street, n.first] {
            out.extend_from_slice(&w.to_le_bytes());
        }
        out.extend_from_slice(&n.count.to_le_bytes());
        out.extend_from_slice(&[n.density, n.group]);
    }
    for l in &roads.links {
        out.extend_from_slice(&l.to.to_le_bytes());
        out.extend_from_slice(&l.width.to_le_bytes());
        out.extend_from_slice(&l.length.to_le_bytes());
        out.extend_from_slice(&[l.against, l.along, 0, 0]);
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let temporary = path.with_extension(format!("roads-new-{}", std::process::id()));
    std::fs::write(&temporary, out)?;
    std::fs::rename(&temporary, path)
}

fn load(path: &Path, stamp: [u64; 3]) -> Option<Roads> {
    let bytes = std::fs::read(path).ok()?;
    let rest = bytes.strip_prefix(&MAGIC[..])?;
    let word = |k: usize| rest.get(8 * k..8 * k + 8).map(|w| u64::from_le_bytes(w.try_into().unwrap_or_default()));
    if (0..3).map(word).collect::<Option<Vec<u64>>>()? != stamp {
        return None;
    }
    let (nodes, links) = (usize::try_from(word(3)?).ok()?, usize::try_from(word(4)?).ok()?);
    let body = rest.get(40..)?;
    if body.len() != nodes * NODE_BYTES + links * LINK_BYTES {
        return None;
    }
    let (node_bytes, link_bytes) = body.split_at(nodes * NODE_BYTES);
    let node = |r: &[u8]| Node {
        position: [f32_at(r, 0).unwrap_or(0.0), f32_at(r, 4).unwrap_or(0.0), f32_at(r, 8).unwrap_or(0.0)],
        speed: f32_at(r, 12).unwrap_or(0.0),
        flags: u32_at(r, 16).unwrap_or(0),
        street: u32_at(r, 20).unwrap_or(0),
        first: u32_at(r, 24).unwrap_or(0),
        count: u16_at(r, 28).unwrap_or(0),
        density: r[30],
        group: r[31],
    };
    let link = |r: &[u8]| Link { to: u32_at(r, 0).unwrap_or(Link::NOWHERE), width: f32_at(r, 4).unwrap_or(0.0), length: f32_at(r, 8).unwrap_or(0.0), against: r[12], along: r[13] };
    Some(Roads { nodes: node_bytes.chunks_exact(NODE_BYTES).map(node).collect(), links: link_bytes.chunks_exact(LINK_BYTES).map(link).collect() })
}

#[cfg(test)]
mod tests;

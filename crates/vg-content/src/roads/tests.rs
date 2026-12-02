use super::*;
use crate::schema::synthetic_directory_of;

const ADDRESS_TYPE: u32 = 0x0626_7d2f;

/// A half float's bits for small exact values (the tests' speeds).
fn half_bits(value: f32) -> u16 {
    let bits = value.to_bits();
    let exponent = ((bits >> 23) & 0xff) as i32 - 127 + 15;
    ((exponent as u16) << 10) | ((bits >> 13) & 0x3ff) as u16
}

fn address(region: u16, index: u16) -> [u8; 4] {
    let mut out = [0u8; 4];
    out[..2].copy_from_slice(&region.to_le_bytes());
    out[2..].copy_from_slice(&index.to_le_bytes());
    out
}

fn node(position: [f32; 3], own: (u16, u16), flags: u32, speed: f32, first: i16) -> Vec<u8> {
    let mut r = vec![0u8; 52];
    for (i, v) in position.iter().enumerate() {
        r[4 * i..4 * i + 4].copy_from_slice(&v.to_le_bytes());
    }
    r[12..16].copy_from_slice(&flags.to_le_bytes());
    r[20..24].copy_from_slice(&address(own.0, own.1));
    r[32..36].copy_from_slice(&hash("ocean drive").to_le_bytes());
    r[36..38].copy_from_slice(&half_bits(speed).to_le_bytes());
    r[38..40].copy_from_slice(&first.to_le_bytes());
    r[45] = 7;
    r[47] = 2;
    r
}

/// A link record; `lanes`: against the link, along it.
fn link(from: (u16, u16), to: (u16, u16), lanes: [u8; 2], length: u8) -> Vec<u8> {
    let mut r = vec![0u8; 32];
    r[..4].copy_from_slice(&address(from.0, from.1));
    r[4..8].copy_from_slice(&address(to.0, to.1));
    r[8..12].copy_from_slice(&4.0f32.to_le_bytes());
    r[26] = lanes[0];
    r[27] = lanes[1];
    r[28] = length;
    r
}

/// A region's directory: `nodes` and `links` records.
fn directory(nodes: &[Vec<u8>], links: &[Vec<u8>]) -> Vec<u8> {
    let region = (
        hash(REGION),
        32,
        vec![
            (0x100, 0, kind::STRUCT, 0, hash(NODE)),
            (hash("Nodes"), 0, kind::ARRAY, 0, 0),
            (0x100, 0, kind::STRUCT, 0, hash(LINK)),
            (0xd635_3998, 16, kind::ARRAY, 2, 0),
        ],
    );
    let address_type = (ADDRESS_TYPE, 4, vec![(hash("Region"), 0, kind::U16, 0, 0), (member::INDEX, 2, kind::U16, 0, 0)]);
    let node_type = (
        hash(NODE),
        52,
        vec![
            (hash("Position"), 0, kind::VEC3, 0, 0),
            (hash("Flags"), 12, FLAGS, 0, 0),
            (member::ADDRESS, 20, kind::STRUCT, 0, ADDRESS_TYPE),
            (member::STREET, 32, kind::NAME, 0, 0),
            (member::SPEED, 36, HALF, 0, 0),
            (member::FIRST_LINK, 38, kind::I16, 0, 0),
            (hash("Density"), 45, kind::U8, 0, 0),
            (hash("Group"), 47, kind::U8, 0, 0),
        ],
    );
    let link_type = (
        hash(LINK),
        32,
        vec![
            (member::FROM, 0, kind::STRUCT, 0, ADDRESS_TYPE),
            (member::TO, 4, kind::STRUCT, 0, ADDRESS_TYPE),
            (member::WIDTH, 8, kind::F32, 0, 0),
            (member::LANES_AGAINST, 26, kind::U8, 0, 0),
            (member::LANES_ALONG, 27, kind::U8, 0, 0),
            (member::LENGTH, 28, kind::U8, 0, 0),
        ],
    );
    let mut root = vec![0u8; 32];
    root[..8].copy_from_slice(&2u64.to_le_bytes());
    root[8..10].copy_from_slice(&(nodes.len() as u16).to_le_bytes());
    root[16..24].copy_from_slice(&3u64.to_le_bytes());
    root[24..26].copy_from_slice(&(links.len() as u16).to_le_bytes());
    synthetic_directory_of(
        &[region, address_type, node_type, link_type],
        &[(hash(REGION), root), (hash(NODE), nodes.concat()), (hash(LINK), links.concat())],
    )
}

/// Two regions: a road of two nodes in region 7 whose second node leads
/// on to region 8's node, which leads back, and to a region not read.
fn two_regions() -> Vec<Region> {
    let seven = directory(
        &[node([0.0, 0.0, 1.0], (7, 0), 0, 13.40625, 0), node([40.0, 0.0, 1.0], (7, 1), 0, 13.40625, 1)],
        &[link((7, 0), (7, 1), [1, 1], 40), link((7, 1), (7, 0), [1, 1], 40), link((7, 1), (8, 0), [1, 0], 30)],
    );
    let eight = directory(&[node([70.0, 0.0, 1.0], (8, 0), flag::WATER, 22.34375, 0)], &[link((8, 0), (7, 1), [0, 1], 30), link((8, 0), (9, 5), [1, 1], 12)]);
    vec![read_region(&seven).unwrap(), read_region(&eight).unwrap()]
}

#[test]
fn a_region_reads_its_nodes_and_their_links() {
    let regions = two_regions();
    let seven = &regions[0];
    assert_eq!(seven.nodes.len(), 2);
    let (address, n) = seven.nodes[1];
    assert_eq!(address, (7, 1));
    assert_eq!((n.position, n.speed, n.density, n.group, n.street), ([40.0, 0.0, 1.0], 13.40625, 7, 2, hash("ocean drive")));
    // The second node's links: the two that start from it.
    assert_eq!((n.first, n.count), (1, 2));
    assert_eq!((seven.links[2].2.against, seven.links[2].2.along), (1, 0));
    assert_eq!(seven.links[2].2.length, 30.0);
}

#[test]
fn joined_regions_lead_across_and_mark_what_is_not_read() {
    let roads = join(&two_regions());
    assert_eq!(roads.nodes.len(), 3);
    let to: Vec<u32> = roads.links_of(1).iter().map(|l| l.to).collect();
    assert_eq!(to, [0, 2]);
    let from_eight: Vec<u32> = roads.links_of(2).iter().map(|l| l.to).collect();
    assert_eq!(from_eight, [1, Link::NOWHERE]);
    assert_eq!((roads.nodes[2].way(), roads.nodes[0].way()), (Way::Water, Way::Road));
    assert_eq!(roads.within([35.0, 0.0], 10.0), [1]);
}

#[test]
fn the_cache_keeps_the_roads_as_read() {
    let roads = join(&two_regions());
    let path = std::env::temp_dir().join(format!("vg-roads-test-{}.roads", std::process::id()));
    save(&path, [1, 2, 3], &roads).unwrap();
    assert_eq!(load(&path, [1, 2, 3]).as_ref(), Some(&roads));
    assert_eq!(load(&path, [1, 2, 4]), None);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn speeds_are_half_floats() {
    assert_eq!(half(0x4c78), 17.875);
    assert_eq!(half(half_bits(4.46875)), 4.46875);
    assert_eq!(half(0), 0.0);
}

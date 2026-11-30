//! `types`: an inventory of the types the page directories of scanned
//! archives describe, with how many directories describe each and how
//! many records their blocks hold. The files hold hashes of names only;
//! a type or member is named here when it is one of the public engine
//! names asked for below, else by the dictionary of names the plain
//! payloads state (`vg_content::names`, once `vicegripz names`
//! gathered it for the folder; such a name ends in `?`: a 32-bit hash
//! may name a wrong thing now and then), else shown by its hash. What it prints is
//! derived from the dump: it goes to the terminal, never to the
//! repository.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::Result;
use vg_content::image::{self, Segment};
use vg_content::map::Mapped;
use vg_content::scan::{self, Kind};
use vg_content::schema::{self, Struct};

/// Type names asked for: the world's definitions and placements and
/// what could mark an object as timed, usable or a place where people
/// do things.
const TYPES: &[&str] = &[
    "CMapData",
    "CMapTypes",
    "CEntityDef",
    "CMloInstanceDef",
    "CBaseArchetypeDef",
    "CTimeArchetypeDef",
    "CMloArchetypeDef",
    "CMloRoomDef",
    "CMloPortalDef",
    "CMloEntitySet",
    "CMloTimeCycleModifier",
    "CCompositeEntityType",
    "CExtensionDef",
    "CExtensionDefDoor",
    "CExtensionDefLadder",
    "CExtensionDefSpawnPoint",
    "CExtensionDefSpawnPointOverride",
    "CExtensionDefLightEffect",
    "CExtensionDefLightShaft",
    "CExtensionDefParticleEffect",
    "CExtensionDefAudioCollisionSettings",
    "CExtensionDefAudioEmitter",
    "CExtensionDefExplosionEffect",
    "CExtensionDefBuoyancy",
    "CExtensionDefExpression",
    "CExtensionDefLightOverride",
    "CExtensionDefProcObject",
    "CExtensionDefWindDisturbance",
    "CLightAttrDef",
    "CScenarioPointRegion",
    "CScenarioPoint",
    "CScenarioPointContainer",
    "CScenarioEntityOverride",
    "CScenarioChainingGraph",
    "CScenarioChainingNode",
    "CScenarioChainingEdge",
    "CScenarioChain",
    "CScenarioPointLookUps",
    "CScenarioPointCluster",
    "CTimeCycleModifier",
    "CCarGen",
    "CLODLight",
    "CDistantLODLight",
    "CBlockDesc",
    "CContainerLODDef",
    "BoxOccluder",
    "OccludeModel",
    "rage__fwGrassInstanceListDef",
    "rage__fwInstancedMapData",
    "CPedModelInfo__InitData",
    "CVehicleModelInfo__InitData",
    "CAmbientModelSet",
    "CScenarioInfo",
    "CDoorTuning",
    "CDoorTuningFile",
    "CPickupData",
    "CPickupActionData",
    "CPickupRewardData",
];

/// Member names asked for.
const MEMBERS: &[&str] = &[
    "name",
    "lodDist",
    "flags",
    "specialAttribute",
    "bbMin",
    "bbMax",
    "bsCentre",
    "bsRadius",
    "hdTextureDist",
    "textureDictionary",
    "clipDictionary",
    "drawableDictionary",
    "physicsDictionary",
    "assetType",
    "assetName",
    "extensions",
    "timeFlags",
    "entities",
    "rooms",
    "portals",
    "entitySets",
    "timeCycleModifiers",
    "mloFlags",
    "locations",
    "position",
    "rotation",
    "scaleXY",
    "scaleZ",
    "parentIndex",
    "numChildren",
    "lodLevel",
    "priorityLevel",
    "childLodDist",
    "archetypeName",
    "guid",
    "ambientOcclusionMultiplier",
    "artificialAmbientOcclusion",
    "tintValue",
    "groupId",
    "floorId",
    "defaultEntitySets",
    "numExitPortals",
    "MLOInstflags",
    "offsetPosition",
    "offsetRotation",
    "spawnType",
    "pedType",
    "group",
    "interior",
    "requiredImap",
    "availableInMpSp",
    "probability",
    "timeTillPedLeaves",
    "radius",
    "start",
    "end",
    "highPri",
    "extendedRange",
    "shortRange",
    "enableLimitAngle",
    "startsLocked",
    "canBreak",
    "limitAngle",
    "doorTargetRatio",
    "audioHash",
    "bottom",
    "top",
    "normal",
    "materialType",
    "template",
    "canGetOffAtTop",
    "canGetOffAtBottom",
    "VersionNumber",
    "Points",
    "LoadSavePoints",
    "MyPoints",
    "EntityOverrides",
    "ChainingGraph",
    "LookUps",
    "TypeNames",
    "PedModelSetNames",
    "GroupNames",
    "iType",
    "ModelSetId",
    "iInterior",
    "iRequiredIMapId",
    "iProbability",
    "uAvailableInMpSp",
    "iTimeStartOverride",
    "iTimeEndOverride",
    "iRadius",
    "iTimeTillPedLeaves",
    "iScenarioGroup",
    "Flags",
    "vPositionAndDirection",
    "parent",
    "contentFlags",
    "streamingExtentsMin",
    "streamingExtentsMax",
    "entitiesExtentsMin",
    "entitiesExtentsMax",
    "carGenerators",
    "orientX",
    "orientY",
    "carModel",
    "startHour",
    "endHour",
    "minExtents",
    "maxExtents",
    "percentage",
    "range",
    "archetypes",
    "compositeEntityTypes",
    "dependencies",
    "boxOccluders",
    "occludeModels",
    "containerLods",
    "instancedData",
    "block",
    "LODLightsSOA",
    "DistantLODLightsSOA",
    "physicsDictionaries",
];

#[derive(Default)]
struct Seen {
    /// Directories that describe it, and the blocks and records of it.
    directories: u64,
    blocks: u64,
    records: u64,
    /// Archives it was seen in, by name.
    archives: std::collections::BTreeSet<String>,
    /// The description, as first seen.
    description: Option<Struct>,
}

/// The names asked for by their hashes, and the gathered dictionary.
struct Names {
    types: BTreeMap<u32, &'static str>,
    members: BTreeMap<u32, &'static str>,
    dictionary: Option<vg_content::names::Dictionary>,
}

impl Names {
    fn of(&self, hash: u32, asked: &BTreeMap<u32, &'static str>) -> String {
        match (asked.get(&hash), self.dictionary.as_ref().and_then(|d| d.exact(hash))) {
            (Some(n), _) => (*n).to_owned(),
            (None, Some(n)) => format!("{n}?"),
            (None, None) => format!("{hash:08x}"),
        }
    }

    fn type_name(&self, hash: u32) -> String {
        self.of(hash, &self.types)
    }

    fn member_name(&self, hash: u32) -> String {
        self.of(hash, &self.members)
    }

    fn knows_type(&self, hash: u32) -> bool {
        self.types.contains_key(&hash) || self.dictionary.as_ref().is_some_and(|d| d.exact(hash).is_some())
    }
}

/// What the directories of the archives hold.
#[derive(Default)]
struct Inventory {
    seen: BTreeMap<u32, Seen>,
    /// Items and bytes unpacked by archive and kind.
    by_kind: BTreeMap<(String, &'static str), (u64, u64)>,
    directories: u64,
    unloaded: u64,
    dumped: usize,
}

impl Inventory {
    /// Counts the types of one directory (and prints the records asked
    /// for).
    fn directory(&mut self, system: &[u8], archive: &str, names: &Names, dump: Option<u32>) {
        self.directories += 1;
        let Some(structs) = schema::structs_in(system) else {
            self.unloaded += 1;
            return;
        };
        let blocks = image::blocks_in(system).unwrap_or_default();
        if let Some(wanted) = dump {
            dump_records(system, &structs, &blocks, wanted, names, &mut self.dumped);
        }
        for s in structs {
            let entry = self.seen.entry(s.name).or_default();
            entry.directories += 1;
            entry.archives.insert(archive.to_owned());
            for b in blocks.iter().filter(|b| b.kind == s.name && b.segment == Segment::System) {
                entry.blocks += 1;
                entry.records += u64::from(b.size) / u64::from(s.size.max(1));
            }
            entry.description.get_or_insert(s);
        }
    }

    /// Counts the directories of one scanned archive.
    fn archive(&mut self, file: &Path, cache: &Path, names: &Names, dump: Option<u32>) -> Result<()> {
        let Some(index) = scan::load(cache, file)?.filter(scan::Index::complete) else {
            eprintln!("{}: not scanned (completely); left out", file.display());
            return Ok(());
        };
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        for item in &index.items {
            let entry = self.by_kind.entry((name.clone(), item.kind.name())).or_default();
            entry.0 += 1;
            entry.1 += item.unpacked;
        }
        let mapped = Mapped::open(file)?;
        for (at, item) in index.items.iter().enumerate() {
            if item.kind != Kind::Directory || !item.packed {
                continue;
            }
            match image::load_system(mapped.bytes(), &index.items, at) {
                Ok(Some(system)) => self.directory(&system, &name, names, dump),
                _ => {
                    self.directories += 1;
                    self.unloaded += 1;
                }
            }
        }
        Ok(())
    }

    fn print(&self, names: &Names, all: bool) {
        println!("Payloads by archive and kind (items, bytes unpacked):");
        for ((archive, kind), (n, bytes)) in &self.by_kind {
            println!("  {archive:<16} {kind:<10} {n:>9} {bytes:>14}");
        }
        println!("\n{} directories, {} whose system segment or type table did not read.", self.directories, self.unloaded);
        let known = self.seen.keys().filter(|h| names.knows_type(**h)).count();
        println!("{} distinct types; {known} of them named by the list asked for.\n", self.seen.len());
        let mut rows: Vec<(&u32, &Seen)> = self.seen.iter().filter(|(h, _)| all || names.knows_type(**h)).collect();
        rows.sort_by(|a, b| b.1.directories.cmp(&a.1.directories).then(a.0.cmp(b.0)));
        for (hash, s) in rows {
            let archives: Vec<&str> = s.archives.iter().map(String::as_str).collect();
            let size = s.description.as_ref().map_or(0, |d| d.size);
            println!(
                "{} ({hash:08x}): {size} bytes, in {} directories ({}), {} blocks, {} records",
                names.type_name(*hash),
                s.directories,
                archives.join(" "),
                s.blocks,
                s.records
            );
            for m in s.description.iter().flat_map(|d| &d.members) {
                let of = if m.of != 0 { format!(" of {}", names.type_name(m.of)) } else { String::new() };
                println!("    +{:<4} {:<28} type {:02x}/{:02x}{of}", m.offset, names.member_name(m.name), m.kind, m.sub);
            }
        }
        if !all {
            println!("\n(`--all` lists the types the names asked for do not name too.)");
        }
    }
}

/// Counts the types of every directory of the scanned archives under
/// `path` (one archive, or a folder).
pub fn run(path: &Path, cache: &Path, all: bool, dump: Option<u32>) -> Result<()> {
    let files = if path.is_dir() {
        vg_content::stats::files(path)?
    } else {
        vec![path.to_path_buf()]
    };
    let gathered = vg_content::gather::scanned(cache, path)
        .ok()
        .and_then(|files| vg_content::names::load(&vg_content::names::path(cache, vg_content::names::fingerprint(&files))));
    let names = Names {
        types: TYPES.iter().map(|n| (schema::hash(n), *n)).collect(),
        members: MEMBERS.iter().map(|n| (schema::hash(n), *n)).collect(),
        dictionary: gathered.map(|g| g.dictionary),
    };
    let mut inventory = Inventory::default();
    for file in files {
        if vg_content::Kind::of_file(&file)? == vg_content::Kind::Archive {
            inventory.archive(&file, cache, &names, dump)?;
        }
    }
    inventory.print(&names, all);
    Ok(())
}

/// Records shown at most by `--dump` (more with `VG_DUMP=<n>`).
const DUMP: usize = 40;

fn word_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn reference_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

/// What a reference leads to: the type of its block and its first words.
fn target_text(system: &[u8], r: u64, names: &Names) -> String {
    match schema::reference(system, r) {
        Some((t, at)) => {
            let words: Vec<String> = (0..8).filter_map(|i| word_at(system, at + 4 * i)).map(|w| format!("{w:08x}")).collect();
            format!("{r:x}->{}[{}]", names.type_name(t), words.join(" "))
        }
        None => format!("{r:016x}"),
    }
}

/// A list member (a count, a capacity, a reference): its block and its
/// first elements read as references.
fn list_text(system: &[u8], at: usize, names: &Names) -> String {
    let count = word_at(system, at).unwrap_or(0) as usize;
    let found = reference_at(system, at + 8).and_then(|r| schema::reference(system, r)).filter(|_| count > 0);
    let Some((k, start)) = found else {
        return format!("list of {count}");
    };
    let first: Vec<String> = (0..count.min(4))
        .filter_map(|i| reference_at(system, start + 8 * i))
        .map(|r| target_text(system, r, names))
        .collect();
    format!("list of {count} in a block of {} (first words {})", names.type_name(k), first.join(" "))
}

/// An array member: its block and, where its elements are references,
/// the types they lead to.
fn array_text(system: &[u8], at: usize, pointers: bool, names: &Names) -> String {
    let Some((k, start, count)) = schema::array_at(system, at) else {
        return "empty array".into();
    };
    let targets: Vec<String> = (0..count.min(6))
        .filter(|_| pointers)
        .filter_map(|i| schema::reference(system, reference_at(system, start + 8 * i)?).map(|(t, _)| names.type_name(t)))
        .collect();
    format!("array of {count} in a block of {} -> {}", names.type_name(k), targets.join(" "))
}

/// One member of the record at `at`, as its type reads.
fn member_text(system: &[u8], kind_of: &Struct, m: &schema::Member, at: usize, names: &Names) -> String {
    let o = at + m.offset as usize;
    let float = |o: usize| word_at(system, o).map(f32::from_bits);
    match m.kind {
        0x21 => format!("{:?}", float(o)),
        0x32..=0x34 => format!("{:?} {:?} {:?} {:?}", float(o), float(o + 4), float(o + 8), float(o + 12)),
        schema::kind::LIST => list_text(system, o, names),
        schema::kind::ARRAY => {
            let element = kind_of.members.get(usize::from(m.element)).map(|e| e.kind);
            array_text(system, o, element == Some(schema::kind::POINTER), names)
        }
        0x10 | 0x11 | 0x01 => format!("{:?}", system.get(o)),
        0x12 | 0x13 => format!("{:?}", system.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]))),
        _ => format!("{:08x?} {:08x?}", word_at(system, o), word_at(system, o + 4)),
    }
}

/// Prints records of the type `wanted` member by member: numbers as the
/// description types them, and for an array or list what its elements'
/// blocks are.
fn dump_records(system: &[u8], structs: &[Struct], blocks: &[image::Block], wanted: u32, names: &Names, dumped: &mut usize) {
    let Some(kind_of) = structs.iter().find(|s| s.name == wanted) else {
        return;
    };
    let size = kind_of.size as usize;
    let limit = std::env::var("VG_DUMP").ok().and_then(|v| v.parse().ok()).unwrap_or(DUMP);
    let records = blocks
        .iter()
        .filter(|b| b.kind == wanted && b.segment == Segment::System)
        .flat_map(|b| (0..b.size as usize / size.max(1)).map(move |n| b.offset + n * size));
    for at in records {
        let Some(record) = system.get(at..at + size).filter(|_| *dumped < limit) else {
            return;
        };
        *dumped += 1;
        println!("record {} of a block of {}:", *dumped, names.type_name(wanted));
        for row in record.chunks(16) {
            let words: Vec<String> = row.chunks(4).map(|w| format!("{:08x}", u32::from_le_bytes(std::array::from_fn(|i| w.get(i).copied().unwrap_or(0))))).collect();
            println!("      {}", words.join(" "));
        }
        for m in &kind_of.members {
            let text = member_text(system, kind_of, m, at, names);
            println!("    +{:<4} {:<24} {:02x}: {text}", m.offset, names.member_name(m.name), m.kind);
        }
    }
}

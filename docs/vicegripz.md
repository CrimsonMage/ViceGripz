# ViceGripz: how it reads a dump

ViceGripz is a native Linux program that looks into the content files of
a dump without the title running: a command line and a window over one
library. It never writes the dump.

It is the first step toward a world viewer and editor for this engine's
data. What stands today: the texture databases, the shader archive and
the audio banks are read; the archives' payloads are found without their
table of contents; models
are read whole with their materials; and the world's placements are
joined to their models and drawn, a region at a time, on the GPU.

## Running it

```sh
cargo build --release -p vicegripz
vicegripz stats  <dump dir>                 # files by kind, textures by format
vicegripz info   <file>                     # header, chunks, what is readable
vicegripz scan   <file.rpf | dump dir>      # index archives' payloads (resumable)
vicegripz list   <file.ttpf> [--limit N]    # textures
vicegripz list   <file.rpf> [--kind xml]    # payloads the scan found
vicegripz list   <file.rpf> --streams <n>   # streams of audio bank n
vicegripz list   <file.rpf> --shaders       # shader records
vicegripz export <file.ttpf> <n | id> --out <x.png> [--mip N] [--slice N] [--sheet] [--opaque]
vicegripz export <file.rpf> <n> --out <file>            # a payload's unpacked bytes
vicegripz export <file.rpf> <n> --stream <k> --out <x.wav>
vicegripz export <file.rpf> <n | name> --shader --out <x.txt>
vicegripz export <file.rpf> <n> --out <x.obj | x.png | x.glb> [--textures <dump dir>]   # a model
vicegripz world  <file.rpf | dump dir> [--plot x.png]   # join placements to models (resumable indexes)
vicegripz world  <file.rpf | dump dir> --check-extents N   # the placing against the maps' own extents
vicegripz render-region <file.rpf | dump dir> --center x,y[,z] --radius r --out x.png
                    [--textures <dump dir>] [--view turn,tilt | --top] [--budget N]
                    [--levels 0,5 | --lod] [--wire] [--patches <dir>] [--cut z]
vicegripz export-region <file.rpf | dump dir> --center x,y[,z] --radius r --out x.glb [--textures <dump dir>] [--lod] [--patches <dir>]
vicegripz region-materials <dump dir> --center x,y --radius r   # the shaders a region's materials name
vicegripz apply-patches <file.rpf> --patches <dir> --out <overlay file>   # never writes the archive
vicegripz materials <file.rpf> <n> --textures <dump dir> [--material k --out sheet.png]
vicegripz models <file.rpf> [--every N] [--textures <dump dir>]   # what models' structures give
vicegripz catalogue <dump dir>              # every model by category and archive (counts only)
vicegripz effects <data.rpf> [--effect <name | hash>] [--textures <ttdb_vfx.ttpf>]   # the particle effect library
vicegripz census <file.rpf> [--every N]     # what its memory images are made of
vicegripz footprints <file.rpf> --out x.png # where its meshes' boxes lie, from above
vicegripz texture-refs <file.rpf> --textures <dir>   # texture ids found in its images
vicegripz check  <file | dir> [--every N]   # decode textures and audio, count failures
vicegripz cache-textures <dump dir> [--threads N]   # decode every BCPack part into the cache folder
vicegripz types  <file.rpf | dump dir> [--all] [--dump <type hash>]   # the types the directories describe
vicegripz names  <file.rpf | dump dir>      # gather the dictionary of names; how much of the world it names
vicegripz clips  <anim.rpf> [--filter text] [--clip <dictionary>/<clip>]   # clip dictionaries, a clip's animations
vicegripz gui    [dump dir] [--patches <dir>] [--theme sunset|neon-night|ocean-dusk] [--size WxH]   # the window (the folder is remembered)
vicegripz title-render <dump dir> --center x,y[,z] --radius r --out x.png [--only <shaders>] [--pack <dir>] [--view world|turn,tilt|eye:x:y:z:turn:tilt] [--overlay]   # the title's own programs (experimental)
```

`export` and the window refuse a path inside the repository
(`vg_content::ensure_outside_repo`): what they write is derived from the
dump. The indexes a scan writes go to `--cache <dir>`, by default
`vicegripz` under the user's cache folder (`$XDG_CACHE_HOME` or
`~/.cache`; on Windows `%LOCALAPPDATA%`), never the repository; a scan
that is stopped goes on from
where it was. `cargo build -p vicegripz --no-default-features` builds
the command line without the window. On the first run, when that folder
is empty and an older viewer's cache folder beside it exists, its
indexes and dictionaries are copied (never moved), so the dump is not scanned again
(`vg_content::migrate`; only files in the formats this version reads).
What is kept for an archive is named by the archive's file name and a
fingerprint of the file itself (its size, time of last change and first
4 KiB; `vg_content::cachekey`), not by the folder it lies in, so a dump
folder renamed or moved keeps its indexes; the dictionary of names is
keyed by the archives' names, sizes and times the same way. Files kept
under the names of earlier versions (a hash of the archive's whole path)
are found and linked to the new names the first time they are asked for.

The window: the dump's folders at the left. A `.ttpf` lists its textures
as rows or as thumbnails (decoded as they come into view), with a filter
over size, format and id (a whole id goes to its texture); a texture shows
its picture with format, size, chunks, a mip slider and a slice slider for
arrays, cubes and volumes, and buttons that show its colour or one
channel (R, G, B, A) as grey. A picture in which one or two colour
channels hold one value everywhere is marked *looks packed*: such a
texture keeps masks or data in single channels for a material to
combine, and is no colour picture. That is most textures stored in a
plain (not sRGB) format: in one interior database, sampled every eighth
texture, a colour channel is constant in 84% of the plain BC1 textures
(mean R 80, G 120, B 222: normal and mask maps) and in 46% of the plain
BC7 ones, against 1% of the sRGB BC1 and none of the sRGB BC7 (mean R
154, G 143, B 134 for sRGB BC1: the warm order of photographs of wood,
brick and skin, so the channel order of the decoder is right). The
cyan sheet of handwritten notes is such a texture: R near 0, B 255,
the writing in G. An `.rpf` shows its header and two lists: its
payloads as a scan found them (a button scans, with progress and a stop),
filtered by kind, each shown as text, as a hex view or, for an audio bank,
as its streams with play, pause, stop and a seek bar; and its shader records with the text of
the one picked. Export buttons write the picture, a payload or a stream
into a folder the window remembers. The line at the bottom says what is
not read and why. Files are opened and decoded on background threads,
files are mapped and never read whole, pictures are kept up to 256 MiB and
1,024 thumbnails. Sound plays in the window on the default output device
(`cpal`: ALSA, PipeWire through it): any stream the reader decodes (Opus,
XMA, PCM, the interleaved multichannel ones), its channels folded down to
the device's and its rate converted. Without a device (a headless run) it
plays silently, keeping time, and nothing fails.
`vicegripz gui <dir> --open <file> --entry N --screenshot <png>` draws,
writes a picture of the window and closes: the self-test (it prints
the seconds from the window's opening to the picture and the status
line then, which says what textures are on the GPU: `picture after N
s: ...`;
`--world x,y,radius` shows a region of the world instead, and `--smoke
pick,select2,move,gizmo,scale,revert,save,load,lod,fly,stream,lists,wire`
does those steps, one a frame, once the region is loaded; the steps of a
flight and of the categories are under *Flying the whole map*, those
of the Models view under *The Models view*; `--channel r|g|b|a` shows
a texture by one channel). In any view's steps, `snap:<name>` takes a
picture once what is shown has settled (`<name>.png` beside the
`--screenshot` picture, or a path) and goes on with the next steps, so
one start of the viewer takes a set of pictures (`gui/snap.rs`).

**The window's look** (`gui/theme.rs`, `gui/kit.rs`). Three themes,
Sunset (the default), Neon Night and Ocean Dusk, each a ramp of tinted
near-neutral surfaces with hairlines and three text roles, and one
accent from the theme's gradient (the gradient itself stays for the
map's tiles), so the model in the view carries the colour. A 3D view's
controls float over its corner, the rarer ones in an overflow menu;
the side panels fold to a rail (the command key and B for the files,
with Shift for the view's panel; Ctrl, or Cmd on macOS), remembered.
Hashes, offsets and ids show as small mono tags, counts with thousands
separators. Restyled following unslop by Damir Sokolovsky (github.com/heydamir/unslop, CC BY 4.0).

**The programs at startup** (`gui/gpu/program_cache/`). The running
viewer never parses WGSL: the build script (`apps/vicegripz/build.rs`)
parses and validates every program `gui/gpu/sources.rs` lists and embeds
their naga IR, keyed by a hash of each source, and the views make their
shader modules from it. The `.wgsl` files stay the source of truth: an
edit rebuilds the pack, and a program that does not parse stops the
build with naga's message; a new program goes into `sources.rs`. The
pipelines are built through wgpu's pipeline cache where the device has
one (Vulkan): a file per adapter, driver and wgpu version in the cache
folder's `gpu/`, loaded at start and written back on a thread (a
temporary file, then a rename) after new pipelines;
`VG_PIPELINE_CACHE=off` builds without it. The scene's pass pipelines
and the timecycle's programs are made on threads of their own, all
before the first frame. `VG_STARTUP=1` prints, at the first frame a 3D
view draws, the time to it: the window and device, the shared programs
(and the modules and pipelines in them), and the rest. Measured on an
RTX 5060 Ti (Models view, headless, three runs each; the medians): the
modules 30 ms before, 5 ms now; with no compiled pipelines to reuse
(the first run, a new driver, or a full driver cache) the shared
programs 2.6 s before, 0.7 to 0.9 s now; warm, about 0.1 s before and
now (the driver's own disk cache made the old start warm already; the
file of our own keeps it warm when that cache is full or cleared). The
time to the first frame is otherwise the dump's reading, not the
programs.

An archive that is scanned has a third view, **World**: the world of the
whole folder (every scanned archive's maps and models), as a map of its
placements seen from above, on which a middle is clicked or typed and a
radius set, and the region about it in 3D (next sections). A memory image
picked in the payload list that holds a model is shown in the same 3D
view, with its textures. A fourth view, **Models**, lists every model
of the folder's scanned archives and shows the one picked alone (*The
Models view* below), or puts vehicles, weapons and characters together
from their parts (*Assembled models*).

## Where the code is

| What | Where |
|---|---|
| `.ttpf` structure (header, chunk table, directory records), pure | `crates/vg-game/src/ttpf.rs` |
| `.rpf` header and the plainness measure, pure | `crates/vg-game/src/rpf.rs` |
| Audio bank structure (`ADAT`), pure | `crates/vg-game/src/adat.rs` |
| Shader records | `crates/vg-game/src/sgd5.rs` |
| A shader record's native GFX10 programs and their instructions as text (the DXBC container, the console's `XDAT`/`XBCH`/`FSSM` payloads and AMD's `FSPX`, and a decoder whose opcode tables are generated from AMD's machine-readable RDNA 2 ISA specification) | `crates/vg-gfx10` |
| BCPack, tiled layouts, XMA2 | `crates/vg-formats` |
| Textures as stored for the GPU (`bc.rs`), the decoded cache (`bccache.rs`) | `crates/vg-content` |
| Textures to the GPU as stored (`gui/gpu/upload.rs`), streaming's side on the GPU (`gui/gpu/stream.rs`), what the views read (`gui/view_textures.rs`) and the streamer (`gui/streamer.rs`) | `apps/vicegripz` |
| File access, chunks to pixels, the scan and its index, audio to samples, shader records to text, statistics; the asset-policy guard (`policy.rs`) and the first run's copy of the old cache (`migrate.rs`) | `crates/vg-content` |
| Memory images (`image.rs`), the types a directory describes (`schema.rs`), vertex blocks and meshlet groups (`mesh.rs`), models with materials (`model.rs`), placements and the world index (`world.rs`), interiors and their instances (`interior.rs`), a region as things to draw (`scene.rs`), the software rasterizer (`raster.rs`) | `crates/vg-content` |
| Extensions, time archetypes, scenario points (`marks.rs`); one category per placement (`category.rs`) | `crates/vg-content` |
| The title's weathers and time of day: keyframes, the sun, what a renderer takes (`timecycle.rs`, `timecycle/`) | `crates/vg-content` |
| The timecycle's sky, atmosphere, water, exposure and tone curve on the GPU (`gui/gpu/atmosphere.rs`, `gui/gpu/air.rs` and their programs); the hour and weather of a view (`gui/daylight.rs`, `gui/world/timecycle.rs`) | `apps/vicegripz` |
| Every model with its facts and category (`catalogue.rs`), how a part is coloured from its material (`look.rs`), skeletons (`skeleton.rs`) | `crates/vg-content` |
| The dictionary of names (`names.rs`) and the pass that gathers it (`gather.rs`); scenario types' activity groups (`activity.rs`); player interactables and why (`usable.rs`) | `crates/vg-content` |
| The names in the World view: groups, legend, filters, what a pick says (`gui/world/named.rs`); the self-test's steps (`gui/world/smoke.rs`) | `apps/vicegripz` |
| The Models view (`gui/models/`: the list, the pass, the pane, the self-test's steps, the skeleton overlay `bones.rs`); the Assembled mode (`gui/models/assembled/`: the view, its reading `build.rs`, its steps `smoke.rs`) | `apps/vicegripz` |
| Models put together: grouping by names and bones, the plans of where each stands (`assembly.rs`); the shading families (`look.rs`) | `crates/vg-content` |
| Animation clips: clip dictionaries, clips, animations and their sequences (`anim/`); posing by a clip (`pose.rs`) | `crates/vg-content` |
| Lip sync: the face clip a spoken line's stream carries, dialogue banks (`speech.rs`) | `crates/vg-content` |
| Command line and window; the GPU drawing (`gui/gpu.rs`, `gui/view3d.rs`), the World view (`gui/world.rs`), flying the whole map and the categories (`gui/world/fly.rs`), the inventory of types (`types.rs`) | `apps/vicegripz` |
| How the views' programs are made: the build's naga IR pack, the pipeline cache on disk, the startup's times (`gui/gpu/program_cache/`, the sources `gui/gpu/sources.rs`, `build.rs`) | `apps/vicegripz` |
| The window's look (`gui/theme.rs`); the zoomable map, the minimap and the compass (`gui/world/map.rs`) and the map's tiles (`gui/world/tiles.rs`) | `apps/vicegripz` |
| The particle effect library: lists, rules, keyframe properties, behaviours (`effects.rs`, `effects/`) | `crates/vg-content` |
| Collision bounds (`bounds.rs`) and their index by box (`collision.rs`); fragments' physics (`fragment.rs`); the materials file and the peds' capsules (`physdata.rs`) | `crates/vg-content` |
| The solver behind a module of our own (`physics/`: bodies, colliders, stepping, the walker, bounds as colliders); the World view's physics (`gui/world/physics.rs`, props `gui/world/physics/dynamic.rs`); `vicegripz collision` (`collision.rs`) | `apps/vicegripz` |

Tests run on made-up data only (`vg_content::synthetic` writes
texture database files for them).

## `.ttpf`: the streamed texture database (`RDS5`)

The bit layout is in the module comment of `ttpf.rs`. In words:

- A file is a **paged address space** (4 KiB pages) cut into **chunks**.
  The header is the magic, the chunk count and the unpacked size; the table
  that follows has 8 bytes per chunk: file offset (in units of 256 bytes),
  address page, the codec, and how many bytes at the end of the chunk's
  span in the file are unused. A chunk ends where the next starts; the last
  entry only marks the end.
- A chunk is **stored, a zlib stream, or a BCPack stream** of one BC
  format, never both in one chunk here (the format has room for both, and
  the console's DirectStorage takes both in one request). In the dump
  surveyed nine chunks
  in ten are zlib and one is BCPack (mostly BC1, then BC7), in bases and
  streamed mips alike; a handful are stored.
- **Chunk 0 is the directory** (`ETPF`, stored): 16 bytes per texture
  (width, height, mips kept together, mips streamed, DXGI format, depth or
  array size, shape, first address page, and bits not decoded), then one
  64-bit id per texture in ascending order (a hash of the name; the file
  holds no names), then high-entropy data whose meaning is not known (24
  bytes per texture and a part of variable size).
- A texture's memory is a row of **parts in the console's tiled layout**:
  the base (its smallest mips together, as one texture with a mip tail),
  then each streamed mip from the smallest to the largest, each a texture
  of its own. Each part is a run of whole chunks (one as a rule, one per
  slice for arrays, a few for the largest), so the title reads a mip
  straight into place. The tiling is
  the 4 KiB standard mode (`SW_4KB_S`), or the 64 KiB display mode
  (`SW_64KB_D`) where the record's bits 56-57 are 0. The block size
  follows from the sizes (the parts must fill the texture's span exactly
  and end where chunks end, and the reader checks both for every texture);
  standard against display was settled by looking at decoded pictures.
- To pixels: unpack the part's chunks, detile
  (`vg_formats::texture`), decode the blocks (BC1 to BC7 through the
  `bcdec_rs` crate; plain 8-bit, 16-bit and half-float formats directly).

- A **cube map's streamed level is the whole cube again** at that size,
  every smaller mip with it, as one six-slice texture, so each level can
  be used without the ones before; any part of a cube over 128 KiB is
  filled up to a multiple of 64 KiB. (Checked by halving each mip and
  comparing it with the next: mean differences of 0.2 to 3 of 255 against
  10 to 200 for a mismatched picture.) A cube is in the 4 KiB standard
  mode whatever its record's bits say, so that mode is tried first; a mip
  is read from the last part that holds it, an earlier one where that
  fails. With these rules all 357,115 entries of the dump's 57 databases
  (`data/ttdb` and each `pack/<name>/data/ttdb`) are placed whole and
  read, and all 567 cubes read from mip 0 (the ignored tests of
  `crates/vg-content/tests/dump.rs`).

**As stored, for the GPU** (`bc.rs`). A flat 2D texture of a block
format (BC1 to BC7) or of RGBA8 is also given as plain mips: each
mip's 4x4 blocks (or texels) detiled into rows, not decoded
(`BcMips`: the DXGI format and per mip its level, size, row bytes,
rows and bytes). `TextureFile::bc_layout` and `Library::bc_layout`
say which mips each part holds (the base first, mip 0's part last),
and `decode_bc(key, part)` gives one part's mips, unpacking that
part's chunks alone; a dictionary texture is one part of every mip.
The window uploads these as they are (*Textures in the 3D views*
below); the pixel path stays for thumbnails, export and the formats
the window does not send as blocks.

**The decoded cache** (`bccache.rs`). A part packed with BCPack is the
slow one to read (about 2 ms a 150 KB chunk), so a library made
`with_decoded_cache` keeps each such part, once decoded, as plain
blocks in the cache folder (`textures/<database>-<fingerprint>.bcdata`
with a sorted `.bcindex`), and reads it from there (memory-mapped)
after. The data file only grows; the index is written beside and moved
into place every few hundred records, every 2 s and at the end. The
name carries the database's fingerprint (`cachekey.rs`), so a changed
database gets a cache of its own. One program writes a cache at a time
(a `.bclock` file with its process id); another meanwhile only reads.
The window fills it as it goes (`VG_TEXTURE_CACHE=off` reads without
it); `vicegripz cache-textures <dump>` fills it for every database at
once, `--threads` side by side (default 4), passing over what is kept.
Measured on the dump: a full fill decodes 108,472 parts of the 57
databases into 15.6 GiB in 60 s on 6 threads (the packed parts take
12.45 GB in the databases). The region about a test point, radius 150,
reads 56 MiB of such parts: with the cache empty it settled in 29.9 s,
with it filled in 38.1 and 28.6 s, and without it in 24.4 and 26.4 s,
so for a region the cache's gain is within the run-to-run spread (the
parts decode in well under a second on the loaders' threads), and the
same pictures come out (a mean difference of 0.3 of 255, as between two
runs). The cache is therefore filled lazily by default; the full fill
is there for a slow machine, at the price of about 16 GiB of disk.

**How far it reads.** Every texture of the dump surveyed has a place for
every mip, and `vicegripz check` decodes all of them. Not read:

- The directory's bits 56-63 of the first word (bits 56-57 choose the
  tiling; the rest is unknown), bits 21-63 of the second (they start with
  5-bit size codes of the parts), and everything after the ids.
- **Names.** Entries are known by id only. The names are presumably in the
  archives, behind their table of contents.

## `.rpf`: the archives (`RPF9`)

- The **64-byte header is plain**: magic, where the table of contents ends
  (the payloads start there), where the table's last section starts, a
  record count, and fields not decoded (`rpf.rs` lists them).
- The **table of contents is encrypted.** The evidence, which
  `vicegripz info` prints for any archive: its bytes are noise (7.99
  bits of entropy per byte for the larger tables, no 16-byte block twice,
  no text beyond what noise holds, no deflate stream at any offset), and
  yet its last section has exactly the size the header's count gives (8 + 1
  or 8 + 2 bytes per record) rounded up to 16 bytes: plain sizes padded to
  a 16-byte block, which is what a block cipher leaves and a compressor
  does not. (That holds for the 22 archives of the dump; a nested archive
  whose field at +0x22 is 2 where theirs is 1 has a larger last section.)
  The first 32 bytes of the table are the same in every archive.
  The scan-based reader stops at the clear header.
- The **payloads are not encrypted as a whole**, and can be found without
  the table (next section).

The `vicegripz rpf9` commands open native tables in the ViceGripz process.
`rpf9 list` gives stable entry IDs, `rpf9 read` reads one entry, and
`rpf9 verify` checks that every member can be decoded. `rpf9 inspect` and
`rpf9 edit` show and edit decoded placements. To share map entity edits
with the World view, use the same sidecar patch folder for
`rpf9 edit --world-patches` and `gui --patches`. This requires the entry to
match a map in the World view's scan. Pass `rpf9 --workspace` (or set
`VG_RPF9_WORKSPACE`) to select the input workspace; there is no default.

`list`, `verify`, `find` and `read` take `--archive` for one staged root,
or `--file` for any RPF9 file wherever it lies. A file's entry IDs are its
slots alone (`3/42`), and reading one gives the raw bytes, without
overlays. Tables key entries by name hashes, not names. `rpf9 hash` prints
the 32-bit and 64-bit hashes of a path. `rpf9 find` lists the entries, at
any depth, whose hashes match a path given with or without its type's
extension. `rpf9 read --name` reads the one entry that matches. Entries
take their names from paths in the executable. `--names` adds more
candidates from a text file, one per line, and a line only names an entry
whose hashes it matches. Such lists stay outside the repository.
`--executable` reads the keys from an executable other than the
workspace's. The reader incorporates code from OpenRAGE v0.7.0
under GPL-3.0-only.

## Payloads without the table of contents (`scan`)

One pass over an archive at 16-byte steps (`vg-content/src/scan.rs`)
finds what marks itself:

- **zlib streams.** A file is stored as one stream per 64 KiB unpacked,
  each starting at the next multiple of 16 after the one before, so
  streams that follow each other that way, all but the last unpacking to
  exactly 64 KiB, are one file. A file of an exact multiple of 64 KiB
  cannot be told from the file after it.
- **Stored files that say their own size**: a nested archive's header
  (the same constants as its parent's; its payloads follow and are found
  by the same pass, but where a nested archive ends is not in its plain
  header, so the list is flat), an audio bank, a Bink 2 video.
- **What lies between**, zero padding trimmed: *tagged* if it starts with
  four letters or digits (the shader file is one such stretch), else
  *unread*: high-entropy bytes that are neither. They are a quarter of a
  percent of the dump's archives.

The kind of a file comes from its first bytes unpacked: XML, text, a
magic of four characters, a *page directory* (a memory image whose first
page carries a marker and a version at +0x10), other *pages* of memory
images (eight zero bytes, then a pointer into the 0x5000_0000 space), or
binary. Nothing has a name: names are in the table of contents. The list
is kept as 40 bytes per item in the cache folder and written as the scan
goes, so a scan can stop and go on.

## Audio banks (`ADAT`)

A bank is stored plain: a header with a table of streams (an id that is a
hash of the name, and tags), then per stream tagged pieces: its format (32
bytes: sample count, rate, codec, channels), its data, tables for seeking
and loudness (not read). Nearly every stream is **Opus** (99.4% in the
dump surveyed): the data is 2048-byte blocks of length-prefixed packets,
decoded at 48 kHz whatever rate the format names, the sample count being
in those samples. The first 312 samples a decoder gives are the encoder
library's usual lead-in and are dropped; the bank does not store that
number. A few streams are plain samples (16-bit, or 32-bit float) or
**XMA2** packets, decoded by `vg-formats`' XMA decoder as it is.
Streams of several channels interleaved in blocks (a tag of their own;
music) and streams without a format are listed but not decoded. A
spoken line's stream also carries its face clip and a loudness
envelope (*Faces that talk*).

## What is not readable, and why

| What | Why |
|---|---|
| Names of anything in an archive, and which payload is which file | the native tables (`vicegripz rpf9`) give every member a type and hashes of its name; the reader resolves no names, and the dictionary names about 11k of the 263k 32-bit hashes (drawables, maps and texture databases carry 64-bit hashes only) |
| The *unread* stretches of archives | neither zlib streams nor known stored files; high entropy |
| Texture names | not in the `.ttpf`; ids only |
| Audio streams of several interleaved channels | their block layout is not decoded |
| Navigation, the move network's graphs | found as memory images (`anim.rpf`'s page directories among them); their structures are not decoded |
| Which surface material a collision polygon names; what the collision type bits mean | the polygons' material ids match no hash or order of the materials file's names tried; the type bits' meaning is read off how the map pairs them, a stand-in (*Physics* below) |
| A material's values (layer tints, which set of coordinates and what scale a layer is read by) | their names answer, where their values lie is not settled (*Materials* below) |
| A broken fragment's parts drawn apart; which fragments the title keeps fixed; the groups' joints and the units of their strengths | the parts are simulated but drawn as one model (per-part transforms are a renderer follow-up); the fixed flag and the groups' joint values are not read (*Physics* below) |
| Which clips a character plays when | the move network and its data choose at run time; the Characters panel offers standing idles found by their dictionaries' names (*Animation clips*) |
| The colour and specular maps of skin | the skin materials name them, but no texture database lists their ids and no plain payload holds them (*Assembled models*) |
| The bones of a garment's own rig | a garment's palette names bones (about two in three of a t-shirt's) that are in no skeleton of the plain payloads; their weight follows the nearest main bone |
| What goes with what (a ped's variation data, a vehicle's kit and colours, a weapon's components), a tyre's size, garments' colours | not among the plain payloads; the Assembled mode joins by names and bones and offers colour pickers (*Assembled models*) |
| Hair | the hair drawables are placeholders of one triangle at the crown; no other plain payload names them; five coarse distant shells are the only hair geometry (*Assembled models*) |
| Scripts (missions, safe codes and other game logic) | see *Scripts* below: their payloads are found, their format is not read |
| What a material's parameters other than its textures mean; which shader draws it | the hashes of their names are read, nothing more |
| Most scenario types' and model sets' names; the names of most extension types | not in any plain payload (*Names* below): 12 of 1,638 scenario types are named there; 96 with names composed of their words (`compose.rs`), 24.4% of the points; 102 (28.0%) with the names of the members only the native tables give (below); grouped by the scenario info file that defines or names them (`scenario_info.rs`: 1,599 types, 99.7% of the points have a group) |

## Memory images

Most payloads are memory images (`vg-content/src/image.rs`): a
*system* segment of structures whose pointers are `0x5000_0000 + offset`,
and often a *graphics* segment of buffers at `0x6000_0000 + offset`. In an
archive an image is a row of pages, the system segment's first.

- **The page map.** The root's pointer at +8 leads to eight zero bytes
  and two counts: the pages of the system segment and of the graphics
  segment. A page is one zlib stream; a page of more than 8 MiB is cut
  into streams of 8 MiB. (The scan's items are not pages: a page of
  exactly 64 KiB comes out as one item with the page behind it, so pages
  are counted in streams.) Where the map does not read, the older ways
  hold: a directory's blocks tile its system segment, and without one
  the split is where most pointers land inside their segment.
- **Page directories** list their blocks (type hash, size, pointer) and
  describe the types the blocks are instances of (`schema.rs`): a table
  of structs (name hash, size, members) and per member its name hash,
  offset and type. The file holds no names, only their hashes, and the
  hash is a public one; a reader finds the types and members it knows by
  the names it asks for and takes their offsets from the file.
- **Images of pages without a directory** have no types written in
  them; a structure is known by its form and by what points at it.

`vicegripz census` counts what images hold (kept in the cache folder).

## Models

A model's image is followed from its root (`model.rs`); nothing is
paired by sizes any more.

- Three roots hold models: a **drawable** is the root itself, a
  **fragment** points at its drawable, a **dictionary** has an array of
  name hashes and an array of as many drawables.
- A drawable has a sphere and a box about it, up to four **levels of
  detail** from the finest, each a list of parts, a pointer to its
  **materials**, and its **name** as text. A part is a list of
  geometries with a material number each. A geometry points at the
  records of its two buffers.
- The **vertex block** (`mesh.rs`): a table of up to 23 attribute
  streams by slot (a tag that is stride and type, and the start), then
  for packed positions the corner of the mesh's box, a word for the axis
  order and the size of a step along each axis. Read:
  - positions: 8 bytes in fields of 24, 24 and 16 bits in steps from the
    corner, the 16-bit field being the axis the word names (0: stored z,
    y, x; 1: z, x, y; 2: x, y, z), or three floats (such a block has no
    box and its streams start behind the table);
  - normals with their tangents: 4 bytes in one of two forms, told
    apart by bit 31 (`mesh::unpack_frame`). Set: the normal as two
    10-bit numbers on an octahedron and the tangent as a turn about the
    normal (bits 20-29, -pi to pi) away from the frame the normal alone
    fixes. Clear: the normal as two 8-bit numbers on an octahedron
    (bits 0-15) and the tangent as two 7-bit numbers on another (bits
    16-29). Bit 30 is the bitangent's sign. Or three floats;
  - texture coordinates: two floats, or two signed 16-bit numbers of
    the range -1..1 times the block's scale, the header's last word (4
    on the blocks looked at: 8,192 to one); v grows downward;
  - colours: 4 bytes (read, not drawn).
  - the skin: in slots 6 and 7 the weights (four bytes each, out of 255,
    the eight adding up to 255) and in slots 8 and 9 the bones, numbers
    into the part's palette: four bytes each (tag `0x25`) or four 32-bit
    words each whose low 12 bits are the bone (tag `0x8c`, a `fb1`
    head's).
  Some blocks have a byte per vertex between two streams that the table
  does not list; a block's vertex count is what every stream has room
  for. Slots 11, 14 to 19 (more coordinates, a 16-byte stream in 17)
  are not read. What slot 17 is, from the programs that read it (the
  skinned mesh programs `MSNC_VS_TransformSkinD`, `..._PedTransformSkinAlpha`,
  `..._PedTransformSkin_Decals` and the skinned shadow programs read the
  header's word for it at +0x44):
  - in garments and other skinned parts (8 bytes): the vertex's place in
    a deformation lattice: a cell's number (15 bits; bit 15 set: none)
    and three 16-bit fractions, by which the shadow program blends the
    eight corners of a lattice cell whose displacements are made at run
    time (none in a part's rest pose);
  - in heads (16 bytes, tag 0x84, non-neutral on two in five of a head's
    points, all in the face): a half float scale and fourteen signed
    bytes (byte / 255 - 128 / 255, times the scale) that the programs
    multiply into the vertex's bone matrices, so they act through the
    face rig's bones; read off one program, not tried against an
    animation. Neither is shape data with weights of its own (no morph
    targets, no wrinkle maps), so no sliders are offered.
  The textures the eight-bone skinning programs sample are world-space
  fields (3D volumes and 2D maps placed by a box: wind, water, trails),
  made at run time; the face's blendshape weights come from the
  animation graph at run time (`CS_BlendshapeTranslationsHSSGraphOutputExtract`).

  This is how the title's own mesh programs read a block (`MS_VS_TransformD`
  and its kin, read from the shader archive's native programs): a
  meshlet a workgroup, each vertex decoded as above, then moved by its
  placement's matrix (three rows of four); skinned programs blend up to
  four bones' matrices by the weights (`MSNC_VS_TransformSkin*`), and a
  character's parts are skinned before they are drawn, by compute
  programs (`CS_PedStandardSkinning_*`: four or eight bones, each
  weight over the sum of the point's weights, a part's bone numbers
  looked up in a table to the skeleton's matrices) whose results the
  `MS_VS_PedTransformPreSkin*` programs read back. Nothing else moves a
  point: no per-meshlet scale, no wind on these. Before, the 8-bit form
  of the normals was read as the 10-bit one: two in three of a head's
  normals were wrong, which is why heads agreed with their faces on a
  third of their triangles; they agree on 98% now.
- The **palette** of a part: at +0x14 the number of bones and at +0x28 a
  pointer to as many 32-bit hashes of the bones' names in lower case, in
  ascending order (the public hash `schema.rs` uses): the bones a skinned
  geometry's points name by number. A character's body part names
  bones of the body type's whole skeleton (all 199 of an upper body's
  were found there by name); a garment names bones of its own rig too.
- The **meshlet group**: counts (the first's low 17 bits the meshlets,
  flag bits on top), 16 bytes per meshlet (its vertices and triangles,
  its first reference and first triangle, each with a 17th bit in the
  counts), a word per triangle (three 7-bit indices local to its
  meshlet and the meshlet's number), then 16-bit references into the
  vertex block. Read meshlet by meshlet from each one's first triangle,
  as the mesh programs do.
- A **material** has the hash of its shader's name, a table of textures
  and its parameters: the texture parameters first (the hash of the
  parameter's name and the texture's place in the table), then values.
  A texture names itself by the **64-bit id the texture databases know
  it by**. So a mesh is joined to its textures without the table of
  contents. Which texture is the colour is told by its format: **the
  first of a material's textures, in parameter order, that the databases
  hold in an sRGB format** (normals and masks are stored plain). The
  databases under `pack/` are part of the set.
- **Texture dictionaries.** A texture's name record states, besides the
  id, the hash of the texture's name (where +0x10 holds 6, at +0x18).
  Textures in no database are found by that hash in **texture
  dictionaries**: memory images whose root is laid out like a dictionary
  of drawables, its entries textures (size, format and mips at
  +0x38..+0x42, a full mip chain in the graphics segment in 4 KiB
  standard blocks; each dictionary comes as a small copy and a full one,
  the larger kept). A reference is looked up in the databases by id,
  then in the dictionaries of the model's own archive, then in those of
  `textures.rpf` and `data.rpf` (`vg_content::sources`). An archive's
  dictionaries are found by one pass the first time they are asked for
  (half a minute for `levels.rpf`, a second or less for the others) and
  kept in the cache folder. Measured with `vicegripz models`: a pack's
  world archive (`core_restofworld.rpf`) finds 5,834 of its 9,712
  references (4,042 in the databases, 1,725 in its own dictionaries, 67
  in the shared ones), `shared_minigame000.rpf` 65,868 of 73,426 (64,601
  in the databases), `data.rpf` 10,603 of 13,413 (10,378); the region
  about a test point, radius 150, 56,166 of 65,726 (54,553), and 9,861 of
  its 10,076 parts have a colour texture (9,732 from the databases
  alone). A named colour found only in a dictionary at 4 by 4 texels is
  a placeholder and is not taken (`scene::is_placeholder`): the batched
  props' `prop_batch_lod` level names one, a flat (0, 0, 128) in
  `textures.rpf` and the only texture of that name, which its pixel
  program (read in its translation) multiplies by the tint palette's
  colour as `diffusetex`. Taken as the colour it drew distant roof
  units navy; without a colour they draw in their tint, as they did
  before the dictionaries were searched.

  Most ids in no database are aliases (`vg_content::aliases`): textures
  that were the same were stored once when the title was built, and a
  table in `textures.rpf` (a payload starting `EDUP`: a count, then
  pairs of u64 ids, the alias and the id kept) maps each other id to the
  copy kept, very often a small constant texture (a slot's default). The
  title resolves through the same table at run time (its memory holds it
  pair for pair). Measured: 17,431 pairs, resolving 92 % of the slots
  whose id is in no database (7,293 of 7,926 such ids). The library
  resolves an id through it before its lookup, and knows an alias by
  the id kept (one upload for every id that names a copy).

  A reference that is not an alias either is not a lost file. A reference's 64-bit id
  is a key of the texture's content, not of the texture: found ids are
  shared by many names (one 4 by 4 by 93,506), and the unfound ones
  (7,926 contents, seven of them a million slots) are in no dictionary
  of any archive by any of their names either, nested archives included
  (12 of the commonest searched; a known name found as a control). The
  title binds its own one-block defaults there (measured in a running
  frame: in every `standard` draw with no colour texture, all four at
  once), so a colour named but found nowhere draws the white default
  (white times the palette and tint, not the untextured grey) and a
  specular map the default `90 07 8f 07 ff ff ff ff` (no metal, roughness
  60/63), as `sources::TitleDefault` one-texel textures under keys of
  their own. A missing normal map already draws as the title's flat one;
  the title's navy second texture has no slot of ours (our slot 1 is a
  second colour layer, not its mask); an emissive map found nowhere (the
  interiors' `emissivetex`, 99.8% of them) is not given the white yet:
  times the emissive values it could light interiors the title leaves
  dark, which is not checked. `vicegripz materials` lists a
  material's values and, for each texture found by name, every archive
  that holds that name and at what size.

Checked on every model read (`vicegripz models`): nearly every geometry of the finest level reads, the
stored normals agree with the faces, and most materials have a colour
texture. The axis order was settled by the box a drawable states for
itself and by the normals; texture coordinates by drawing.

**Levels of detail within a drawable.** A drawable states how far each
of its four levels is drawn at +0x70: four floats, the finest level's
first. A model of four levels read on the dump switches at 29.5, 41.2
and 57.8 m, its last 9998; one of two levels at 60 m; a model of one
level states 9998 for all four (drawn however far). The window's world
view loads every level, each one's parts after the previous level's,
and draws each placement with the parts of the first level whose
distance, times 0.64 (the title's Series X scale, `scene::DISTANCE_SCALE`:
it keeps 10/20/45 m as 6.4/12.8/28.8), reaches it from the eye (an orbit
draws the finest). The
ray-traced shadows build a structure per level and trace each
placement at the level it is drawn at, so a far placement costs its
coarse level there too; the coarsest is built first and stands in
until the finer ones are.

**Loading a region.** Six threads read a region's models (the machine's
threads less two, at most six); what they read waits for the window,
which hands it to the GPU while less than two frames' uploads (24 MiB
each) wait there. Handing it over only once nothing waited took one
model or picture a frame: a region of about 3,170 models took 52.6 s to
read on six threads and 64.3 s on twelve; with the two frames' room it
takes 10 to 15 s on six (live, warm cache). Each region logs
`region: <n> models read in <s> s on <t> threads`.

`export <rpf> <item> --out x.obj` writes a model with normals and texture
coordinates, `--out x.png` a picture (textured with `--textures`).

**Skeletons** (`skeleton.rs`). A drawable's pointer at +0x18 leads to
its skeleton (0 without one): +0x28 the bones, 0x50 bytes each (a turn
against the parent as a quaternion, a place in the parent's space, a
scale, a pointer to the bone's name), +0x40 a signed 16-bit parent per
bone, +0x60 a 64-bit signature shared by skeletons of the same bones,
+0x6c the number of bones. Reading one is a few hundred bytes, so the
Models view draws it: each bone placed by chaining its turn and place
to its parent's, a line to its parent. Of the 383,918 models 79,815
carry one: a human head a face rig of 43 bones, a garment a few bones
of its own, an animal's
body 100 to 200, a vehicle its wheels and doors, the physics shapes of
characters the main joints at the origin. The places look right on
heads (the rig sits in the face); they were not checked against an
animation.

## Materials: layers, grime, occlusion

A material's texture parameters are known by the hash of their names
(`model.rs`), and asked by name (the public hash `schema.rs` uses) they
answer (`look.rs`): `diffusetex` is the colour of the plain shaders
(`standard`, `standard_dirt`, ...; `diffusetex2` a second one);
`lyr0diffusetex`, `lyr1diffusetex`, `lyr2diffusetex` the colour layers
of the layered ones (`standard_2lyr`, `standard_3lyr`,
`standard_uber_4lyr_...`), each with its `lyrNnormaltex`;
`dirtdiffusetex` a grime map laid out like the first layer, near white
with grey patches; and `tintpalettetex`, `lyr2controltex`,
`speculartex`, `bumptex`, `emissivetex`. The colour is now the texture
in that role (`diffusetex`, else `lyr0diffusetex`); for the plain and
layered shaders that is the first sRGB texture as before, so the role
is what it was all along. A material that names its colour but whose
texture is in no database (a vehicle's paint, a placeholder of 4 by 4
texels) is drawn in its plain tint, no longer with whatever sRGB
texture comes first (a decal, a dirt map); a material that names
neither keeps the first sRGB texture.

Why a building looked like "a tiny tiled image" up close: its finest
model is layers tiled at a few hundred texels a metre (a 155 m tower's
facade is one `standard_3lyr` material whose first set of coordinates
runs over 49 by 26 repeats of a concrete panel), where its coarse
stand-in carries one picture baked from the whole look. What breaks the
repeat up in the title is drawn now (GPU only; the software picture and
the exports keep the colour alone):

- **the second layer**, blended by a layered mesh's second colour
  stream (slot 12), whose red runs from 0 to 255 over a surface;
- **the grime**, multiplied in;
- **the ambient occlusion**: on the world's meshes the first colour
  stream's red is 255 in the open and down to about 50 in corners and
  under eaves; it darkens the ambient light (not the sun). A mesh whose
  red is dark on the whole (under a quarter on average: a vehicle's body
  has 0 there, the stream meaning something else) is left unoccluded.

A stretched banner ("tiny tiles" up close on a cloth model) is another
case: 44 of its 754 vertices, a run at the end of the block, carry
texture coordinates of -20 to 172 where the rest lie in 0 to 1, and the
triangles that use them repeat the picture many times. Which stream
those vertices should be read from is not known; they are drawn as
read.

**Cut-out textures keep their holes in their mips** (textures read as
pixels; those uploaded as stored draw the title's own mips,
*Textures in the 3D views*). A wire mesh's
texture is alpha 0 in its holes; averaged into smaller mips the wires
and holes become a grey alpha that the cut (alpha under 0.19) keeps or
drops whole, so a fence or a helipad's netting read as solid panels
from a few metres away. A texture whose alpha cuts holes (a twentieth
of its texels or more clear and as many solid) gets its mips made here
with each mip's alpha scaled so that the cut keeps the share of texels
it keeps of the picture itself.

**The material's values** (`model.rs`). After the texture parameters
a material lists its value parameters: the hash of the name and a word
whose low byte is 3, whose bits 8 to 19 are the value's place in the
material's constants in bytes and whose bits 20 to 31 its size in bytes
(a float 4, a vector of four 16; a world material's values run past
256 bytes, which a reading of one byte for the place wrapped). The constants are
behind the pointer the pointer at +0x08 holds, packed as a shader's
constant buffer is (a vector does not cross sixteen bytes: a float pair
at 0x64 is followed by one at 0x70). Read so, `bumpiness` comes out as
1, `dirtuvscale` as (1, 1), a skin's `fresnel` as -0.3 and a garment's
as 0 (the program scales a dielectric's reflectance of 0.04 by one plus
it: 0.028 for skin, as skin is), `hardalphablend` 0. Earlier readings
took the offset field for a byte offset of the list and found nonsense
(a scale of (0, -0.3, 0, 1)). The window takes `bumpiness`,
`specularcolor`, `fresnel` and `hardalphablend` (`look::Values`); the
layers' tints and coordinate sets are there to be read the same way and
are not used yet.

**The layers' coordinates.** Named by the hash of their names, a
layered material's values include `lyr<n>uvset`, `lyr<n>uvscale` (two
floats), `lyr<n>tint`, `lyr<n>bumpiness`, `lyr<n>fresnel`,
`dirtuvscale`, `dirtintensity`, `dirtroughness`, `blendintensity`,
`blendoffset`, `heightscale`, `heightuvset` and `emissivemultiplier`
(found among the values of three regions' materials; most of the 585
distinct names there are unnamed). As the title's world programs use
them (`PS_DeferredTextured`, read from their translated code), a
layer's set is the first where its `uvset` is 1 and the second
otherwise, and its coordinates are scaled before its texture is read,
u by the first factor and v about its far edge by the second
(`u' = a u`, `v' = 1 - b (1 - v)`); some variants add offsets or a turn
from other values, which are not named yet. The window now reads each
layer by its own set and scale (a second layer at `uvset` 2 was read by
the first set before).

**The tint palette.** A material's `tintpalettetex` is in no texture
database or dictionary: the model's image holds it itself. The
drawable's materials' group lists such textures at +0x30 (each of a
dictionary texture's form, its name record holding the id the materials
name it by), and a palette's texels lie as they are in the graphics
segment, not tiled (`dictionary::own_textures`, `scene::Loaded::in_image`).
Models' held textures can share an id, and the names materials give a
reference are not the held texture's own (a model's one palette is named
many ways, other models' by the same names), so `scene::drawable_level`
gives each held texture, and its own materials' references to it, an id
of that model's (`sources::held_id`: the id mixed with the hash of the
model's name, bit 62 set). Over eight
regions this resolved 30,421 references that were missing. A palette is a
single row of sRGB texels whose width tells its own shape: its low three bits k, a
row of 256 >> k entries, and the rows the width over that (37 is 4 rows
of 8, 2051 64 rows of 32; it held for every one of 3,438 palettes seen
while the title ran, by Vulkan-Victory's notes). The world's mesh
program `MS_VS_Transform` reads it so (traced in its native code: the
width taken from the palette's descriptor, the row from the instance's
entry of a table, clamped to the last row, a default where it is below
0; the column the colour stream's blue times 255 rounded; a load of
that texel of the one-row image, nothing past the strip's end: an index
there tints nothing), and passes the colour to the pixel
stage in its first interpolant's second half; an earlier reading had
looked only at the mesh programs whose names end in D, which do not.
Ours looks it up at the vertices as well (`scene.wgsl`'s `vs_main`,
`Varyings::palette_first` and `palette_second`, the latter by the second
stream's alpha in the next row): it had looked up the column from the
blue interpolated over the triangle, which sweeps through every entry
between the corners' columns, and a palette's entries are in no order
of colour: a street kerb whose corners all pick greys drew in bands of
red, blue and yellow, and the plazas beside it in speckles of them (the
owner's report). The depth pass's vertex program (`vs_depth`) has no
palette (its material group does not bind it); to fit the two colours
in the 16 interpolants a device must offer, the room's place and size
share one and the object's scale rides with the flat fade.
The instance's row is the placement's `tintValue` (a member of the
entity's record, kept in byte 72 of the world index's record: indexes
written before it was read hold 0 there, the first row, until the
world index is built again). The pixel stage (traced in `standard`,
`standard_dirt`, `standard_fabric` and `standard_fabric_dirt`) takes
the colour as `1 + k (tint - 1)` times the albedo, `k` from the second
packed map's alpha. The characters' `_Tint`
programs have a palette of their own: the base map's green picks the
column of a palette bound per draw, three rows from a per-draw constant
(red and blue blend in the second and third); that palette and its rows
are per character and not among the plain payloads.

**Still untraced in the world's families** (`gpu/families/world.wgsl`,
`gpu/families/interior.wgsl`, the plain path of `gpu/scene.wgsl`), each
with what would trace it:

- the microdetail's anti-tiling noise: the title reads a global noise
  texture (`global_t55` in `standard`'s program) in none of the texture
  databases; a value noise stands in (find the texture among the shader
  archive's global resources or the platform texture dictionaries);
- parallax (`pxm`): traced in `standard_pxm`'s `PS_DeferredTextured`,
  the fade from 3 to 18 metres is as drawn; not yet ported, the steps
  (`15 - 14 clamp(0.2 |N.V| + 0.8 clamp((d - 3) / 15))`), a grazing
  factor (`clamp(4 (1 - |N.V|))`), the bias moving the start (not the
  end), a start jittered by the frame's noise (its amplitude a frame
  constant not read), and two per-vertex factors from TEXCOORD7
  (register 2's z and w, written by `MS_VS_TransformD`, whose draft
  leaves them unsettled);
- the alpha test's noise: an interleaved gradient noise that stays put,
  where the title's moves each frame (the `AlphaClip` programs' noise and
  its frame input);
- `standard_interior`'s probe and ambient inputs and its emissive
  exposure (the room's glow takes the scene's one emissive unit); which rooms are lit
  the window boxes decide (below), from a stand-in schedule;
- the dirt's per-instance colour ramp and level (`t147`/`t148`, `t4`
  bits 16 to 23 in the dirt programs): not among a placement's members
  (a prison map's entity records hold nothing dirt-like), so run-time or
  archetype state; the material's `dirtfactor` or `dirtintensity` and
  the dirt map's own colour are used;
- a two-layer grime's coordinates: the title reads the second set; ours
  rescales the second layer's, wrong where that layer is read by the
  first set (carry the raw second set, packed);
- the two-layer variants' grime (`prop_batch_2lyr*`, `standard_3lyr`,
  the `_decal`, `_pxm` and `_ground` kinds): taken to be
  `standard_2lyr`'s until each program is traced;
- an alpha grime sheet's coverage (`standard_dirt_alpha`, a window's
  grime with its grille in the dirt map's alpha): drawn as a decal's,
  the colour's alpha alone (its shadow program raises it by the dirt
  past a floor; its main program is to be checked).

Viewer defaults, not the title's: the untextured colour (0.78 grey or
the part's tint) and the plain path's roughness 0.6 where a texture is
missing.

## Placements, and the world

- A **map** is a page directory with a root of the map type and a block
  of **entities**. An entity is a placement: position, a turn (stored as
  the inverse of the turn the model is drawn with), a scale across and
  one upward, flags, a level of detail (the finest, coarser stand-ins,
  and a finest without stand-in), a draw distance, links to a parent
  entity, a 64-bit key, and **the hash of the name of the model it
  places**. The record's size and offsets are the file's: the directory
  describes the entity type, and the members are found by name
  (`world.rs`).
- **A model's name is in its own image**: a drawable's and a fragment's
  as text, a dictionary's entries as hashes. The hash of the name in
  lower case (a drawable's without its ending) is the hash a placement
  holds. That is the join, and it needs no table of contents. In the
  world archive nearly every placement finds exactly one model. An
  archetype may draw a model of another name (its `assetName`, kept
  where it differs from its name: a fragment two archetypes share); a
  placement whose name finds no model takes that one (337 placements of
  one archetype in the world archive, measured; `World::model`). Of the
  4,820 placements that still find none, 4,464 name drawables no
  scanned image states (inferred: images not read, not checked).
- **Interiors** (`interior.rs`). A directory of definitions may define
  interiors (a type of its own): a name, a box, and an array of
  references to entity records in the same directory, which stand in
  the interior's own space. An array member names the member that
  describes its elements (a struct in place or a pointer); a reference
  is the number of a block of the directory's block table (from 1, low
  20 bits) and an offset in it (the bits above). A map places an
  interior by an **instance**, a record that repeats the entity's
  members (position, turn, scales, the hash of what it places: the
  interior's name) and adds its own. **An instance's turn is applied as
  stored, not inverted**: so placed, the interiors' boxes fill the
  extents their maps state (150 of 151 turned cases to 5 cm; with the
  inverse 24). The interior's entities stand in it as a map's stand in
  the world, by the inverse of their stored turn (their models' boxes
  then meet the interior's box to half a metre in 230 of 249 cases,
  against 122). A point of such a model stands at `instance.position +
  R(instance turn) (entity placement of the point)`. An interior's
  entity is placed once per instance and marked with it; its record is
  the interior's, shared by every copy, so the editor does not change
  it.
- **An interior's optional sets of entities** (`CMloEntitySet`, an
  array `entitySets` of the definition: a name, rooms, and an array of
  references to entity records) are read; their entities are placed
  with the interior's and marked as of a set. They are the records an
  interior's own list leaves out (131,581 of them; none is left over).
  A set is something the title switches on or off (states of a room,
  some of them exclusive): an instance (`CMloInstanceDef`) names the sets
  it shows from the start (`defaultEntitySets`), and only those are drawn
  (the first set where it names none). The World panel lists the picked
  entity's interior's sets with a switch each (`World::show_sets`).
- **Scattered props** (`instanced.rs`). A map's `rage__fwInstancedMapData`
  holds a `PropInstanceList` of `rage__fwPropInstanceListDef` records, each
  an entity's members (`archetypeName`, `lodDist`, ...) and an
  `InstanceList` of `rage__fwPropInstanceListDef__InstanceData`: 64 bytes,
  a 3x4 matrix in the world's space (each 16-byte row a column of the
  turn and scale, the model's x, y or z axis in the world, then the
  position on that row's axis; read as rows of the turn, chain-link
  stand-ins scaled some 270 times across their zero thickness lay as
  strips 90 m long over the ground, the black bars and streaks of the
  test view, and every scattered prop was turned the mirror way), then
  `Tint` at +52 (a palette row in its
  top byte, or what reads as a colour). The instances lie in a block of
  the graphics segment, which the array's reference names
  (`schema::reference_in`). 692,336 lists in 96,707 maps of the world
  archive, 26.5 million instances in all archives, of 13,111 models only
  245 of which any map places as an entity: plants, rocks, litter. A pass
  keeps them beside the scan's index (`.props`, 30 bytes an instance: the
  position in steps across its list's box, the turn and scale as half
  floats, the tint's palette row and its colour with its share; about
  775 MB for the world archive), read from the mapped
  file as a region asks. Lists have levels of detail as entities do
  (`lodLevel`: 116,313 lists of level 0, 423,355 of level 1, the
  imposters, 63,654 of 2, 89,014 of 5): a finer list names its coarser one
  by `parentIndex`, but the coarser lists lie in another map's directory
  (the stand-ins'), so the index does not say which within one directory
  (read so, a tree's own list started at its own draw distance and its
  imposters at the eye: a flown forest showed white cards and no trees).
  A coarser list is known by the same box and number of instances as its
  finer one, and is drawn from where that ends (its `lodDist`) out to its
  own (`instanced::ranges`, set as the kept lists are opened), both
  times 0.64: what the title scales list distances and drawables' level
  distances by on the Series X profile (`scene::DISTANCE_SCALE`, measured
  in its culler's records on a running frame: a list of `lodDist` 150 is
  gone by 96 m). A region
  about a middle takes the finest levels within their `lodDist`, their
  instances within the radius; one by distance takes each instance in its
  list's range from the eye (as the title draws one: a list at a time, a
  flight's 3 km took every rock and plant of the lists about the eye and
  spent the cap before the trees), nearest list first, up to 250,000
  (`scene::Region::props`). The trees' imposter models (`<tree>_imposter`)
  are a stub, sixteen unit squares with 4x4 placeholder textures (drawn as
  they are, far trees showed as pale cards): the title renders an atlas of
  each tree at run time and draws a card turned to the eye over it. The
  window does the same (`gpu/imposter.rs`, *Tree imposters* below): an
  imposter's tree, named by the rest of its name, is loaded with it and
  drawn into an atlas, and the imposter's instances are cards culled by
  the tree's box. The window draws the props as a layer
  of their own, one instanced draw per model and part, in the category
  *Scattered props*, not picked or edited.
- **Water** (`water.rs`, `pso.rs`). The level's water is one plain
  `PSIN` payload of the world archive: serialised structures in sections
  (`PSIN` the blocks, `LSCH` the struct types and their members by the
  hashes of their names, then `LENM`, `LSNS`, `LGID`, `LRSC`, `CHKS`).
  Its root is a `WaterData` with an array `WaterQuads` of `WaterQuad`
  (44 bytes: `minX`, `minY`, `maxX`, `maxY` in whole metres, `a1` to `a4`
  per corner, `z` the surface's height, `Type`, `IsInvisible`,
  `HasLimitedDepth`, `NoStencil`). 2,629 quads: the sea at 0.3 m (1,771
  of them at 0 to 0.5 m, about 1,000 km² of type 0), lakes, rivers and
  pools up to 185 m, types 0 to 4. `World::water` holds them
  (`near`, `height_at`); finding the payload reads the archive's 6,982
  `PSIN` payloads once, and which one it was is kept in the cache folder.
- **Grass lists** (`rage__fwGrassInstanceListDef`, `grass.rs`,
  `scene/grass.rs`; the evaluator's feed 42): each states an archetype
  (a `veg_*` model of a `grass_batch*` material, placed nowhere else), a
  box, a range of scales (`+160`), a fade start and end (`+184`,
  `+188`) and its instances: an array member no name we know names
  (`+376`, its reference a block of the image counted from 1, its count
  at `+384`), 16 bytes each in the graphics segment: the position as
  three 16-bit steps across the box, the ground's normal as two bytes
  (the model's up tilted onto it), a tint colour (the grass program's
  recolour, below), a scale byte between the list's two (the height's only: the title
  keeps a word per model, 0 or all ones, that says whether x and y are
  scaled too; measured, the short-cut grass and the weed mix scale the
  height alone, the clover all three; which field of the files sets it
  is not found, so every list scales the height alone here, and the
  clover stands wider than the title's where its scale is under 1. The
  short-cut tuft is 12 by 22 cm and 19 cm tall, the median's scales 0.15
  to 0.28: a lawn about 5 cm tall at its whole footprint; scaled across
  too, it stood in tufts over bare ground), a turn number (one of
  72; 5° steps stand in for the title's table, not read). The title
  scatters nothing: 208,144 lists hold 222.6 million instances, and its
  grass cull runs one thread per stored instance. (We read before that
  the lists held none: the two named arrays, of keys and typed records,
  are empty in all but the few lists kilometres across.) The pass over
  the archive reads the lists from the directories' system segments and
  keeps them beside the index; a region reads the instances of the lists
  about the eye with their maps' images, and draws each as a scattered
  prop of its list's model out to its own distance: the list's two
  distances times 0.64 (`DISTANCE_SCALE`), and between them by a hash of
  where it stands and its number, so grass thins out by instance; it
  dithers out over 10 m past that (the band ours, the title's a straight
  10 m). About the median of the plaza at -747, 170, 70,000 instances.
  Not drawn: the wind's volumes, the trail map that flattens grass
  under feet and wheels, the ground's tint per 512 m cell (absent on the
  captured frame), the per-vertex weight of the tint (1 here).
- Left out: the directories
  whose root lists entities under a name (groups, within a few metres
  of their own origin): nothing found in the maps places them (their
  names occur in their own directories and in one unknown type of
  record in a few maps, an offset from some host at most, naming 12 of
  the 6,296 groups). **285 directories that describe entities do not
  load from the scan** (281 in the world archive, 4 in the shared
  minigame pack): their page map counts two system pages, and what
  follows the first page is no zlib stream but ciphered sections. With
  the owner's native table reader's workspace set
  (`VG_RPF9_WORKSPACE`, the folder `vicegripz rpf9 --workspace` takes),
  `vg-content/src/sealed.rs` matches each to the member of the native
  table it lies in, once (kept in the cache), and reads the member the
  reader decodes as the scan reads a directory. Measured: all 285 read;
  87,347 more placements (85,174 of them interiors' entities), 187 more
  interiors (1,358), placed by 250 more instances (2,242 of 2,590), and
  72,797 more archetypes defined. 348 instances still place nothing:
  their interiors are defined in no archive the reader opens (each has
  a member of its own name, a small data resource that defines no
  interior). What a sealed directory holds cannot be edited in place.
- **Names from the native tables.** With the workspace set, the names
  pass also reads the 1,338 members no payload of the scan starts in
  (the story scripts, data in the title's binary form, the XML of
  `common.rpf`) and keeps their names (`Source::Member`, once): 124,718
  more, six more scenario types named. Given the dictionary as extra
  names (`Reader::open_with`), the reader names about 398,000 members by
  their 64-bit name hashes (99% of the drawables and fragments, a fifth
  of the drawable dictionaries; few maps and texture databases, whose
  names the dictionary lacks); the names it gives are the dictionary's,
  so they name no more archetypes.
- **Scenario info files.** The members it so names include the files
  that define the scenario types, one per kind (`data/scenario/info/`
  `sit`, `lean`, `stand`, `carry`, `animals_bird`, ... in `data.rpf` and
  the story pack): PSIN payloads whose definitions (a struct of 384 bytes
  with a `Name` at +8 and `Models` at +12) name the types by hash.
  `vg-content/src/scenario_info.rs` reads them once (kept with the names,
  after the rest of the file) and a type whose own name says nothing is
  grouped by the name of the file that defines it (`activity.rs`, the same
  keyword rules; a file whose name tells the activity first). A type a
  file does not define but names in its bytes (the mammals' definitions
  are smaller; `code` lists the types the game's code places) counts as of
  that file after those that define it. Measured: 1,277 of the 1,638
  types of the world's points are defined there (54% of the points), and
  1,599 are defined or named (99.7%); 99.7% of the points have a group
  (from 28%), 21.4% of them Other (files whose names tell no activity:
  `code`, `levdes`, `shared`).
- **The objects at scenario points.** A definition may also list props
  the title places at each of its points: an array (a member whose name
  is not known, `scenario_info::PROPS`) of 112-byte records with the model's name hash at +4 (the
  key at +0 where that is 0), an `Offset` (metres, in the point's frame)
  and a `Rotation` (degrees). `scenario_info::props` reads them with the
  definitions (kept with the names, after the files, read once more for a
  dictionary kept before them; a `.scenario-props` mark says so). Measured:
  883 records of 851 types; 3,772 of the world's points place 4,136
  props, 3,381 of whose models are found (the pickups and collectible
  cards, litter, magazines, cans, hoses, things carried). The region view
  draws them at their points (`scene::add_point_props`) as the points
  themselves, in place of their markers: the point's category, hours and
  picking. The pose is inferred from the values, not read in the code:
  the offset turned by the point's heading, then the prop turned by the
  heading and its rotation (z, y, x). The gym gear is not among them: it
  is placed by the interiors, 342 of 559 of their gym entities in
  optional sets the instances do not name as shown (the title turns them
  on by script). The Interior section lists the entered interior's sets,
  each told by its most used models (their names are hashes no payload
  names), to switch by hand; *Every optional set* shows them all, which
  stacks the states one room has (a garage's gym, workshop and junk at
  once).
- **One world from all archives.** A pack archive's maps mostly place
  models of the world archive, so `world`, `render-region` and the
  window take the dump's folder: every scanned archive's index is read
  or built, and the placements of each are joined to the models of all
  (each record keeps which archive it is of).
- **Positions are the world's own.** An entity's parent link is not a
  frame it stands in: it names its coarser stand-in (below). Things
  seen floating in the first region pictures were props on the roof of
  a building whose own placement lay outside the radius; a region now
  takes every placement whose model reaches into the radius.
- **Levels of detail.** An entity of the finest level has a parent of
  the next coarser level in a parent map, that one again, up to a few
  hundred coarsest pieces; a coarser entity says how many children
  stand in for it and inside which distance (its child distance). An
  entity's draw distance is its own where it states one, else its
  model's default from the archetype definitions (types of their own in
  directories; kept in the index), else the middle one its level's
  entities state. **The rule: an entity is drawn from its child
  distance (nothing, without children) out to its draw distance.** An
  entity whose stand-in is found (`lod.rs`: the coarser entity of its
  `parentIndex` in one of the maps its map's `CMapData` lists at +88, a
  list of names; not the map `parent` names, which 2,057 of 24,900 maps
  set) is drawn instead while the eye is within the stand-in's child
  distance of the stand-in, and gives way to its own finer pieces inside
  its own child distance: the two are never drawn together and leave no
  gap. Measured about the south beach (400 m, 25 eyes): stand-ins are
  found for 45.2% of the 1.29 million entities that state one; linked
  pairs drawn together 2,602 before, 0 after; pieces with nothing of
  their chain drawn 3,608 before, 1,511 after. The rest name maps no
  archive holds or numbers past the maps found; finding them by place
  disagrees with the maps' links in a third of the cases.
  `render-region --lod` and the window's switch choose by the distance
  from the eye, so a view from far away draws the coarse pieces only.
- `vicegripz world` makes one pass over an archive's payloads (system
  pages only) and keeps placements and models beside the scan's index;
  the pass can stop and go on. Placements are looked up by a grid of
  cells, models by hash.
- The placing is checked against the files' own numbers: a map states
  the box its entities fill, and the boxes of the entities' models,
  placed with the inverse of the stored turn, meet it far more often and
  far more closely than with the turn as stored (`world
  --check-extents`).

## The region view

`scene.rs` gathers the placements within a radius of a point, nearest
first, with their models. Two things draw them:

- **The command line** (`render-region`) in software (`raster.rs`):
  triangles with a depth buffer, lit by the normals, textured, a texel
  that is nearly clear being a hole. It is the check of what the window
  draws, and needs no display.
- **The window** on the GPU, through wgpu (Vulkan where there is one)
  and the toolkit's paint callbacks (`gui/gpu.rs`, the programs in WGSL
  in `gui/gpu/`): each 3D view is drawn into targets of its own, a
  colour target of half floats with four samples a pixel and a 32-bit
  float depth buffer whose depth is reversed (1 at the near plane, 0 at
  the far: the precision of floats near 0 then falls where the distance
  is, so the road over the ground and a sign on a wall no longer fight
  without a logarithmic depth), resolved and laid over the backdrop the
  window painted. The adapter that draws is written to the error stream
  when the window opens (`wgpu: <name> (Vulkan, DiscreteGpu)`). A vertex
  and an index buffer per model, drawn once per
  placement in view (instanced), placements culled by their model's box
  against the camera's planes, mipmapped textures (*Textures in the 3D
  views* below). Models are loaded on
  three threads, nearest first, up to a budget of triangles (set in the
  window) and of bytes (1 GiB of meshes; textures a quarter of the
  video memory, 512 MiB to 4 GiB, from `nvidia-smi` or amdgpu's memory
  files as wgpu does not tell it, `VG_VIDEO_MIB` to set it; read as
  pixels at 256 texels a side at most, at half that once half is spent
  and a quarter past the budget, none past the budget and a half, so
  the nearest models, loaded first, always get theirs; as stored with
  room for 1,024 texels a side, a quarter of that once half is spent
  and the base alone past the budget). When a region is chosen the
  models no longer drawn go, the farthest first, while meshes take
  more than half theirs or textures more than half theirs (a texture
  goes with the last model using it); what
  is loaded goes to the GPU a bounded amount per frame and the copies
  are dropped. The camera orbits a point or flies; wireframe and
  textures are switches.
  A model has the same key in every region (its archive, image and
  place), so a region chosen again keeps what is on the GPU. With
  levels of detail by distance and **Follow the eye**, what is drawn
  is chosen again once the eye has moved a tenth of the radius: a
  placement drawn before stays drawn until it is a tenth past either
  end of its range (no flipping on a border), the new models are
  loaded, and of the models no longer drawn the farthest are dropped
  (with the textures no model left uses) while the GPU holds more than
  half of what it may.

**Finding one's way.** The region's models are listed by the names
their own images state (read while the window runs, never kept; a
dictionary's entry without one shows its hash), with a filter, how
many placements each has in the region and in the whole world, and a
click flies to the next of its placements and picks it. A place is
typed as `x, y[, z]`; bookmarks (where the view looks, and the radius)
are kept in the user's configuration folder
(`vicegripz/bookmarks.txt` under `$XDG_CONFIG_HOME` or `~/.config`;
on Windows `%APPDATA%`).

**Terrain materials**: a terrain material has some sixteen textures:
three or four tiling colour layers (sRGB), a normal map to each,
packed maps of other properties, one map that covers the tile once and
reads as the layers' weights, a one-channel mask, the tile's own normal
map, and last a colour map of the whole tile, smaller than the layers.
**A terrain mesh's first set of texture coordinates stays within its
tile (0 to 1; a model covers a part of it), the second repeats over
hundreds of units**: the tile-wide maps are read with the first, the
layers with the second (`materials` prints where a material's meshes'
two sets lie). Such a part, whose material has four or more sRGB
textures the last of which is smaller than the first, is drawn with
that last one, the tile's colour, by the first coordinates (software
and GPU alike): slopes, paths and rock come out in their colours at
the tile's detail, where the first layer stretched over the tile was
drawn before. **The blend itself is not read**: which weights channel
weighs which layer is in the title's shaders (the programs named after
a material shader in the shader archive are its ray-hit resolve and
vertex programs; which pixel program draws a terrain is not in its
name), and a fit of the layers' mean colours, blended by each
candidate map and channel order, to the tile's colour map explained
none of it. Where the colour map is near white over the part of the
tile a mesh covers (a road painted into the tile) it tints nothing,
and such a part is drawn with its first colour layer as before. The
pixel program the running title uses for most terrain in a measured
scene (named in a GPU-time report of the running title, with the terrain
vertex program) samples three textures at one set of coordinates, the
coordinates first moved by a lookup that reads as a virtual texture's
indirection: the layers are blended somewhere else, ahead of drawing,
and that program does not tell how.

What a picture of a region shows and lacks: buildings, roads, bridges,
terrain and the insides of buildings stand where they belong, textured;
terrain at its tile's colour, not blended from its layers. Only the
finest level of detail is drawn (the coarser are a switch), so beyond
the radius there is nothing. `render-region --cut z` draws nothing
above a height: a cut through buildings that shows their rooms. Vertex colours,
decals' blending, glass, water, lights and the sky are not drawn.

## Textures in the 3D views

Where the device takes block-compressed textures (wgpu's
`TEXTURE_COMPRESSION_BC`, asked for when the window opens), a texture
of BC1, BC2, BC3 or BC7 (plain or sRGB), unsigned BC5 or RGBA8 whose
mip 0 is whole blocks goes to the GPU as stored (`gui/view_textures.rs`,
`gui/gpu/upload.rs`): the GPU decodes the blocks when it samples, and
the title's own mips are drawn. The rest (BC4, which the pixel path
shows as grey and the GPU as red; signed BC4 and BC5 and BC6H, which
the pixel path moves into 0..1; cubes, arrays, volumes) are read as
pixels as before, their smaller mips made on the GPU.
`VG_TEXTURES=rgba` reads every texture as pixels (to compare).

**Streaming.** A view reads a texture's base (its smallest mips: one
part of the database) at first, and makes the texture with room for
its whole chain from the largest mip it allows: 1,024 texels a side in
the region view, 2,048 in the Models views; a quarter of that once the
view's textures take half its budget (the region's above, 1 GiB in
the Models views), the base alone past the budget. The texture is
viewed from its largest mip written, so a mip not there yet is never
sampled. Every 8 frames (and at once when a texture arrives or grows)
the instances drawn say how many pixels across each model is
(its sphere's size seen from its nearest point: a ground piece tens of
metres across is near where the eye stands at its edge, however far
its middle); a texture whose models want a
larger mip (two texels a pixel) than it has is asked for the mips
between, the most wanted first, at most 48 requests on the way
(`gui/gpu/stream.rs`). Room is not fixed for good: a texture drawn
larger than its room is made again with more (up to the view's
largest, the most wanted first, while the budget allows), and past
half the budget one drawn at a quarter of its room or less is made
again with less (a level to spare), its mips copied across on the GPU,
at most 32 a pass; so the ground under the eye reaches its full
1,024 texels a side whichever order the region's textures came in (it
stayed at 256 when they came after half the budget was spent). The view's streamer reads them on three threads
of its own, each streamed mip one part of the database, and hands them
back (`gui/streamer.rs`); they are written into the texture and its
views moved up. What is decided on the GPU's side depends only on
sizes on the screen and the budget. The loaders read a model's
textures four side by side. The payload view's preview has no
streamer and reads every mip up to 512 texels at once.

Measured with the window's self-test at 2560x1440 (the picture taken
once everything settled, larger mips included), against the pixel path
before: the region about a test point, radius 150, settles in 24 to 26 s
instead of 101 to 104 s, with 5,557 textures taking 402 MiB on the GPU
instead of 4,730 taking 512 MiB (the budget, spent before all were
read: the rest were drawn untextured, white). Character fr1 takes 8.8
MiB of textures on the GPU instead of 29.7, the first vehicle 12.7
instead of 45.4; there the time to settle is mostly reading the
assemblies and did not change beyond its spread. The pictures: the
assembled models' match the pixel path's (a mean difference under 0.1
of 255); in the region the ground and roads are sharper (mips of up to
1,024 texels near the eye instead of 256), and wire fences and
railings draw the title's own mips instead of the coverage mips made
here, with no change seen in these pictures. The region also loads a
few other models first (the triangle budget is spent in another order
when textures read faster): 962 models instead of 959.

## What a world viewer can show without the table of contents

| | Without the table | Needs more |
|---|---|---|
| Textures | every one, every mip, by id | names |
| Audio | every stream, by id, interleaved multichannel music included | names |
| Shaders | every record with its name | — |
| Models | nearly every one, with normals, texture coordinates, materials and their layers, grime and occlusion, its skeleton, its own name and a category | the materials' values (tints, coordinate sets); skinning |
| The world | placements of all archives joined to models, interiors placed by their instances with their entity sets; doors, ladders, time archetypes and scenario points with their hours and activity groups where named; player interactables with their evidence; the whole map flown, flat or textured, with levels of detail by the files' distances; exported as glTF | entity groups (nothing places them); terrain blending; names of most scenario types |

## Rooms and portals of interiors

An interior's definition (`CMloArchetypeDef`) also has its **rooms**
(`CMloRoomDef`: a name, a box, a timecycle modifier and a second one
with a blend, flags, a floor, a portal count, and `attachedObjects`: the
places in its `entities` array of the entities that stand in the room)
and its **portals** (`CMloPortalDef`: the two rooms joined, flags, an
opacity, a mirror priority, an audio occlusion and four `corners`). The
members are found by the names the title's predecessors give them; an
optional set says each of its entities' rooms in `locations`. The first
room is the outside: a portal to it opens onto the world.
`vg-content/src/rooms.rs` reads them; each entity of an interior keeps
its room (`Placement::room`, bytes 74 and 75 of its record), and the
world keeps every placed interior's rooms and portals by its name
(`World::layout`, `World::room_at`: the instance, room, flags and
timecycle modifier at a point of the world).

Measured: 1,358 interiors, 5,322 rooms (1,358 of them the outside),
12,280 portals (8,779 to the outside); 2,122,165 of the 2,132,521
entities placed through interiors stand in a room other than the
outside. Of the flags, 0x20 is set on 3,963 of the 3,964 inner rooms and
on no outside (each outside has 0x100 alone): it reads as the inside
bit; the bits the predecessors use for lights (0x4, 0x8) are on 5 and 10
rooms only. Placements count as indoors (`Placement::indoors`, the
lighting's switch) where they stand in a room other than the outside of
a placed interior.

**Entering an interior** (the inspector's *Interior* section, or the
self-test's `enter`, `goin`): the interior picked, the one the eye
stands in, or the nearest within 80 m. Its rooms are listed with their
entities, timecycle modifiers and whether they are seen; each can be
hidden. With *Through portals* on, only the rooms seen from the eye's
room are drawn: a room is seen through a portal of a room seen whose
quad, on the screen, falls in the part of the screen that room is seen
through (a quad partly behind the eye counts as filling it); the world
about the interior is drawn only where a portal to the outside is
seen. Self-test steps: `room:hide:<n>`, `room:show:<n>`,
`room:only:<n>`, `portals:on|off`, `leave`.

## What marks a placement: extensions, hours, scenario points

`vicegripz types <dump dir>` lists the types the page directories
of the scanned archives describe, with how many directories describe
each and how many records their blocks hold, named where one of the
public engine names it asks for matches the hash (`--all` lists the
unnamed too; `--dump <hash>` prints the first records of a type member
by member, more with `VG_DUMP=<n>`). It prints to the terminal only.
What it found in `levels.rpf` and what is built on it (`marks.rs`):

- **Extensions.** An entity's and an archetype's `extensions` is an
  array of references; the type each leads to says what it is:
  `CExtensionDefDoor` (18,537 records), `CExtensionDefLadder` (8,628),
  `CExtensionDefLightEffect`, `...ParticleEffect`, `...ExplosionEffect`,
  `...AudioEmitter`, `...WindDisturbance`, and one type that holds
  scenario points in its entity's space (an `offsetPosition` and a list
  of points). A placement is marked by its own record's extensions and
  its archetype's.
- **Time archetypes.** `CTimeArchetypeDef` has `timeFlags`; its low 24
  bits are the hours the archetype exists at (bit n for the hour from n
  to n + 1: bits 7 to 20 set read as 07 to 21). 25 records, placed 113
  times.
- **Scenario points** (places where characters do things). A struct
  with the members `ScenarioType`, `ModelSet`, `Components` and one of
  four floats (the place and a heading) is a point. A
  `CScenarioPointRegion` lists points in a list (a member type of 16
  bytes: a 32-bit count and capacity, then a reference); a map has an
  array of them. A point's `Components` are references to structs of
  several types; one has a list `TimeWindow` of `TimeStart` and
  `TimeEnd` bytes, the hours it is used (07 to 19, 08 to 20, ...).
  381,075 points stand in the world, 88,026 of them with time windows.
  The points held by an extension stand in their entity's space; they
  mark the entity and are not placed.
- Not found among the plain directories: a type of pickups. Which
  scenario type a hash names is known for the few the plain payloads
  name (*Names*).

The world index keeps per placement the marks of its extensions, per
archetype its kind, hours and marks, and the points.

## Flying the whole map

**Fly the whole map** (World view, or `--smoke flymap`) starts a flight
from the middle picked on the map, 150 m above the ground there:

- the camera flies (W A S D, Q and E down and up, Shift four times as
  fast, a drag to look; the wheel or + and - set the speed, also typed
  in the side panel); **Teleport to** `x, y[, z]` moves the eye (its
  height above the ground there if not given);
- levels of detail by the files' distances, the eye followed: what is
  drawn is chosen again every 75 m, out to 3 km (the radius 750 times
  four), the coarse stand-ins far off, models no longer drawn dropped
  while the GPU holds more than half of its 1 GiB;
- **flat colours** (also a switch in the side panel, and off in the
  region view): no textures are read, a model is its points alone (12
  bytes a point, no normals or texture coordinates), each placement
  has its category's colour, lit by its face's own normal (from the
  screen-space slopes of its points) and a fixed sun. A full view of
  the city holds a few hundred MiB on the GPU;
- **the side panel**: per category a switch, its colour, how many are
  in view, and **next** to fly to the nearest one in the world and pick
  it (then the next); **Only what exists at** an hour hides the time
  archetypes and scenario points that do not exist then.

A placement takes the first category that applies (`category.rs`):

| Category | From |
|---|---|
| Scenario points | the points of maps and regions, drawn as markers 1.6 m high, within 600 m |
| Doors, Ladders | `CExtensionDefDoor`, `CExtensionDefLadder` on the entity or its archetype |
| Machines and counters, Safes/lockers/storage, Toilets/showers/sinks, Seats and beds, Doors/gates/lifts (no door extension), Bikes/workbenches/tools, Other usable (data) | player interactables (*Player interactables* below), once the names are gathered |
| Time-gated objects | a time archetype whose hours are not all 24 |
| Objects with scenario points | an extension that holds points in the entity's space (seats, counters) |
| Interior entity sets | listed by a `CMloEntitySet` |
| Interiors | placed through an interior's instance |
| LOD stand-ins | a level of detail coarser than the finest |
| Terrain | its meshes' first texture coordinates stay in the tile, the second repeat; known once the model is loaded |
| Breakable or movable | its model's image is a fragment |
| Light fittings | `CExtensionDefLightEffect` |
| Buildings and structures, Props | a static model 30 m across or more, or less |

Picking shows the category, the archetype's hash (and the name its
model's image states, or the dictionary's), its kind, the hours it
exists, and the record; an interactable why it counts and how firm
that is; a point what *Scenario points by activity* says.

The self-test's steps for this (`--smoke`, after `--world x,y,0` for a
flight that starts at once): `flymap`, `forward:<m>`, `up:<m>`,
`turn:<degrees>`, `tilt:<degrees>`, `teleport:x:y[:z]`,
`hide:<category>`, `show:<category>`, `only:<category>`, `hour:<h>`,
`sun:<azimuth>:<elevation>` (the sun set by hand about the view: 0
behind the eye, 180 facing it),
`next:<category>`, `pickpoint`, `flat`, `textured`, `waitnames` (until
the names are there), `nextgroup:<group>`, `hidegroup:<group>`,
`onlygroup:<group>`, `onlytype` (the picked point's type),
`rays` and `norays` (the ray-traced sun shadows on or off),
`hidename:<text>` and `showname:<text>` (the placements of models
whose names hold the text hidden or shown again),
`waitrays` (until every model's structure is built and placed; then
prints what they hold), `wait:<seconds>` (frames go on drawing, for
timings), `pickat:<x>:<y>` (the placements whose boxes the ray through
that share of the view passes, the smallest first, each with its parts
as the GPU draws them); the
categories by the short names point, door, ladder, machine, storage,
washing, seat, opening, ride, usable, timed, activity, set, interior,
standin, terrain, dynamic, light, structure, prop, scattered; the groups by idle,
sit, lean, sleep, consume, phone, work, shop, music, exercise, guard,
vehicle, animal, other, unnamed. For example
`vicegripz gui <dir> --open <dir>/levels.rpf --world <x>,<y>,0
--smoke flymap,next:timed,hour:3 --screenshot <png>`.

The self-test opens a window; to keep it off a desktop it can run in a
headless nested compositor, e.g. `kwin_wayland --virtual --no-lockscreen
--socket vg-test --exit-with-session <script>` with the viewer run by the
script with `WAYLAND_DISPLAY=vg-test` and `DISPLAY` unset. Without
`--no-lockscreen` the nested session locks while the desktop is locked, its
windows are hidden and the viewer never draws a frame.

**Keeping a flight fluid.** Choosing what is drawn over the 3.7 million
placements (the region about the eye, each placement's category, the
points as markers) takes about 750 ms; it ran on the window's thread
each time the eye had moved 75 m, a stop of most of a second every
1.2 s at 60 m/s. While the eye moves it is now planned on a thread of
its own (`gui/world/choose.rs`: a snapshot of what it needs, the old set
drawn until the new one is there); a jump, a teleport or a region
asked for is chosen at once. Uploads to the GPU stop for the frame
after 3 ms as well as after 24 MiB. The status bar shows the last
frames' times, and `VG_FRAMES=<file>` writes every frame's time and its
parts (window work, choosing, uploads, drawing, taking what the
loaders sent) with the worst ones when the window closes. The
self-test's `cruise:<m/s>:<seconds>` flies level and ahead by each
frame's time, its frames the ones the log measures. Measured (headless
compositor at 60 Hz, a 40 s flight north at 60 m/s): flat, before p50
16.7 / p95 17.3 / p99 735 / max 999 ms with 37 frames over 20 ms, after
p50 16.7 / p95 17.0 / p99 17.1 / max 18.3 ms with none; textured, after
p50 16.7 / p99 17.3 / max 26.6 ms, 6 frames of 2,396 over 20 ms (their
measured work on the window's thread is under 4 ms; the time goes to
the GPU, around new textures). Not done: keeping a coarse stand-in until
its finer models are loaded, and loading ahead of the movement.

On Wayland, egui-wgpu asked the compositor for a frame callback before
every present, and winit holds the next redraw until it comes, so each
frame cost its own work plus a wait for the compositor's next cycle.
The viewer now uses a copy of egui-wgpu where that wait is a setting
(`third_party/egui-wgpu/PATCHES.md`, which says how to carry the change
to a new egui), and waits only while its window lacks focus: a
minimised window has lost focus and gets no callbacks, so it draws
nothing until it is shown, and a window shown without focus draws at
egui's old pace. `VG_COMPOSITOR_WAIT=1` waits with focus too. Measured
on the noon city drive (`cruise:0:15`, 16 cars, KWin at 144 Hz): with
the wait p50 13.8 / p95 19.4 / max 73 ms, 50 of 1,090 frames over
20 ms, the window thread's CPU 6.96 ms a frame; without it p50 6.94 /
p95 7.42 / max 18.7 ms, none of 2,160 over 20 ms, 4.13 ms of CPU. The
GPU's passes are the same (5.2 ms). With no wait at all, a minimised
window kept drawing at about 29 frames a second; waiting on one present
in eight stopped it, but held one frame in about nine for 25 ms.

The window thread's work for a still view of a full city region (the
median at -747,190; 1600x900, `cruise:0:15`, 13:00 clear; about 7,500
draws a frame) was 21 ms of CPU a frame against 5.5 ms of the GPU's,
and most of it was work done again every frame though nothing had
changed (`perf` on the window thread, and the phase times of
`VG_FRAMES`). Two parts, fixed:
- wgpu tracks every resource of a bind group each time one is set, and
  a material's group held 27, set on 95 % of draws. Materials are bound
  now as 6SW binds its world (`gpu/materials.rs`): group 1 is the
  frame's texture table, one binding array of every texture the drawn
  materials sample (4,096 places, fewer where the device has less room;
  place 0 a white stand-in), the detail atlas and one array of their
  cube maps (256); group 3 is one uniform buffer of material records
  (the layer values, the 24 places of the maps and the two cubes', 400
  bytes), reached at the draw's dynamic offset, so switching materials
  sets one offset. The programs read a map's place from the record by
  its name (`MapSlots` in `scene.wgsl`), never from a function's
  argument: naga takes every argument as varying, and indexing a
  binding array with a varying value needs non-uniform indexing, which
  not every device has. A record is written once, when its material is
  first drawn; the table's group is made again only when a place is
  given or given up. Where the drawn materials need more places than
  the table has, the places of the textures the last frame did not
  draw are given up and the records written short of a place written
  again (starting the table again instead rewrote every record and
  remade the table every frame on this view: 4.7 ms). The depth and
  shadow passes' draws are sorted by material (their result does not
  hang on the order; the opaque pass's does, coplanar parts drawn last
  winning, so it keeps its order). eframe's own part of the frame
  (where wgpu turns the passes into Vulkan's) went from 11.5 to 7.6 ms
  with the cut groups this replaced; the table is as fast (2026-12-13,
  this view: frame p50 13.9 ms both, the window thread's CPU 6.95
  against 7.11 ms, the GPU 5.10 against 5.17 ms). A device without
  binding arrays of textures (GL) cannot make the scene program.
- each part's material (its 23 textures looked up, a key of some 450
  bytes hashed) was worked out in every pass every frame; it is kept
  now until the models, textures or imposter atlases on the GPU change
  (`gpu/counted.rs` counts their changes) or the view's switches do.
  Planning the draws and the cascades' draws went from 3.3 to 0.7 ms.
The scattered props' size test compares squares (no square roots for
the 100,000 of them each frame). After: 14.0 ms of CPU a frame (p50;
three runs 13.8 to 16.0 with the machine's other load), frames p50
20.8 against 28.0 ms. What is left: the opaque and blended passes'
whole material groups (about 2,700 switches, the bulk of eframe's 7.6
ms; textures as one array indexed per draw would end them), and the
culling of every placement of the region each frame (3 ms: a grid of
cells, or keeping what is in view while the eye stands still).

Measured flying over the city: the window's resident memory stays at
about 1 to 1.4 GB (the index of 3.7 million placements, 1.3 million
archetype records and the points; the meshes go to the GPU and the
copies are dropped).


**Streaming ahead.** While the eye moves, what is drawn is chosen again
every tenth of the radius. The eye's speed is followed (smoothed over a
few frames), and with each choice the models a region about where the
eye will be in 1.5 s draws, and the region about it now does not, are
loaded after the region's own (`scene::ahead`), nearest that place's
surface first (a placement's distance less its model's reach, so a
large building comes before a small prop beside it), and kept on the
GPU as what is drawn is. The models load on the machine's threads less
two (three to six); what the plan before drew stays drawn while the new
plan's models load. Textures are still decoded by those threads as a
model first names them (no texture residency of their own here). The
loading threads, the texture streamer's and the capture's writer run
at a lower priority (nice 10, inherited by the decoding and unpacking
threads they start): at the start of a fast flight their fan-out (six
loaders, up to four decoders each, up to eight unpackers each) took
every core, and the window's frames, 8 ms of work, took 20 to 30 ms.

**The ground first.** Holes in a flight were mostly ground tiles not
loaded yet. A model shaped like ground (`scene::looks_like_ground`: at
least 30 m across both ways and no taller than a third of its width; a
terrain tile, a stand-in of many) is ordered as if at 0.3 of its
surface's distance, before props at a like distance, and the ground
the eye reaches in 3.5 s (the rest: 1.5 s) is loaded ahead too. Under
everything lies an underlay (`scene::add_underlay`): the 64 nearest
stand-ins of level of detail 3 shaped like ground within two radii,
loaded first and drawn 0.6 m lower, so the ground drawn at its own
level covers it where both are and it fills in where nothing finer is
loaded yet. (Within 3 km of the city's middle about 400 stand-ins of
level 3 are shaped like ground, 2,800 of level 2, 140 of level 4.)

**Measuring holes.** `VG_CAPTURE=<folder>` keeps every
`VG_CAPTURE_EVERY`-th frame of a run as a small grey picture (and some
as PNGs). For comparing two runs along one path: `VG_CRUISE_STEP=<s>`
moves the steady flight (`cruise:<m/s>:<seconds>`, whose speed the
panel's Speed then shows) a fixed time a frame, `VG_CAPTURE_BY_STEP`
names the pictures by the flight's steps, and `VG_CRUISE_WAIT` holds
the flight at each step until the region is wholly loaded: a reference
with nothing missing. Holes are then the pixels in the background's
colour in a run that are geometry in the reference (the sea is drawn,
so a reference is taken again by a build that draws it). `VG_NO_AHEAD` turns the
streaming ahead off (three loading threads), to measure against. The pictures
are shrunk and written on a thread of their own: written on the
window's thread, the PNG kept every thirtieth frame cost 130 to 150 ms
and was the whole of a flight's slowest hundredth of frames (p99 about
150 ms with the capture, 17 ms without it). The picture's read-back (the mapped
copy turned into pixels) ran on whatever thread polled the device,
mostly the window's, and made capture frames miss their turn (in one
30 m/s flight 332 of 505 slow frames fell on capture frames); while a
capture runs a poller thread polls the device every millisecond, so
the read-back lands there and slow frames no longer line up with the
capture's.
## The look of the window

One theme module (`gui/theme.rs`) sets egui's style: a deep purple
ground, panels a shade lighter with pink hairlines, ghost buttons (a
faint fill and a hairline; under the pointer the accent's border and a
pink wash; held, a stronger wash), and a pink-orange-gold gradient,
painted as a mesh with coloured vertices, for what is chosen and for the
main actions. On it a kit of parts (`gui/kit.rs`) that every view uses,
on an 8 point grid:

- **The app bar** across the top: the mark (a gradient tile and the
  name, letter by letter in the gradient), the open file (an *i* button
  shows an archive's header and table of contents), the views as one
  segmented choice in the middle (*Payloads* or *Textures*, *Shaders*,
  *World*, *Models*; greyed where the file has none), and at the right
  the theme (**Sunset**, the default, **Neon Night**, **Ocean Dusk**;
  remembered, `--theme` overrides it), **Settings** (the export folder,
  studio shading, the frame times) and **Help** (the keys).
- **Toolbars**: rounded strips of controls of one height (24 points),
  grouped with thin dividers: segmented choices for modes (Map | Region
  | Fly, Orbit | Fly, Textured | Plain | Flat | Wire, RGB | R | G | B |
  A, Models | Assembled, Vehicles | Weapons | Characters, High | Low,
  Relaxed | Bind pose), toggles that stay lit (Box, Bones, Turntable,
  Minimap, Compass, LOD by distance, ...), buttons with a glyph and a
  label, fields with placeholders, sliders and number fields with their
  values. Every button with a glyph alone has a tooltip; the main
  actions (*Load region*, *Fly the whole map*, *Build the world
  index*, a scan) are the only gradient buttons.
- **Inspectors**: the side panels are collapsible sections (a chevron,
  the title in small spaced capitals, a count at the right). What is
  picked is a property grid, names muted at the left and values at the
  right, places and ids in a fixed-width face. The categories are rows
  of an eye, a swatch, the name, the count in view at the right and an
  arrow that flies to the next one.
- **Lists** (models, textures, payloads, shader records, the regions'
  models) have a header that stays put while the rows scroll, a click
  on a column's title sorting by it where it sorts, rows 22 points high
  with faint stripes, numbers right-aligned in a fixed-width face, and
  the chosen row lit with an accent bar.
- **The status bar**: a pill (Ready or Working, a glowing dot), a
  short line whose whole text is its tooltip, and the median frame time
  at the right (the whole readout in its tooltip).
- **What floats over a view** (the map's buttons and readouts, the
  scale, the compass, the minimap's frame) are glassy cards: a soft
  shadow, the panel's colour let through, a sheen at the top and the
  theme's border.

Fonts are read from the system at run time, never shipped: Noto Sans
(regular, medium for tabs, bold for buttons, black italic for titles),
DejaVu Sans Mono for fixed-width text, DejaVu Sans and Noto Sans
Symbols (1 and 2) behind them for the glyphs; a face that is not
installed falls back to egui's own.

**Backdrops.** Every 3D view has one, chosen in its toolbar: **Dusk**
(the default: the theme's dusk from high up to the horizon, where the
view's tilt puts it), **Sky** (a clear day tinted by the theme),
**Studio dark** and **Studio light** (a vertical sweep). *Studio* in the
same toolbar is the families' shading (*Shading by families*); off, the
plain path.

**Folding.** The dump's files at the left are folded by default into a
narrow strip (the open file's name runs up it) while a file is open,
and unfolded while none is, so there is something to pick; the chevron
or **Ctrl+B** folds or unfolds them, and that choice is remembered in
the window's state. The inspector of the view shown (the region's, the
Models view's) folds the same way with **Ctrl+Shift+B**, for the
session. Unfolded, the panels keep their size within a range and can be
resized.

## The Models view

**Models** (the fourth view of an archive) lists every model of the
folder's scanned archives, not only the world archive's: the people
and animals of `packs.rpf` and `core_restofworld.rpf`, the weapons and
effects of `data.rpf`, the vehicles, props and buildings of
`levels.rpf`, the minigame and story packs. The list is the world
index's (each model's hash, kind, archive and box), shown at once; a
pass over the models' system segments (three threads, no buffer
unpacked, about a minute cold and seconds once the archives are in the
system's cache) fills in each one's stated name, levels of detail,
image size and, once every model is read, its category. Triangles need
the buffers and are read for the rows that come into view, as texture
thumbnails are. Names are read while the window runs and never kept.

- **The list**: name (or hash where the image states none: a
  dictionary's entries often), archive, kind (drawable, fragment,
  dictionary entry), category with its colour, triangles of the finest
  level, levels of detail, size across in metres, bytes of the image; a
  filter by name or hash, by kind and by category (with counts and
  colours); sorted by name, archive, kind, category, size or bytes. A
  button scans the archives of the folder that are not scanned yet and
  opens the world again with them (in the dump surveyed every archive is
  scanned, so it says so).
- **The pane**: the model alone, framed by its box, under a toolbar:
  orbit or fly (W A S D); textured, plain, flat colours (one per
  material) or wireframe; studio shading; the backdrop; the level of
  detail (high, medium, low, very low, where it has them); for a
  dictionary one part or all (a fragment is its one drawable); the box
  with its size, the skeleton as lines where it has one, a turntable,
  and framing. At the right an **inspector**: the model's facts as a
  property grid (kind, archive, payload, category, parts, triangles,
  placements, size and corners, materials, skeleton, image), **Show in
  world** (its placement nearest the middle of the World view's map,
  picked, in a region about it), export as `.glb` or `.obj` (the part
  or parts and level shown) into the remembered folder, which may not
  lie in the repository, and each material with an eye, its shader's
  name (from the shader archive) and its textures by parameter name, id
  and size, a click opening the texture in the texture view.

**Categories** (`catalogue.rs`), from data the plain payloads give and
no list of names. The texture databases lie in folders named for what
they hold (`data/ttdb/peds`, `vehicles`, `weapons`, `props`, `maps`,
`interiors`, `terrain`, `vfx`, and the packs' own); a model's textures
vote for their folders. A texture more than 0.5% of all models use is a
stand-in shared everywhere and does not vote: two ids of the weapons
database turn up in 6,229 and 4,109 of a sample of world models, a flat
normal and a white of 4 by 4 texels. Counted over the dump surveyed
(`vicegripz catalogue <dir>`):

| Category | Models | How | How sure |
|---|---|---|---|
| Buildings and structures | 25,280 | placed and 30 m across or more, or unplaced with maps or props textures and as large | the World view's rule; firm for what is placed |
| Terrain | 63,324 | most votes from the terrain databases | firm for ground tiles; some buildings' ground details land here |
| Interiors | 28,615 | placed through an interior (or in its entity sets), or unplaced with interiors textures | firm |
| Props | 55,614 | placed and under 30 m, or unplaced with maps or props textures | firm for what is placed |
| Doors | 830 | placed with a door extension | firm |
| LOD stand-ins | 110,259 | placed only at a coarser level of detail | firm |
| Vehicles | 20,281 | most votes from the vehicles databases | firm: whole vehicles and their parts (wheels, doors, damage and tuning parts) |
| Humans | 16,034 | most votes from the peds databases, not taken for an animal | good; heads, hair, clothes and accessories are parts, no whole person is one model |
| Animals | 3,422 | of the peds: a material whose shader's name says `animal` (`ped_standard_animal`), a skeleton with the signature of such a model or of 90 to 400 bones, or between two such at most 200 models apart in the archive's order | good: when the rule was chosen, checked against the names of `packs.rpf` (the `cr*_` animal parts), it took 94% of the animal parts and 28 of some 23,000 people |
| Weapons | 3,133 | most votes from the weapons databases | firm in `data.rpf`; a few world props textured from it |
| Effects | 287 | most votes from the vfx databases | firm |
| Unknown | 56,839 | none of the above | — |

Where several apply the first in this order wins: people, vehicles,
weapons and effects by their textures, then stand-ins, interiors and
doors by their placements, then terrain by its textures, then the size
rule. At most 16 unknown models in a row between two of one category in
an archive's order take that category (a folder's files lie together).
The unknown are dictionaries of `levels.rpf` without textures (27,229:
none of their entries is placed), fragments of `levels.rpf` whose
textures are all shared stand-ins or tie (18,133), people's parts of
`packs.rpf` without textures or with textures in no database (about
5,900), the 2,865 physics shapes of characters (`packs.rpf`, fragments
without textures), and a few hundred others. Humans and animals are
told apart by the shader and the skeleton where a part has them; a
part with neither (an eye, a tooth, a fur card) is an animal only by
its neighbours.

**The self-test**: `--smoke models,<steps>` opens the Models view and
does the steps once it is idle: `select:<name>` (the model the name
hashes to, without waiting for the names), `select:#<n>` (the n-th
row), `first:<category>` and `category:<category>` (once every model is
read; the categories by `building`, `terrain`, `interior`, `prop`,
`door`, `standin`, `vehicle`, `human`, `animal`, `weapon`, `effect`,
`unknown`), `filter:<text>`, `lod:<0-3>`, `part:<n>` (any other value:
all), `wire`, `flat`, `textured`, `bones`, `nobox`, `turntable`,
`bg:<0-3>` (the backdrop: dusk, sky, studio dark, studio light), `hide:<material>`, `fly`, `turn:<degrees>`,
`tilt:<degrees>`, `closer:<share>`, `export:glb|obj[:<folder>]` (into
the folder named, the remembered one left as it is), `world`, and
`assembled` (the steps after it are the Assembled mode's, next
section). The
World view's steps take `eye:x:y:z:turn:tilt` too, the camera set
outright. Measured: the window with the Models view open stays under
2.6 GB resident while the pass runs (the archives' mapped pages are let
go after each image).

## Assembled models

**Assembled**, a switch at the top of the Models view, puts models
together (`vg_content::assembly`; the window's side in
`gui/models/assembled/`): a vehicle with its wheels and parts, a
weapon with its attachments, a character or an animal from its parts.
A list with a filter picks one, **Random** picks one with random
parts and colours, the level of detail is high or low, and the
assembly is exported as one `.glb`. The view is the Models view's:
orbit or fly, a turntable, the background, flat colours and
wireframe, the skeleton, and the shading of the next section.

What joins the pieces, and how firm it is:

| What | Rule | How firm |
|---|---|---|
| A vehicle | a fragment `<name>_hi` with a `<name>_mid`, a skeleton of 40 bones or more; `_hi` is the high level, `_mid` the low | the names the images state; firm for 337 vehicles |
| Its parts | the fragments `<name>_<word>...`; the word is the slot (`bumf`, `bonnet`, `pickup`, `roof`, `dmg`, ...); a part of 20 bones or more (a pickup's bed with its lamps and tailgate) is shown at first | names; the slot words a guess |
| Where a part stands | at its slot's bone where one is known by name (`bonnet`, `mod_bed_attach`, `bumper_f`, `roof`, ...), else in the body's space; a part even about x keeps x = 0 | a guess: the title's kit data is not plain |
| Wheels | the shared `rim_<family>_<NNN>` and `tyre_<family>_<NNN>`, placed at the bones `wheel_lf`, `wheel_rr`, `wheel_lm1`, `wheel_f` ... by the bone's frame, turned half a circle on the right | firm by the bone names |
| Wheel size | the wheels are of one size in their own space (a rim's damage bones half a unit from the axle, a car tyre's box 0.79), scaled so the tyre reaches the radius: 0.07 × the distance between the axles + 0.12 m, within 0.28 to 0.55, with a slider | a guess: the tyre's size is in vehicle data that is not plain |
| A body's moving parts | each point of a body rides on one bone of the vehicle's skeleton: the bones' slot of its vertex block has no stride and says where an array of a bone per point starts, one or two bytes a point as the meshlet group's first word says (bits 29 and 30 set: one bone for all in bits 17-28; else bits 17-21 the shift, two bytes if bits 17-28 are not clear), as the title's rigid mesh programs (`MSR_VS_TransformSkinD_NoDeform` and kin) read it; its meshlet culling reads a bone per meshlet too, behind the references (-1 where a meshlet spans several). Doors (`door_dside_f`, `door_pside_r`, ...) swing out about the vertical through their bone, the `bonnet` lifts its front and the `boot` its back about the crosswise axis, `wheel_turn_lf`/`rf` turn; each bone under a moved one goes with it (a door's window and trim) | the bones and the reading firm; which way each panel opens a guess by the names |
| Damaged panels | a part `dmg_<panel>_<NN>` (`dmg_bonnet_03`, `dmg_bumper_f_02`) replaces the body's bone of that name: its points name no bones (its skeleton is one bone named after the part), so the name ties them; shown, the body's triangles with a point on that bone or any bone under it go, and the part moves as that bone does | the bone names firm; that the whole branch goes a guess |
| Liveries | a part `<place>_livery` (a golf cart's club colours) is of the slot `livery`, one at a time; of one panel's damaged versions also one at a time | names; liveries as textures are in no plain data found |
| Fittings | the body's sirens and light bars (`siren*`, `lightbar*`, `emg_*`), interior fittings (`int_acc*`), roof fittings, wipers: bones by name, hidden like a damaged panel's (`rigid::EXTRAS`); the title has no `extra_N` bones | the bones firm; the families a choice |
| Rims by family | the word after `rim_` (`uni`, `race`, `street`, `lowrider` ...) narrows the rim list | names |
| A part's bone list | a part's list at +0x28: a character's the hashes of the bones its skin names (as many as +0x14 says, ascending); a vehicle's a mask of the skeleton's bones (+0x14 the bone count, 425, one bit a bone, 32 a word, no running counts), not hashes (`model::part_bones`): of the bones its points ride on, those that move or come off (an ambulance's first part: the root and its side doors; its second: the shell, the bonnet, the grille, the wings, the rear doors) | the shape firm; what the mask is for a reading |
| Rim and tyre | street rims and car tyres; offroad or truck where most of the vehicle's parts are `offr`; motorbike for a bike; every rim and tyre in a list | a guess |
| A weapon | `w_<class>_<name>_<NN>`; its attachments `<weapon>_<slot>_<NN>`, the shared ones `w_at_...` | names |
| Where an attachment goes | its root bone is `AAP_<slot>` (an anchor), and what it attaches to has a bone `WAP_<slot>`: the receiver `WAP_Barrel`, `WAP_Mag`, the barrel `WAP_Muzzle`; the anchor is placed on the point; a muzzle point also takes a suppressor (`AAP_Suppressor`) or a choke, an optics point a scope (`AAP_Scope`) | firm by the bone names; the muzzle and optics aliases a guess |
| A character | the parts `<garment>_<body>_<NNN>_<words>`, `<body>` the body type (`mr1`, `fr1`, `mb1`, `fb1`, `mo1`, `fo1`, `mk1`, `mc1`, `fc1`, `mi1`, `msk1`, `fsk1`); a named character's `cs_<name>_...` or `hc_<name>_...` with the body type's parts where it has none of its own | names |
| A slot | by the garment word: `head`, `hair*`, `beard*`/`brows*`/`lashes*`, `tshirt*`/`shirt*`/`tanktop*`, `hoodie*`/`jacket*`/`coat*`, `pants*`/`shorts*`/`skirt*`, `shoes*`/`boots*`, `hat*`/`helmet*`, `shades*`/`specs*`, ... (24 slots); the drawable is the garment and its number, the variant the words after (fit, length, `full`, `alt_00`, `cull_00`; `full` and the fewest words first: a head's own `m_full` before its eyes' `m_eyes_full`) | a guess from the words |
| Where a part stands | where it is stored: the parts are skinned to one skeleton and stored in its bind pose, so they line up as they are; posed, each point moves with the bones its skin names (next list) | firm (they do line up) |
| The skeleton | each part carries only its own few extra bones (a garment's, the face rig of the eyes); the whole one is the body type's `ambient_malebody` (560 bones), `ambient_femalebody` (596), `ambient_malebb`, `ambient_femalebb`, `ambient_kidbody`, `ambient_infantbody`, whose places stand where the parts' meshes are | a guess by the names, the places agree |
| An animal | `cr<x>_<species>_<kind>_<sex>_<NN>`, its parts that name and `_body_00`, `_head_00`, `_eye_00`, `_teeth_00`, `_antler_00`, `_fur_body_short_00` (a slot per part word, `fur_body_short` and `fur_body_rare` two of one); the base is the skeleton | names |

Left out: the people's fragments (physics shapes: a biped's bounds, a
helmet's plane 25 m across). **Not in the plain payloads**: the title's
own lists of what goes together (a ped's variation data
`CPedVariationInfo` with its drawables, textures and hide flags, a
vehicle's kit and colours, a weapon's components): the types of the
plain directories were checked by the hashes of some sixty usual names
and none is there, and none of the 262 plain XML files of `common.rpf`
(nor the packs') lists them. So every combination is offered, and no
hide flags are applied.

What the data gives and does not, for the characters:

- **Posing.** The parts are skinned (*Models*: slots 6 to 9 of the
  vertex block, the part's palette) and are drawn posed, on the CPU as
  they are read: each point moves by the weighted sum of its bones'
  moves from the bind pose, a bone found by the hash of its name in the
  body type's skeleton, else through the part's own skeleton to the
  nearest parent the body's has. A garment's own deforming bones
  (`GM_L01_L_Thigh01_CF`: a ring of bones about each main bone, front,
  back, inside, outside) are in no skeleton of the plain payloads whole:
  87% of a t-shirt's weight and all of a pair of jeans' lie on them. A
  garment carries some in its own skeleton, without a parent, placed in
  the frame of the main bone their name says; those ride on that bone
  (`pose::garment_driver`), and each of the rest rides on the main bone
  nearest the weighted middle of its points (`pose::settle_by_place`).
  Over a worn body the ring bones follow the body's skin beneath
  instead (the nearest body point's blended bones): riding on one main
  bone each, a shirt's hem on the spine and a trouser's waist on the
  pelvis drew apart in a clip's pose and showed the skin between. A
  part's **face rig** (the eyes' and a head's own bones under a root
  `FACIAL_C_FacialRoot`, `FB_L_Eyeball`, ...: in no body skeleton)
  rides on the head bone; before, an eye followed whatever skin was
  nearest and slid down the cheek in an idle. **Eyes** are a variant of
  the head's drawable (`m_eyes_full`), never chosen beside the head: a
  head worn now wears its eyes, and a named character's head without
  its own (`cs_<name>_head_...` has none) the body type's eyes of a head
  of the same people (`lat`, `afr`, ...), which sit in the shared
  skeleton's sockets.
  Before, each point of a garment followed the main bone nearest to it,
  so a sleeve's points near the armpit followed the chest while the arm
  under them turned down: skin came through at the shoulders. Weights
  are shares of their sum, as the title's skinning programs take them. The points and the skeleton share one space (the
  pelvis at the origin; the boxes the drawables state stand a metre
  higher, on the ground; the points do not). **Stance**: *Relaxed* (the
  default) turns each upper arm down beside the body, a little out and
  forward, bends the elbow forward by 16 degrees and the knees by 7,
  the head level as bound, by bones of the usual names (`SKEL_L_UpperArm`,
  `SKEL_R_Calf`, ...; `vg_content::pose`); *Bind pose* is the parts as
  stored (arms out). **Clips** (the default where any is found): the
  first frame of a standing idle of the animation archive (*Animation
  clips* below), each bone's turn and place against its parent as the
  clip sets them, the rest as bound, chained from the root; a list
  offers up to ten: the character's own idles first (a dictionary whose
  name has the character's name as a word: `cs_<name>`'s `<name>`), then
  the generic ones of its sex (`female_generic`, `male_generic`), each a
  standing idle (`...@standing@idle...`) and no turn, glance or
  transition. Body, clothes and props move together; a posed part is
  another model on the GPU than the part as stored (the key carries the
  stance, a clip's by the clip). The strands are grown in the rest pose
  and skinned as the title skins its guides (`CS_PreSkinSimGuides`):
  a groom's buffer has per guide eight bones (the table at +0x10) and
  eight weights adding up to 255 (+0x14), the bones numbers into the
  root's palette (+0x98 the count, +0xa0 the names' hashes), which are
  bones of the body skeleton (a ponytail's: `BM_Neck1`, `BM_Neck2`,
  `BM_Head`, `BM_Occipitalis`, the neck's back and the ears' rig); each
  strand takes the blend of its three guides' skins by its root's place
  and moves with those bones, so a tail hangs with the neck in an idle.
  The simulation that follows in the title is not done.
- **Checked layer by layer** (measured on cs_lucia's and fr1's heads,
  their eyes and hair, outside the window). The bind pose is the parts
  as stored (every bone's move is none). *Heads*: every head of a body
  type has the same 2,958 points and 3,362 triangles, its points within
  2 mm (median) to 1.3 cm of another head's: one face shaped a little
  per character, not a likeness (the title's shapes on top come from
  its blendshape programs at run time, `CS_ComputeBlendshapeMappings`,
  `CS_BlendshapeTranslationsHSSGraphOutputExtract`, from data not
  read). *Eyes*: the eye caps sit 6 cm apart at the front of the
  sockets, 6 to 14 mm from the head's nearest points (the lids). *Hair*:
  a groom's guide roots lie on the head's skin (6 to 7 mm from its
  nearest point, as many inside as out). *Posed* in Lucia's idle: the
  face moves with the head bone as one (0.5 mm at most off it; the neck
  bends, up to 1.8 cm), and the eyes and the guide roots keep their
  distances to the head to a tenth of a millimetre. *Slot 17 of a head*
  (16 bytes a point): the skinning program that reads it
  (`CS_PedStandardSkinning_9`) takes a half float scale (from 0) and
  fourteen bytes, each `(byte - 128) / 255` times the scale, as seven
  pairs, one pair per bone influence, picked by the influence's number;
  the scales reach 150 and the values 75, so they are not offsets in
  metres; read as factors on the bones' moves they do nothing in a pose
  where the face's bones do not move, as in the idles here. **Brows and
  lashes** are grooms too (their drawables are placeholders): the
  densest groom whose kind word is the hash of `brows` (or `lashes`)
  and whose box starts a brow's (a lash line's) height over the head
  bone is grown with the hair, finer (`groom::face_grooms`); their
  roots lie 2 to 3 mm from the head's skin.
- **Per-head data the archives' tables name** (read through the
  native table reader, the members named by the hash of the head's own
  name): each head has a `.#fid` member beside its `.#dd`: 240 bytes of
  system and exactly 128 KiB of graphics, which start with a word 1, an
  offset and a step per axis (three floats each), then one 8-byte
  record per point of the head's finest level (8,983 for a head),
  decoded as the program `CS_BlendshapeTranslationsHSSGraphOutputExtract`
  decodes such a table: 24 bits of x (the first word's high bits), 24 of
  y (its low byte and the second word's low half), 16 of z, each times
  its step plus its offset; up to 9 mm, largest about the nose and
  mouth. Which point takes which record is a mapping the title builds at
  run time (`CS_ComputeBlendshapeMappings`, from records not found in the
  head's file): taken in the points' own order the offsets tear the face
  (not applied). The named cutscene heads and the story players' heads
  also have `.#cg` (12 KB), `.#cgc` (some 4.6 MB) and `.#fc` (a few
  hundred bytes) members, named by the head's own name: the face's
  learned shape model (*Faces in motion*). No
  member of the character, animation, story or levels archives is named
  by a skin texture's id or name hash.
- **The story's player characters** (`player_storyNNN_NN_...`:
  `player_story000_00` is the female protagonist, `_01` the male) are
  characters of their own: their heads are the template's topology with
  the surface moved by up to a centimetre (a median 0.6 mm; her face's
  offsets, applied), their hair, brows, lashes and wardrobe their own;
  they may also wear the body type's garments. Their kits (the metaped
  record's first field, a kit asset key) list their outfits; the
  protagonist's prison outfit is a crew-neck tee (`tshirtcrewneck 035`),
  casual shorts and the prison anklet. A story player borrows the face
  picture of the named character of its body type whose low-detail head
  is nearest its head's shape (`face::misfit`).
- **A named character's own face** (`vg_content::face`): the cutscene
  characters with a low-detail stand-in of their own
  (`cs_<name>_legacyheadcs_...`, `legacypedcs` for the whole body: some
  300 and 900 points, kept out of the slots) carry real colour maps of
  256 texels in the peds' texture databases: a picture of the face
  (brows, eyes, lips, skin, the hairline) and of the body in an outfit.
  The stand-in head lies in the template head's space (the nose tip
  meets to the millimetre), so the worn head's colour map is painted
  from it (**Own face picture**, on at first): each texel of the head's
  own texture coordinates (1024 a side) takes the colour of the
  stand-in's surface nearest the point it covers, the unpainted texels
  about the islands grown over four times; the map is kept in the
  texture cache under an id of its own. The protagonist's: skin about
  `#9b755c`, hair about `#3a2d24` (darkened by the bake), the picked
  tones in the shot script taken from it. The likeness (the template
  moved by the head's `.#fid`) still waits on the point mapping: the
  title's `CS_ComputeBlendshapeMappings` (read in its translation) runs
  a thread per record of a buffer described by a small header (count at
  +0, base and stride at +0x18 and +0x1c); a record whose fourth word's
  top byte is `0xb6` writes `((A - 1) << 16) | its number` at entry
  `B - 1` of the mapping, A and B the high halves of its first two
  words. Those records are in no stream of the head and no member of
  its files (the marker is in none of them): a buffer built at run time.
- **Skin under clothes.** The body comes in sections, the upper body and
  arms (`hand_...`) and the lower body and legs (`feet_...`), each in
  variants cut to fit what is worn over them, named for it:
  `_tshirt_a02` (the upper body without the skin a t-shirt covers),
  `_croptop_a00`, `_pantshigh_a02` (the feet and ankles alone),
  `_shortshigh_a02`, `_gstring_a00`, `_pantsrip_a00` (the knees, for
  torn trousers), and the whole (`_nude_cull`, `_full`). The engine's
  choice is in variation data that is not plain; **Hide skin under
  clothes** (on at first) picks the cut named for the garment worn over
  a section (`vg_content::dress`): a t-shirt, shirt, hoodie or jacket
  the upper body's `tshirt` cut, a crop top its `croptop` cut, trousers
  the lower body's `pantshigh` cut, shorts `shorts`, a skirt, a dress or
  underwear `gstring`; long trousers over shoes with no cut that fits
  hide the lower body whole (a man's body type has only `pantsrip` and
  `shortsmid`; his `nude_cull` showed through the trousers before). A
  section no cut fits (a tank top or a bra over it, or nothing at all)
  is whole: a whole variant chosen stays, a cut chosen gives way to
  `full`, else `nude_cull` (a man's upper body's first variant is the
  t-shirt's cut, which left a bare chest open; and a bangle, whose word
  starts with `bra`, was taken for a top until the slots' words listed
  `bracelet` first). Of the three images of
  one name the archive keeps (two levels of detail; one finer level;
  one coarse), the largest is taken: an upper body's 13,534 triangles
  against the first image's 5,168.
- **Skin**: the skin materials (`ped_standard_skin`, `ped_standard_head`)
  name a colour map, two specular maps and a normal map, looked up in
  the peds' texture databases (`ttdb_peds_*`, BC5 or BC7; counted over
  every skin material of `packs.rpf`, references with distinct ids in
  brackets): a body's colour map is found for 277 of 417 (63 of 79
  ids), its normal map for 375 of 417, its specular maps for 277 and
  273; a head's colour map for 18 of 1,736, its normal map for 1,268
  (39 of 236 ids), its specular maps for all (two ids, shared by every
  head). The colour maps found are the named characters' own bodies
  (`cs_*`, `sc_*`; a farmer's caucasian body averages sRGB (0.59, 0.44,
  0.41)); a body type's hands and feet share ids no database holds, and
  a head's colour map is one placeholder (`45fecd22c2d1ef69`): maps
  the title paints per character at run time. A normal map carries the
  relief: a female upper body's shows the folds under the breasts, the
  lines of the abdomen and the navel, but no nipples (they are painted
  in the colour map). These placeholders are not what the title draws:
  the catalogue's item states name each part's own maps (*Outfits and
  appearance*), drawn now. Where neither the material's nor the
  catalogue's colour map is in a database the material came out in the
  title's white default, which hid the tone (every body type's head was
  white); it counts as no colour on skin, so the tone is drawn: the
  outfit's, else the picked one. The specular maps are not read by the skin
  shading (their channels' meaning on skin is not known; the title's
  skin lobes are used).
- **Outfits and appearance** (`vg_content::appearance`, after the
  evaluator's feed 64). A character's model record (`eb66d086`, 384
  bytes, in `packs.rpf`'s plain payloads: its asset key, name hash, and
  at +16 the asset key of its body's skeleton name) lists its choices
  (`a5ea6310`, each an outfit's hash at +4, a flag byte set on 26,419
  of 33,688); an outfit (`a9d57751`, 80 bytes) has properties, parts
  (items or outfits) and a parent, an item (`f795e8ba`, 88 bytes) a
  category (`hair`, `brows`, `chesthair`, `skintone` by their names'
  hashes), properties, weights and states (184 bytes: the worn
  drawable's, albedo's, normal's and material's asset keys at +8 to
  +32). Most outfits and items are in the page directories of the
  pages (2,715 of them), not the plain payloads: 36,951 outfits and
  65,871 items with them, 1,425 and 19,828 without; every one of the
  33,688 choices names a known outfit. The outfit's **bag** is its
  properties, then its parts' (an item's chain nearest first, its worn
  state's merged; inferred order), then its parent's. The bag's
  properties name records of the **appearance library**, one payload of
  `data.rpf` (root `aa11a32d`, found by its block table in 0.01 s): 137
  skin tones (a colour, three floats; and a base tone), 1,656 skin layer
  presets, 1,198 mask layers, 514 colour layers, 576 beddings (four
  scalp layers, each four textures and a repeat), 121 hair colours (two
  ARGB colours), 121 colour sets, 130 eye presets. Properties read:
  `skin_tone_preset`, `skin_layer_preset` (with weights `ae947435`, the
  even values over 100: inferred), `eye_left_preset`,
  `eye_right_preset`, the hair bedding `023e5a2f` and the hair colour
  set `f7b14eb8` (each hair-like item carries its own: the hair's is
  taken); `decorationpresets` names records not found. Over the 33,688
  choices the tone resolves for 85%, every layer preset for 89%, both
  eyes for 45%, the bedding and the hair colour set for 98%; all at
  once for 38%. Reading the catalogue costs about 1.1 s in the
  wardrobe's pass over the archive. Which outfits a character is
  offered: a named model's own choices (the story players': 272 and
  232), else those whose items name drawables of the character (their
  asset keys: every worn drawable of 5,000 outfits is a variant of the
  wardrobe), most shared first. The one worn at first is the first
  whose every hop resolves, else the first (inferred: none is marked
  as the default): the protagonist's choice 166, the male player's
  choice 0. Offers are found for 331 of the 637 characters (the rest
  are animals and named characters whose drawables no outfit names);
  finding them costs about 2.7 s in the window (the catalogue's thread,
  the wardrobe's pass included; three runs 2.65 to 2.75 s). **Outfit**
  in the side panel steps through those offered and says what the one
  worn gives; wearing one sets each slot to the drawable and variant its
  items name (garments, jewellery, the hair, brows, lashes, beard and
  body hair, a hands' and feet's variant) and empties the garment slots
  it names nothing for. The head stays as chosen: an outfit names the
  body type's base head and a second head (`head 235 cau` on `mr1`,
  `head 111 lat` on `fr1`) that drew nothing where it was taken. A
  drawable that is no part of the character (the male player's own
  cutscene hair) is passed by. It sets the skin tone to its tone's
  colour (taken as linear light: inferred, a found body colour map's
  channel ratios match that reading better), and the hair's colour set
  (the hair item's: the protagonist's a near-black set; `fr1`'s first
  outfit's a light ash row, from 212, 190, 169 to 117, 100,
  82 along the strand, where the hair colour record of the same name
  holds a near-black first colour: which the title draws is open). What
  the data names is worn as it is: the protagonist's choice 166 is a
  buzz cut, a balcony bra and briefs; the male player's choice 0 a
  crew-neck tee, canvas shoes and a chain, no trousers. **The body's
  own maps** (head, body, hands, feet) are the ones the catalogue's item
  states name for their drawables, not their materials' (which name
  placeholders no database holds): in the live prologue frame the
  protagonist's upper and lower body draws bind exactly the albedos her
  worn states name (`61210a63220f6879`, `684784bdaaf9dd3c`), and her
  head draw the colour, overlay and normal maps her head drawable's
  catalogue states name (`8edb5664da38c47e`, a 1,024-texel BC1 map of
  the whole head and neck in one skin, with the lips, ears, freckles and
  the mouth's atlas; `953715153d75447c`), each byte for byte the
  database's, so no composite is made for her head at run time (READ).
  An assembly draws a body part with its worn state's maps, else with
  the first of its drawable's catalogue variants whose colour map a
  database holds (inferred: which the title takes without an outfit is
  not read); the face picture (*A named character's own face*) and the
  tone stand in only where neither is found. Before, her head was a
  borrowed picture (cooler, greyer, the stand-in's hair painted on the
  nape as a dark band) beside a body in the flat tone. The skin layer
  presets the bag names are not painted (how a layer's blend mode and
  colours apply is not read). The bedding layer's
  mask (64 or 128 texels, one rounded blob) is not in the head's
  texture coordinates: laid on them as a stand-in it covered the face,
  not the scalp (a hairline's shape seen from above: the title projects
  it some way not read), so it is not painted and the scalp under the
  strands is the scalp cap's colour (*Hair*). The skin layers, the
  eyes' presets and the decorations are listed, not drawn.
- **Hair**: every `hair*` and `beard*` drawable (`standard_rdp`) is a
  placeholder: one triangle at the crown in an image of under 2 KiB (an
  `fr1` afro's: 3 points, a texture of 16 by 16 texels), so no level of
  detail or sub-mesh was being missed. The title draws hair from grooms
  of strands (its shader archive has `hair_resolve` programs that tile,
  classify and resolve hair into the G-buffer, `hair_bvh_resolve` and
  `smh_*` simulation programs), and no groom is among the plain payloads
  or recognised. The only hair geometry is five coarse shells of the
  distant stand-ins (`slod_hair<style>_fr1_<NNN>`: afro, bob, ponytail,
  straight; 78 to 100 triangles), all `fr1`'s: `fb1` has no hair
  drawable and no shell, hence bald, and `fr1`'s bun was its shell drawn
  plain, a lump. Now (`vg_content::hair`): an adult female body type
  without shells of its own borrows `fr1`'s, moved by the difference of
  the two skeletons' heads (`fb1`'s skeleton is `ambient_femalebb`), and
  worn even where it has no hair slot; the shell is drawn in the hair's
  colour in shadow as the volume, and hair cards are made over it: some
  16,000 strips a square metre of shell, rooted on it, flowing down its
  surface and away from the crown, a few centimetres long (shorter for
  an afro), each card cut into tapering strands of their own lengths by
  the program, drawn two-sided with alpha to coverage under the four
  samples and the faint fringes blended after, lit as fibres (below,
  **Hair lighting**). A look of hair over the right
  volume, not the title's grooms. Male body types still have no hair.
  **Strand grooms** (`vg_content::groom`) are among the plain payloads
  after all: 714 images in `packs.rpf` of two items each (a system page
  of a few hundred bytes, one graphics page), found by their root's type
  word, without a page directory or a name. Their buffer is laid out as
  the hair programs read it (`CS_PreSkinSimGuides`,
  `CS_InterpolateStrands`, `VS_HairStrandGeometry`): guide curves of 4
  to 50 points (half floats: the place and a number that falls from
  root to tip, the width's profile), each skinned to eight bones, and a
  scalp of triangles whose corners are guides. Most are animals' fur;
  some fifty sit on a human head (their boxes top out 15 cm over
  `fr1`'s head bone, 17 over `mr1`'s), three are beards, three brows,
  fifteen body hair. **Hairstyles** (`groom::styles`): a style is
  several grooms (a top, a hairline, pieces at the nape, a fringe). The
  layers of one style lie near one another in the archive and share
  the word at +0xc8 of their root, one word per style (a run of grooms
  with one word covers a head between them while the word changes from
  one style to the next; a word shared by a thousand grooms of every
  kind, beards and fur among them, is the exception and its grooms are
  taken alone). So a style here is one word's grooms within 96 items.
  That grouping is read off the data and checked by eye, not confirmed:
  the title's own lists of which grooms make a style, and which style a
  `hair*` drawable stands for, are in variation data that is not plain.
  A style fits a head when its top stands 12 to 22 cm over the head
  bone, it is centred and 12 to 50 cm wide, reaches in front of and
  behind the bone, and hangs no lower than 70 cm under it (45 cm before:
  that left out long hair and ponytails reaching down the back). For a
  **ponytail** (`hairponytail...`) the default is a style with a
  **tail**: a groom whose guides span under 26 cm across, whose middle
  is at least 5 cm behind the head bone and that hangs more than 20 cm
  below it, the style's other grooms the hair on the head (together
  they fit the head as above) and held up (none hangs more than 15 cm
  below the bone; `groom::is_tail`); then the rules below. These
  are measured on the **guides' points**, not on the box a groom's root
  states: that box is the scalp's part about the roots (a long style's
  box ends 10 cm under the head bone, its guides 30 cm lower), so a
  style's hang, for the length class, is its guides' too. Of the 514
  styles that fit `fr1`'s head two are such ponytails (tails of 23 and
  26 cm below the head bone, high on the head); none is as long, as low
  or as wavy as the protagonist's in the opening shot.
  **A drawable's own grooms, by name**: where the archives' tables are
  read (`VG_RPF9_WORKSPACE`, the owner's reader), every member carries a
  64-bit hash of its name, and a hair drawable's grooms are named for it:
  the drawable's name without `_full`, then a layer word
  (`hairponytail_fr1_033_straight_l08_non_sb_m_nape`, `_base`,
  `_ponytail`, `_fringe`; the words: `base`, `hairline`, `top`, `main`,
  `front`, `fringe`, `bun`, `sides`, `back`, `ponytail`, `nape`, `crown`,
  `side`, `full`, `tail`, `strands`). The pairs (name hash, item) are
  made once per archive into the cache folder (`.named`), and the worn
  hair drawable's own grooms are its style, first in the list and the
  default (`groom::named`): the title's own style, no guess. The rules
  below choose where no names are read. A ponytail drawable so gets its
  gathered tail (a `_ponytail` layer: none of the grouping's styles had
  one). An animal's fur drawables (`..._fur_body_short_00`) are
  placeholders too; their grooms are named the same way, with the
  words `head`, `body`, `tail`, `neck`, `belly`, `whiskers`, `paws`,
  `ear(s)`, `legs`, `arms`, `feet`, `mane`, `hands`, `beard`, `wings`,
  `rear`, and an animal now wears them (grown as stored: animals are not
  posed).
  **Curls followed**: a styled strand is cut into at least half its
  curl's samples (up to 96 points): a ponytail's wave is one curl of 182
  samples (hairponytail 013's tail: ±8 mm across, its twists neutral),
  which the 30 points of its guides sampled away.
  **Each layer's own budget**: the title's counts by default. Its main
  head groom drew 6,016 strands in a captured frame (the evaluator's
  feed 56), the median head groom's scalp is 0.036 m² (of 1,965 grooms
  that fit a head), and the count its interpolation program is
  dispatched with is a per-draw value not in the data, so a layer is
  given 170,000 strands a square metre of its scalp, or 22 about each
  guide where that is more (a ponytail's tail), 200 to 12,000
  (inferred), rooted as the
  program roots them (below) and each its row's width. The **dense**
  counts (the panel's Dense switch, smoke step `strands:dense`): as many
  strands as their scalps' areas hold (300,000 a square metre: some
  30,000 on a head), or 40 about each guide where that is more (a
  ponytail's tail, rooted in the tie's small ring: thick down the back,
  as the opening shows it), all cut down alike where the style would
  pass 1,600,000 segments (shared by the buffers' sizes before, a long
  tail's many points took the budget and left the crown's layer a bare
  patch), spread by area, each strand's width divided by the share of
  the title's count drawn, as the title's strand program divides it.
  **The scalp's cap**: the head's triangles whose points all lie within
  1.5 cm of a root of the style's guides are drawn again 1.2 mm out of
  the skin in the hair's colour in shadow: the title's heads carry the
  scalp's colour in their colour map (not read), and without it the
  skin showed bare between the roots (a pale patch at the crown, where
  strands part from a whorl).
  **Animals**: an animal's base (`crm_cat_..._m_00`) is a fragment, its
  parts drawables; the base is kept (the people's fragments are physics
  shapes and left out), its skeleton the one the parts are skinned to
  and posed by. They wear their body and fur at first: in each slot the first
  part that is neither worn (a word beginning or ending with harness,
  collar, costume, hat, ...: `body_13_collarharness`) nor a young one's
  (baby, cub, calf, ...), a slot of only worn parts left off; the rest
  are choices in their slots (but a body slot of only worn parts
  wears its first: a cat's one body is `body_13_collarharness`). They
  stand in an idle of the creature
  whose plain idle (`gameplay@creatures@...@normal@idle`, 43 of them)
  fits their skeleton best: the mean distance between the places the
  clip sets its bones at and the bones' own lengths in the bind pose
  (`Rig::misfit`; a clip of fewer than half the skeleton's bones is
  none). Names would not do (`crm_cattle_...` plays the `cow`'s; a
  dog's size is `dog@medium@generic` or `dog@small@generic`); on the
  boxer, the shorthair cat, the deer, the horse and the Holstein the
  fit picks the right creature by two to ten times the next one's
  distance. Then that creature's idles are offered (the plain one,
  then its variations; no transition, turn, alert or sitting), their
  fur skinned with them; the panel's stance is the bind pose or a clip.
  **Hair lighting** (`gpu/families/hair.wgsl`): strands and cards are lit
  as fibres along their direction (a grown strand's own, kept by the
  vertex program in the tangent; a card's along its texture's v), not
  as a surface; shells and textured fur stay lit as surfaces. The title's hair lighting (`TL_PS_PBR_MATERIAL_HAIR`,
  its translation read, ported) is a fibre model of the paths R off the
  cuticle, TT through the fibre, TRT back off its far wall and the rest,
  each its longitudinal lobe times its azimuthal lobe times its
  absorption (with `f` the Fresnel term and `T` one crossing's
  transmittance: TT `(1 - f)^2 T`, TRT `(1 - f)^2 f T^2`, the rest
  `(1 - f)^2 f^2 T^3 / (1 - f T)`; `T = 2^(-0.04785 log2(c)^2 l)` of the
  hair's colour `c` and the path `l`). Its four tables are in the dump,
  float textures of the graphics texture database
  (`data/ttdb/graphics/ttdb_graphics.ttpf`; `vg_content::hair_lighting`
  knows each by its shape and format, which no other texture there
  shares): the longitudinal lobes (a volume of 32 × 32 × 32: the sines
  of the light's and the eye's angles to the strand, the roughness; R,
  TT, TRT, the rest; over the eye's sine each sums to 1), the azimuthal
  lobes (32 × 64 × 32: `|sin|^3` of the eye's angle, the azimuth's
  cosine in two stacked tables of 32 rows, the strands' own spread and a
  wider one, and the offset `h` across the fibre; R, TT, TRT, the fourth
  1/2π), the fibre's surface (256 × 2: by the squared sine of the eye's
  angle two Fresnel terms, 0.075 and 0.023 head-on, and the path, 1.85
  head-on) and the scattering's colour (256 × 32 × 8, one channel: by a
  colour channel, the share passed on and the roughness, 0.36 to 3.3).
  They are uploaded as stored (frame bindings 12 to 15) and read as the
  title reads them: the longitudinal at the roughness and at two wider
  widths, the azimuthal blended a third or a quarter with the wider table
  and the light's cosine; the light that crossed other strands first
  added as the title's series, once and twice through `k A_TT`; all but R
  times the scattering's colour; all weighed by how the strand's round
  faces the light; no cosine of the light's angle. The sun's light on a
  strand is under the cascades' shadow, the head and the hair over it
  shadowing it: their bias is three of the cascade's texels in metres
  (it was a fixed clip depth, 40 cm over the cascades' 800 m of depth,
  so no head shadowed the hair behind it and a low sun behind a head lit
  the back of its hair through it). The title's own is a shadow mask
  on the screen, its samples of the same depth squared and averaged
  (not ported). The strands are
  thinner than a pixel, so the azimuthal lobes are averaged over the
  fibre's offsets (the title knows `h` per pixel). The strand's material
  is the groom's row of the title's property atlas (64 × 128 RGBA8,
  picked by the instance record's +132 bits 16-23, per strand type;
  feed 68, A2), carried per pixel by its resolve; its channels are
  named as the title's material database names what bakes them (feed
  72): R the roughness beta (the lobes' width, the wider reads at
  `0.25 + 0.5 beta` and that step again), G the binormal roughness,
  entering as `0.5 + 0.4 G` (the scattering table's second coordinate
  and the share of the light through a strand passed on, `k`), B the
  translucency, a weight of the light coming round a strand
  whatever its direction (where the record's +80 bit 10 is set, as on
  the captured player), faded with the distance from the eye by
  `sat(1.1111 - 222.22 k d)` (`d` the view depth, `k` the `tan` of
  half the vertical field of view over 2048, both read off the captured
  frame's constants: a fade by the strand's size on the screen, none
  within about 2.3 m at that view) and laid in as `((1 - sB) lit
  sat(1 + c) + sB) (1.5 - 0.5 sB)` (`c` not read; the azimuth's cosine
  stands in). R is scaled by `1 - 0.7 a`, `a` a per-character amount
  (wetness-like, inferred) read through tables not ported: 0, dry.
  Where a style's rows resolve (below, *where the rows come from*) the
  grown strands read them; elsewhere (brows, lashes, fur, a style the
  library does not name, hair cards) R 0.5, G 0.9 and B 1 stand in, the
  values most of the captured frame's rows hold (inferred), with the
  first Fresnel term of the two (the title picks by a G-buffer flag). The sky's light about the strand (the plane square to
  it), in the strand's colour; the title's hair lighting has no sheen of
  the sky's own (its ambient is a cube map read at a level of
  `0.65 + 0.35 beta`, not ported), so the old sheen along R's cone is
  gone. A grown strand whose style's rows resolve takes its colour row's
  band at its share along; elsewhere the colour runs from 0.72 at the
  root to 1.08 toward the tip, each strand its own brightness: a
  stand-in. The title's is its colour atlas's ramp (the style's row, the
  band of the strand's type, along `t`) times `mix(1, tint, strength ×
  root.a)` (the tint, below, left out: 1),
  the tint read off a palette ramp texture at the root map's green and
  blended across up to three rows by its red and blue, the root map read
  at the strand's root coordinates (`groom::atlas::palette_tint`,
  `tinted`); neither atlas, nor the record, nor which root map and ramp
  a groom takes is found in the dump. Their real source for a character
  is its appearance bag, per component, not position (the evaluator's
  feed 64: a hair component names a colour record, two ARGB colours, a
  translucency and a texture, in `data.rpf`'s root payloads, and a
  bedding record of four scalp textures); the bag is read now
  (*Outfits and appearance*): its colour set picks the colour row; its
  bedding is read but not painted (its mask's projection is not read).
  The flat,
  radial strands of a crown's whorl seen from behind took the old
  shading's highlight as a pale disc; as fibres they take a band
  across the crown.
  **Coverage**: the default style is the first of the preferred ones (the
  rules above, as a ranking: `groom::preferred_styles`) whose grooms'
  guide roots come within 2 cm of 80% of the worn head's scalp points
  (its points more than 5 cm over the head bone, the face left out;
  `groom::scalp_coverage`), else of the first 24 the one that covers
  most: the length rule alone chose styles whose top left strips of the
  crown bare.
  **Strands** in the Characters panel steps through the styles whose
  grooms together cover the head (`groom::fits_head`), densest first,
  with a switch per layer and one for the curls; none draws the shell
  and its cards as before. The default for the hair drawable worn: the
  style whose hang (how far below the head bone it reaches) ranks among
  the fitting styles as the drawable's length class (`_l02_`: 2 of
  1-8) does among those that curl as its name says (`curly`, `wavy`,
  `coily`, an afro; `straight`), the densest in that eighth; without a
  class, the densest of them (a guess). The strands are grown as the title's programs grow
  them, in the rest pose: roots as the interpolation programs place
  them (`groom::Roots::Title`). A groom has **two sets of strands**, each
  grown by its own dispatch of `CS_InterpolateStrands`: their whole
  counts are the root's +0xd0 and +0xd4, and the title draws each count
  times the drawn share (the instance record's +0x5c: +268 and +260 of
  the 336-byte record equal the counts times the share for all 127
  records of a captured frame). The first set's count is the sum of the
  triangles' first bytes (word at +0x48, byte 0; every groom checked),
  the second's the sum of their second bytes, which are the triangle's
  third byte times its guides' first bytes (+0x00 byte 0), times 1 to 3.
  Per strand up to four tries, each a scalp triangle by a hash and a
  place on it at weights `(1 - sqrt r1, sqrt r1 (1 - r2), sqrt r1 r2)`,
  kept where a random number falls under the root's weight over the
  groom's mean: the triangle's first byte in the first set, its third
  byte (at least 1) times the blend of its guides' first bytes in the
  second. The programs divide by a dispatch constant that is the drawn
  share times that mean (5.649 against 5.646 for the protagonist's main
  groom's first set, 2.4069 against 2.4064 for its second, 14.468
  against 14.47 for her ponytail's tail) and multiply the weight by the
  share, so the share cancels. No guide's density byte is read (the
  earlier density term, its 0.4 floor and its divisor are gone). A
  strand all four of whose tries fail is not grown. **The second set's
  lift** (`groom/lift.rs`, read from the second set's programs): a
  second-set strand, the blend of its guides as any, is moved off it
  across its scalp triangle's plane: by the blend of its guides' byte 1
  (millimetres), times one of the program's 64 scattered offsets (its
  own constant words: points spread as a normal distribution of
  deviation 0.565 a side; here 64 such points from a hash, the table not
  reproduced), along the direction square to the strand's first segment
  and to the triangle's normal and the one square to both; each point
  by that offset times `1 - b/255`, `b` the groom's sixteen profile
  bytes at +0x90 read at the point's share of the strand's length. Every
  one of the 20,010 grooms has a lift (most 3 to 8 mm), and 16,443 a
  second set. Without it a groom whose triangles are locks (three guides
  from a 2 mm triangle meeting at one tip: fr1's wavy lob's `top`, 62
  triangles, 3,294 second-set strands) grew each lock as a flat fan
  between its guides: the few dozen 5 mm ribbons with scalp between. Not
  ported: the instance's taper of the offset along the strand (its
  record's +280), the program's walk from point to point that keeps the
  strand's length, and its own way of picking the triangle (a modulo
  over the triangle's third byte; here the first set's hash). The dense
  counts spread their roots by area times the guides' mean density
  instead.
  Each strand the
  blend of its triangle's three guides by the root's barycentric
  weights (`CS_InterpolateStrands`), and nothing else for a groom
  without curls: no stray sideways at the tip as before (the title has
  none), so neighbouring strands run together as the guides do; then,
  for a styled groom, the
  **styling pass** (`CS_InterpolateStrandStyle`): the groom's curls
  (offset +0x20: each a box across the strand and samples of the place
  across it and the share of the strand's length the point lands at)
  are swept along the strand, one curl per strand (by its guides'
  cumulative curl weights at offset +0x28, blended by the root's place,
  as the strand type is picked: how many fall under a random number,
  modulo the curls; nearly every styled groom has one curl and weights
  of 255), mirrored or not (a random bit, except in frame mode 1), in a
  frame turned about the strand by the
  blend of its three guides' turns by the root's weights (offset +0x24,
  bytes at `2 pi / 255` a step from `-pi`, as the interpolation program
  blends them), so a curly strand winds and is shorter than its guides.
  The frame starts by the groom's frame mode (the low three bits of
  +0x50, as the interpolation program reads them): mode 0 (about a
  third of the styled grooms) the scalp triangle's first edge, from its
  first guide's root to its second's, so every strand of a triangle
  curls in the same plane; modes 2 and 3 one of 64 directions in the
  triangle's plane picked by the strand's random number; mode 1 a
  direction the program works out from the strand (not ported: a random
  one about the root's tangent stands in). It is made square to each
  point's tangent and turned by those angles (the program's table of 64
  directions is not given, so evenly
  spaced, inferred). Each offset's radius is pulled toward 0.8 mm by
  `min(1 - k/3, strength)`: the strength the instance record's +328 byte
  over 255 (its writer not found; 255 on every captured instance, so 1),
  `k` a per-point envelope of two bits whose source value is not traced
  (0, inferred). Not ported: the simulation (`CS_PreSkinSimGuides` and
  the solver). **Widths** are the title's, in metres
  (`groom::atlas`): its width atlas (64 × 320 floats: per row four
  bands, one per strand type, of sixteen widths from root to tip, read
  between the samples about `15 t`) at the groom's row (the instance
  record's +132), over the share of the groom's strands drawn. The
  atlases (width; colour, 64 × 150 sRGB; property, 64 × 128) are built
  while the title runs: no texture database holds a texture of their
  sizes and formats, no groom image holds their rows, and the 336-byte
  instance record that picks a groom's rows is written by variation
  data not found. A head groom whose style's property row resolves
  takes that row's widths (below); else a fallback row (inferred):
  one profile through the medians of the title's head rows in a
  captured frame, 0.134 mm at the root, 0.200 mm a third of the way
  down, 0.095 mm at the tip; brows and lashes a constant 0.2 mm, fur
  0.6 mm (the atlas has constant rows of 0.5, 0.6 and 1 mm, taken to be
  fur's and whiskers'). The strand's type (two bits, its band) is how
  many of the blend of its three guides' cumulative type weights (the
  table at +0x0c, four bytes a guide, the first three rising, the fourth
  255) fall under a random number of the strand, as the interpolation
  program picks it (feed 68, A3); by the random number alone where a
  groom has no table. Each strand's length is cut at random twice
  (+0x64, +0x68: a pair of half floats each, amount and floor; the
  strand keeps `1 - amount (1 - lerp(floor, 1, u))`, no cut where the
  amount is 0, as in most grooms), its points spread over what is left.
  The groom's seed (+0x80) times 658,489 is mixed into every strand's
  random numbers. The root's lift is the second set's only (above);
  the first set's programs read neither byte 1 nor the +0x90 profile.
  **Where the rows come from** (feeds 69, 71, 72; `groom::bands`,
  `groom::library`): the atlas rows are byte copies of band objects,
  four to a row (one per strand type), named by the hair's colour set
  and property set (a hash and four band hashes), one row per live set;
  a colour band's sixteen sRGB texels at +0xa4, a property band's at
  +0x154 (R roughness, G binormal roughness, B translucency, A the
  width's profile) with its widest width in metres at +0x04. The bands
  and sets are built when the title starts, from four binary XML files
  (`RBF0`, `vg_game::rbf`) at the root of `packs.rpf`
  (`packs/base/secondary_motion/material_databases/hair_color_database`,
  `…hair_color_presets_database`, `…hair_material_database`,
  `…hair_material_presets_database`), each a list of items named by a
  `UniqueName` string and keyed by that name's one-at-a-time hash in
  lower case. They are ciphered in the archive, so they are read once
  through the native table (`VG_RPF9_WORKSPACE`) and kept in the cache
  folder. A colour band holds four RGB keys and a curve, a property band
  the thickness, roughness, binormal roughness and translucency (each 1
  where absent) and a curve each; a set four band names. The bake, as
  measured by rebuilding the live objects: sixteen samples at `t = i /
  15`, each the curve's y where its x is `t` (a three-segment cubic
  Bezier of ten points; the first point's y before its x; in the first
  segment whose x passes `t`, the last crossing); colour, the keys at
  0, 1/3, 2/3 and 1 blended piecewise under a power of 2.4 (not the sRGB
  curve), alpha 255; property, each channel its scale times its curve,
  A the thickness curve alone; to the nearest byte. Measured on the
  dump against the live objects (the evaluator's memory dump, a local
  check): 479 of 484 colour bands and 233 of 233 property bands rebuild
  within 1, the protagonist's colour row exactly and property row
  within 1; the five colour bands off are curves whose x turns back
  across a sample (the root rule there is inferred). A style's sets hang
  on its hair drawable's name (its asset key) in the hair pack's own
  `#mt` metadata (root struct `1edee47e`, its first map, records of 56
  bytes whose properties `86a7e2f6` and `3938f375` are the property set
  and the default colour set); the worn colour set is the hair item's
  `f7b14eb8` in the outfit worn (*Outfits and appearance*), in place of
  the default where the library holds it (`Library::rows(name, worn)`),
  and only for the hair drawable the outfit's items name: another style
  put in the hair slot keeps its own default (`assembled/hair.rs`,
  `worn_colour_of`; the protagonist's first outfit, a buzz cut, names
  a near-black set, which had coloured every style; in the
  captured frame she wears `hairponytail 001` in its default
  `0e79beff`, a brown, colour row 26 and property row 100 of the
  atlases). The male player has his own set; with no outfit worn,
  the default. Where both rows
  resolve the strands carry them to the pixel program in a 16 × 8
  texture in the material's packed slot (`hair::rows_texture`), the
  strand's type in its second colour stream and the visibility buffer.
  The width row's sources, in order: where a groom's page root has
  +0x25 bit 1 set, its sixteen bytes at +0x110 times the half at +0xf0
  over 255, clamped to 1e-6 to 0.0255 m, in every band
  (`bands::page_width`); the property row's thickness times each band's
  A over 255, clamped alike; the fallback row. The instance
  record's +144, read before as palette rows, holds a half that varies
  like a distance each frame: nothing tints by it. The groom points' fourth half
  float, read before as the width's profile, is kept and not read. The
  record's reader is there for data that has it (`atlas::Record`, its
  offsets as named constants, every byte kept). The strands are drawn as
  the strand drawing program (`VS_HairStrandGeometry`) draws them: two
  vertices per strand point, both on the strand, moved across it by half
  its width in the vertex program, square to the strand and to the line
  to the eye (to the sun into a shadow map), the ribbon's normal toward
  the eye; v where the point reads its rows, in the hair's family and
  tint. **The rows' ramp**: the width, colour and property rows are read
  at `sat(length from the root × 1 / ramp)` where bit 2 of the root's
  byte at +0x24 is clear, the ramp a half float at +0xe8 (0.1 m for most
  grooms: the row's tip sample from 10 cm down), else at the share `t`
  of the strand (the record's +0x80 bit 0 and the high half of +0x5c
  copy the two for all 127 records; `groom::Strand::along`). **The
  footprint**: a strand is drawn no narrower than its footprint at its
  distance, two pixels (the clip `w` there times twice the pixel's
  height at a unit of `w`, clamped to 1e-6 to 0.01 m: the program's
  constant, the high half of `user_data[12]` over 256, gave 0.001234 m a
  metre away, twice the frame's pixel at its projection), and covers
  the share of that its own width is, `sat(width / footprint) × (1 + boost × 720/255 / screen
  height)` (the boost is the record's byte: none here). **The
  visibility buffer** (`gpu/hair_vis.rs`, `draw/hair.rs`, `hair.wgsl`
  `fs_hair_vis`/`fs_hair_resolve`), as the title draws hair
  (`PS_HairStrandVBuffer`, `hair_resolve`): the strands are drawn once,
  single-sampled, with no colour and no sample mask, into a pair of
  32-bit words and a depth, a pixel kept where its coverage passes
  interleaved gradient noise, `fract(52.982918 × fract(0.06711056 x +
  0.00583715 y))`, its pixel moved by 5.588238 times `(strand + 37 +
  frame) mod 64`, inside the record's quad mask (+140 byte 3; all four
  quads, as the protagonist's record has it). Then one fullscreen draw per grown part in the
  colour pass shades each kept pixel once and writes its depth, so the
  four samples' depth test lays it into the scene. The title's words hold
  the strand's instance and segment and the program reads its points
  back; this renderer's points are in the model's vertex buffer, which a
  pixel program cannot read, so the words hold what shading needs: the
  direction (octahedral, two 16-bit halves), the part's slot, the
  strand's number, its type and the share along it (deviation). The title moves
  the noise every frame and averages the frames in its temporal filter
  and then blurs its picture where there is hair (`VS_TiledHairBlur`,
  `PS_SingleDrawBlurLow`, after its temporal filter; the evaluator's
  feed 68, A4). This renderer has no temporal filter. Without one the
  noise stood still and a strand read as scattered dots: at 0.75 m a
  strand's 0.1 to 0.24 mm against its 0.9 mm footprint is a coverage of
  0.11 to 0.26, one pixel in four to nine of its ribbon. So the hair has
  an average of its own (inferred, a stand-in for the filter, whose
  weights are not read): the noise moves with the frame, and after the
  colour pass (`draw/hair.rs`, `blur_grown`; `hair.wgsl`,
  `fs_hair_blur`) each pixel near the hair is mixed into the frames
  before it while the view, its strands and their placing stand still
  (weight one over the frames averaged, at least one in 64, the noise's
  cycle; anything else changing starts it again, so a moving view
  shimmers as the title's would before its filter), the average kept
  for the next frame. Then each pixel with a hair pixel among its eight
  neighbours or itself takes a 3 × 3 Gaussian of that average along the
  screen's axes (1 at
  the centre, `w` on the edges, `w^2` at the corners, `w =
  2^(-0.7213475 / sigma^2)`), with no depth test, as the title's; its
  sigma, two per-draw values lerped by the hair's projected size, is not
  found: 1 pixel (inferred). Cards and
  every other strands look go the old way. **Levels**: four images per
  groom are kept by the title (finest, then 0.61, 0.39 and 0.23 of the
  guides; `groom::Entry::coarser_items`), drawn by the program's level
  and the share of strands drawn, which widens the strands kept. Here
  the coarser images are grown with that share and drawn past 1.5, 3
  and 6 m (inferred; the title's switch distances are per-draw values
  not found), in an orbit too. **Shadows**: grown strands cast by
  depth alone, no fragment program: every other strand (its column's
  parity) casts, its vertices meeting off the map otherwise, at least
  1.2 mm wide (the title casts where noise falls under twice a
  per-groom opacity, not found). The vertex layout is the scene's own (`assembled/hair.rs`,
  `facing_ribbons`; `scene.wgsl`, `facing_strand`): the strand's
  direction in the normal, the signed half width in the second
  coordinates' first and the strand's own width in their second, the
  strand's number (to 4,096) in the first coordinates, -1 in the layer
  share as the mark. The strands follow the pose
  by their guides' skin (above). Male body types have hair now.
- **No texture variations**: a garment's material has no colour texture.
  Its `ped_standard_muv` program (as read from the title's pixel
  programs) samples four slots: the first map's red as an index (63
  steps) into per-character entries of colours and coordinate
  transforms that are not among the plain payloads, a normal map, a
  packed map and a fourth; and for many garments (a pair of jeans, the
  `fb1` thigh boots) none of the four is in any texture database. Each
  slot has a colour picker instead (denim for legs, dark leather for
  shoes at first). Garments are layered: where an outer garment's mesh
  and an inner one's pass through each other the outer is drawn (shoes,
  then what is worn on the body, then jackets and hats; 6 mm a layer):
  the blue patches on `fb1`'s jeans were the thigh-high boots' shafts
  showing through the slim jeans in the shoes' blue, and the "flat blue
  boots" were boots none of whose textures is in a database, drawn in
  that tint.
- **Where a garment's textures come from** (`vg_content::wardrobe`).
  A garment drawable such as a pair of jeans or boots names one
  stand-in texture (the checker `givemechecker`) in each of its texture
  slots; the real ones are chosen while the title runs, from the
  archive's plain metadata. That metadata comes in two containers with
  the same structs: `PSIN` payloads (`vg_game::pso`: a schema section
  `LSCH` and blocks; a reference is a block number in its low 20 bits
  and an offset) and page directories (`schema.rs`). The characters'
  archive holds asset databases (maps keyed by 64-bit asset keys:
  `drawables` with `properties` of tag words such as `pants`, `jeans`,
  `slim`; `normals`; `materials` naming two textures), a catalogue of
  items and their variants, and catalogue variants in page directories;
  a variant's `Asset` has `Drawable`, `Albedo`, `Normal` and `Material`
  keys. An asset key is the hash of the asset's name, read in the
  title's executable: MurmurHash3 (x64, 128 bits, seed 0) of the name
  lower-cased with `\` as `/`, the low half, with only the low byte of
  the length mixed in at the end. A texture database's id is the same
  hash of the texture's name, so the variant's keys are texture ids.
  What they hold (looked at on a dump): the `Normal` is the garment's
  normal map (BC5 or BC1, 512 or 1024 a side), drawn; the `Albedo` of a
  layered garment (shader `ped_standard_muv`: jeans, boots, the
  jumpsuits) is in pure colours (green, orange, blue), or one black
  texture 2,698 variants share, so it is not drawn as a colour: the
  characters' pixel program (`PS_DeferredPedTexturedNC`, traced) reads
  it as the coordinates of a tint palette and replaces it by the
  palette's colour: green the column, the rows three bytes of the draw
  (a point sample; the second row's texel blended in by red, the third's
  by blue, a byte of 255 none), then lays a draw's fabric layers over it
  (128-byte records built from a library of patterns, colourways, tiles
  and colours in `data.rpf`, picked by catalogue items' properties: the
  items that have them are hair, brows and lashes; not drawn yet). The
  palette and its rows are the catalogue item's: a `Palette` (the hash
  of a texture's name in the shared dictionaries, `ped_tint_generic_clean`
  and the like, 64 by 256 texels, each row a ramp) and the three bytes
  after it, taken from the first of the item and its parents (an item's
  key at +0, its parent's at +4) that names one, as the title resolves a
  worn variant (read in its executable). Rows all 0 (`fb1`'s jeans and
  boots, the boiler suit: `ped_tint_generic_clean` row 0, a neutral ramp
  that comes out near black) are taken as not authored, the rows being
  picked per character while the title runs: such a garment keeps the
  slot's colour. A row can be picked per slot in place of the
  catalogue's (the slot's row field, step `prow:<slot>:<row>[:<row>:<row>]`);
  `fb1`'s jeans at row 119 of their palette are navy denim.
  The albedo database's own `tintpalette` (`proxytint_palette`) is used
  only where the catalogue names none. Not found: the orange and the
  lettering of the protagonist's prison suit (its stand-in, a boiler
  suit, has the black albedo and row 0: drawn in the slot's colour); other garments' albedo is their colour (a camo
  vest's print, wood, a chain). Measured on a dump: 98.6% of the asset
  databases' drawable keys are keys of drawable names the images state;
  the characters' archive gives variants for 6,224 drawables (2,170 from
  the payload catalogue, the rest from page directories, some of which
  are read whole as their page maps do not read) and reads in about 0.8
  s, when a character is first dressed. `data.rpf` also holds a second
  library of fabrics (some 8,000 records of `tiletint` colours,
  `sheencolor`, `tilescale`, `tilerotation`, `tilemetallic`, tile
  textures, translucency profiles): the title builds blocks of eight
  layers of these for layered materials (read in its executable), not
  the layers of the program above; not drawn yet.
- **Head blends and overlays**: no parent heads or overlay textures
  were found among the parts; not offered.
- **Props** (hats, glasses, watches) are ordinary parts here, stored in
  place like the rest; no anchor bones are needed.
- **Cloth**: the garments drawn are the ordinary drawables; none needs
  simulating to be seen.

Counted (names read at run time): **vehicles** 337, with wheels placed
275 (the rest: boats, aircraft, trains, a few without wheel bones),
10,485 parts (most `dmg`, `exhaust`, `roof`, `bumf`, `tb`, `skirt`,
`bumr`, `spoiler`), 479 rims and 48 tyres; **weapons** 72, 47 with
attachments joined (the rest single models: knives, grenades, kits),
68 shared attachments; **characters** 330 (12 body types and 318 named
characters), all with the whole skeleton, and **animals** 268. The body
types `mr1` and `fr1` have the most parts per slot (`mr1`: 632 heads,
215 hair stand-ins, 138 tops, 70 jackets, 122 legs, 94 shoes, 57 hats,
70 glasses; `fr1`: 496, 255, 218, 50, 164, 114, 47, 64); the others a
few (`mb1` 29 heads, 11 tops, 11 legs; `mk1` a head, three tops, two
legs).

**Paint and tints.** A vehicle's material that names a colour texture
no database holds is its paint: the most named such id the primary
colour, the others the secondary (a guess), each a picker. Checked
since the archives' texture dictionaries are read: on the ambulance,
the `akane` and the `allander` the paint ids (the checker stand-in and
two others) are found in no dictionary either, own or shared, so they
stay paint. A vehicle's
material with no texture at all is glass (the windows and lamp covers
looked at have none). A weapon's `weapon` shader takes the finish's
colour; a character's skin without a colour texture the skin tone,
cloth its slot's colour; an animal's untextured parts the fur's.

**Read better on the way** (every view gains): a meshlet group's count
is the low 16 bits of its first word; bits 16 to 28 carry flags on
some groups (`0xe02a_0003` for three meshlets), which read as millions
of meshlets before: a vehicle's doors, bonnet and part of its body
(7 of the 30 geometries of one `_hi`) did not read. Bone names are
packed text, not aligned, and most were missing. The skeleton's
chaining was right (each bone's turn and place to its parent's; the
bone record repeats the parent at +0x46): what drew as a tangle were
the lines from a vehicle's root and body shell to the hundred-odd
bones hung straight from them; links from a root or from a bone with
more than six children are left out now, the dots mark every bone.
A head's stored normals agree with its faces within 30 degrees on a
third of its triangles (a garment's on nineteen in twenty): an
assembly takes the faces' normals for such a mesh, and no vertex
colours as occlusion (on a head they hold something else).

**Controls.** Vehicles: the paint and second colour, lights on, dirt,
rim and tyre (a list with previous and next), the wheel radius, the
parts by slot. Weapons: the finish, sights lit, per attachment point a
list (none, its own, the shared that fit) with previous and next.
Characters: the outfit worn (the catalogue's, previous and next), the
skin tone and the hair tint, per slot a drawable and a variant with
previous and next and a colour; an animal's fur. The side
lists the pieces with their shaders and the family each is shaded as.
Decoded textures are kept between assemblies up to 384 MiB (their
bases where they are uploaded as stored, else pixels at 1,024 texels a
side), the least recently used dropped first.

**The self-test**: `--smoke models,assembled,<steps>`: `vehicle`,
`weapon`, `ped` (the kind); `pick:<name>` or `pick:#<n>`;
`random[:<seed>]`; vehicles `rim:<name|#n|none>`, `tyre:...`,
`vpart:<name>`, `paint:<rrggbb>[:<rrggbb>]`, `radius:<m>`, `lights`,
`dirt:<0-1>`, `preset:<n>` (the n-th colour preset, from 0), the
exhaust's `engine:on|off`, `throttle:<0-1>`, `backfire`, `nitrous`,
`misfire`, `air:<degrees>`, `damage:<0-5000>`, `exhaust-info:<NAME>`,
`freeze:<ms>|off`, `wait:<seconds>` (see "Vehicles' effects"); weapons `fit:<slot>:<name|#n|none>`; characters
`slot:<slot>:<#drawable|name|none>[:<#variant|words>]` (a name: a part
of the drawable's label, `fullbodyboilersuit 003`), `tint:<slot>:<rrggbb>`,
`skin:<rrggbb>`, `hair:<rrggbb>`, `outfit:<#n|none|first>` (the n-th
outfit offered, from 0; none; the one worn at first), `stance:relaxed|bind|clip<n>` (the n-th
idle offered), `dress:on|off`, `prow:<slot>:<row>[:<row>:<row>]|none` (the rows of the garment's tint palette), `style:<n|item<n>|none|default>` (the n-th style that fits the head, from 0; or the one with a groom at that item), `layer:<k>:off|on`, `curls:off|on`;
the view `alod:high|low`, `abones`,
`aflat`, `aturntable`, `abg:<0-3>` (the backdrop), `aturn:<degrees>`,
`atilt:<degrees>`, `acloser:<share>`, `ahead[:<m>]` (the head, from that far), `simple`, `studio`,
`aexport:<folder>`, `snap:<name>` (a picture). For example `vicegripz gui <dir> --open
<dir>/levels.rpf --smoke models,assembled,weapon,pick:<weapon>,fit:muzzle:<suppressor>
--screenshot <png>`. `VG_PIECES=<file>` appends where each model an
assembly reads lies (its archive, item and drawable), a line each, for
looking into its records (outside the repository). Measured: the window with an assembly open stays
under 0.95 GB of its own memory (anonymous resident), about 1.2 to 3 GB
resident with the archives' mapped pages.

## Animation clips

`anim.rpf` holds two kinds of memory image. 22,823 have a page directory
(their types are described in them: the move network's data, not read
here); **61,508 are clip dictionaries**, images of one or two system
pages and no graphics, without a directory (`vg_content::anim`). A
dictionary is told by its root: a string at +0x38 (16 bytes: a
pointer, a length and a capacity, or up to 15 characters in place when
the top bit of the last byte is set) whose hash in lower case is the
word at +0x68. `vicegripz clips <anim.rpf>` lists them (one pass of a
minute and a half over the archive's images, kept in the cache folder
as `anim.rpf-<fingerprint>.clips`, a line per dictionary: its item and
name), `--filter <text>` with their clips, `--clip <dictionary>/<clip>`
a clip's animations with checks.

- **The dictionary**: +0x48 a map of its clips (a pointer to its
  buckets and their number; each bucket a chain of entries `{u64 key,
  value, next}`), +0x70 its animation packs (their animations are
  reached through the clips).
- **A clip** (+0x20 a small number; one whose +0x20 is a pointer blends
  other clips or matches motions and is not played here): +0x28 its name
  (`pack:/<name>.clip`), +0x68 a pointer to the list of animations it
  plays (0x38 bytes each: the animation, then at +0x28 and +0x2c the
  window of it played in seconds and at +0x30 the rate), +0x78 its
  duration. Animation time is the window's start plus clip time times
  the rate; the animations of one clip cover different bones at their
  own frame rates (30, 15, 10 a second in one idle).
- **An animation**: +0x24 its frames, +0x28 its duration, +0x50 an array
  of its sequences, +0x60 its tracks (12 bytes: the hash of the bone's
  name in lower case, the hash of the kind's name, the format: 0 a
  quaternion, 2 a vector, 4 a number). The kinds a pose takes are
  `bonerotation` and `bonetranslation`; bone 0 is the whole body's
  motion over the ground (left out).
- **A sequence** (`anim/sequence.rs`): a run of frames, consecutive ones
  sharing a frame. A 0x20-byte header (+0x04 the data's length, +0x0c
  where the frame data starts, +0x16 its frames, +0x18 bytes a frame,
  +0x1e the 11 kinds of channel), then the channels' definitions kind by
  kind, the frame data (a row of bits a frame, lowest first), sixteen-bit
  counts of the channels of each kind and per kind a list naming each
  channel's track and component (`track << 2 | component`, padded to
  four). The kinds: 0 a constant quaternion by its x, y and z; 1 a
  constant vector; 2 a constant; 3 a float a frame; 4 a number of some
  bits a frame times a step plus an offset; 5 an index a frame into a
  table of such numbers; 7 a quaternion component made as the positive
  root of one minus the squares of the three stored around it; 8 a
  quaternion stored whole; 10 numbers coded by their second differences:
  per chunk of 64 frames a start value, per group of eight differences
  a width in unary, the differences in eight interleaved lanes at the
  channel's end, each zigzag coded, added to a speed that is added to
  the value (the speed starts at rest in each chunk).

Checked on the data: every quaternion of Lucia's standing idle comes
out a unit one within 1.2e-7 over its 984 frames; the clip values are
local turns and places in the skeleton's own convention (the posed
figure keeps its bone lengths). The bone hashes are those of the
skeleton's names (`skel_pelvis`). The format was read against the
facts another project's notes on the same files give (offsets, kinds),
and written here from them, checked frame by frame on the data.

## Faces in motion

A face moves by its clips through rig programs, not by bones a clip
sets (`vg_content::anim::rig`, the window's side in
`gui/models/assembled/face.rs`).

- **Face clips** are dictionaries of their own (`face@face_human@<who>@...`:
  `moods@base`, `moods@layering`, `faceposes`, `oneshots`, `items@...`
  for the story players, named characters and the generic sets of each
  sex and age; `gen_male@blinks` the only adults' blinks). Their tracks
  are some ninety controls of the kind `facialtranslation` (one number,
  or a pair), three `genericcontrol` and one `generictranslation`, by
  the hashes of the controls' names; no track names a bone. A blink
  takes two controls from 0.1 to -1 and back in a quarter of a second.
- **The detailed head is not skinned to the face's bones**: its skin
  is the head's, neck's, ears', chin's and cheeks' and the teeth's
  bones. Where it owns a face network, its expressions come from that
  (`.#cg` and `.#cgc`, fed from the clips' controls through a compute
  scheme's formula: *Faces by their network*).
- **The coarser heads are**: the head's second level (and its lowest)
  is skinned to the face rig's `FB_Retargeting_*` bones (jaw, lips,
  cheeks, nose, brows, lids), which the eyes' drawable carries in its
  own skeleton under `FB_RetargetingRoot`, in the head bone's frame.
- **Rig programs** move those bones. The animation archive's rig
  dictionaries (images whose root holds `RIG\x02` at +0x70; four, of
  vehicles, props, weapons, garments and faces) hold small register
  programs each followed by its name;
  `ped/human/<sex>/facial/LOD0_Face_Shapes_<Sex>` (lips, cheeks, nose)
  and `LOD3_Face_Shapes_<Sex>` (jaw, mouth, brows, lids) read the face
  clips' controls and write the bones' turns and places: a control
  clamped and remapped to a weight, a bone's place offset and its turn
  turned by the weight times a stored pose. The format is in
  `anim/rig.rs`. Checked on the data: at rest they give the bones' bind
  turns and places (the ones the body clips that carry face bones hold
  constant), and the blink's controls turn each lid 45 degrees and
  bring the upper lid down 8 mm over the eyeball.

- **Facial layering** says what a face plays together and when: a
  plain metadata payload of the animation archive (ciphered in the dump
  surveyed, so read through the native tables' reader; root members
  `facialBlinkData`, `facialLayerSets`; `vg_content::anim::facial`).
  Each of its 695 layer sets has four layers (`Layers`), each a clip set
  and a clip (`ClipSetId`, `ClipId`), the wait between plays
  (`MinIntervalTime`, `MaxIntervalTime`, seconds), the rate
  (`randomRateRange`), the weight (`randomWeightRange`) and blend
  times. The first layer of a mood's set is the mood's base clip; the
  second and third play layering clips from clip sets defined outside
  this payload (not read yet; *Faces that talk*);
  the last plays the blink clip set, whose clips are `gm_full_01` and
  `gm_half_01`: 1 to 6 seconds between blinks at 0.8 to 1.2 times their
  speed for the female protagonist's `lu_normal_base_01` (0.75 to 1.1
  for the male's `ja_normal_base_01`; 0.1 to 4 seconds for the
  `_normal_base_02` moods). How the payload stores maps and arrays is in
  `anim/facial.rs`.

In the window (**Face moves**, on at first): a character plays the
`normal` mood of its own face set (a named character's; a story
player's the named set of its sex, one whose name also names a
`mega_<sex>_character@<who>@` dictionary; else `gen_<sex>`) over time,
through both programs of its sex, and blinks as its mood's layer set
says: a clip of the blink clip set at random, at a rate in its range,
after a wait in its range, laid over the mood by how far it moves each
control from its first frame (the layers' blend times are not applied),
and plays the layering clips of the second and third layers the same
way once their clip sets are found (*Faces that talk*).
The face is skinned and sent again at 30 frames a second when it
changed. *Coarse* (the title's own) draws the head's coarser level,
skinned to the face rig as stored, in the detailed head's place;
*Detailed* keeps the detailed head with a **derived skin**: each of its
points within a centimetre of the coarser head's surface where that
weighs on a face bone takes the skin of that nearest point
(`vg_content::face::carry_skin`), not the title's (its detailed head
moves by the learned model). The eye cap (2 cm) and the brows' and
lashes' strands (each by its root) take the coarser head's skin the
same way, so lids, lashes and brows move together. Self-test steps:
`face:on|off|<seconds>` (held that far into the mood; a self-test holds
the face at 0 and without blinks unless told), `blink:<0..1>|off|live`
(held that share through the first blink clip), `facemesh:detailed|coarse`.

## Faces that talk

Every spoken line carries its own face clip **inside its audio stream**
(`vg_content::speech`; the tag in `vg_game::adat`): the stream's tag
0x5C is a memory image, so lip sync needs no other file.

- **The tag**: `RSC8`, a version word (0x1F41), the bytes after that
  word, a word 1 (one segment, inferred), then the system segment of a
  clip dictionary, pointers based at 0x5000_0000. The dictionary (named
  for the line, its +0x68 the name's hash) holds one clip
  (`pack:/<line>.clip`) of **kind 1**: its +0x20 is 1, its +0x68 points
  straight at the animation (not at a list, as the animation archive's
  clips do), +0x90 and +0x94 the window played and +0x98 the rate (1);
  its duration at +0x78 is 0, so the clip lasts the window over the rate.
- **The animation**: as the animation archive's, at 60 frames a second,
  one sequence, 90 `facialtranslation` tracks (80 numbers and 10 pairs;
  88 in a few lines): the controls the face clips of the moods and blinks
  set, so the same rig programs move the face. It is the whole face as
  performed (lids, brows, eyes, jaw, lips), not visemes.
- **The join**: a dialogue stream's id is the hash of the line's name in
  lower case, its low 29 bits; the dictionary keeps the whole hash. The
  vocal efforts' streams (pain, exertion, laughs) carry clips too, but
  their ids are not their lines' hashes.
- **Timing**: the clip starts with the sound and runs on past it: 0.40
  to 0.42 s longer than the sound in 85% of the streams sampled (a
  bank in 40 of the 884 that carry clips: 11,994 clips), 0.06, 0.15 or
  0.43 to 0.57 s in some banks. A dialogue line's tail is not played:
  its slot blends out when the sound ends (below).
- **Other tags of a spoken stream**: 0xB2 a loudness envelope, (u32
  sample, f32 decibels) pairs every 4,800 samples (`adat::loudness`);
  0xBD two 16-byte markers (a hash and a number each; not read).

Measured on the dump surveyed: 884 of `audio.rpf`'s 7,162 banks carry
face clips, 414,181 streams in all; of the sample above, 28 of 12,022
streams with sound carry none, every clip reads, 11,847 join by name,
449 have `VisemeContinuePostAudio` set (the vocal efforts' and a few
lines'), 11,769 carry a lead time (`0xaaa6af06`, 0.0833 or 0.1667 s),
and 225 animate 88 tracks rather than 90.

`vicegripz list <audio.rpf> --streams <bank>` says, per stream, its face
clip's length, how much longer than its sound it is, its controls and
frames a second and the line's name.

- **Properties of the clip** (`anim::properties`; read off the clips: the
  clip's +0x48 points at a list, +0x18 its count, +0x20 the offset of its
  0x48-byte entries; an entry has two attribute arrays at +0x10 and
  +0x20, each a count, a capacity and an offset, and its name's hash at
  +0x40; an attribute is its name's hash, a u16 type (1 float, 2
  integer, 3 flag, 12 hash), 0xffff and its value): every clip has its
  frame rate (60) and a time (0.1667 s for dialogue, 0.0833 for efforts)
  under names not recovered; the vocal efforts' also
  `VisemeContinuePostAudio` (`Value`, set) and `FacialFilter` (`FilterId`).

How the title lays a line over the face (from its executable, as the
evaluator read it; `gui/models/assembled/speech.rs`, a function per
rule): speech plays in a face slot of its own over the mood, its
layering clips and its blinks, which keep running; it overrides the
tracks its `FacialFilter` passes, or all its clip's tracks without one
(the dialogue clips); when the sound ends, a clip whose
`VisemeContinuePostAudio` is set plays out its tail, any other is
blended out over 0.33 s (the default blend-out). Not done: the filters
themselves (not read: a clip with one overrides every track), the face
parameters' exponential ease back after the slot stops, and mood
requests by priority (`FaceMood`: the viewer plays one mood).

In the window, the Characters panel's **Speech** section (closed at
first; opening it reads the banks' headers, a few seconds) picks a
dialogue bank (by its item in the scan) and one of its lines by name;
**Say** plays the line on the audio output and moves the face by its
clip at the sound's own time: the player's position is the clip's
time, and after the sound ends the clock goes on from there. The slot
blends in over the clip's lead time (inferred) and out as above.
Self-test step: `speak:<bank item>:<#stream|line>[:<seconds>]` (held
that far into the line, sound paused there; without the seconds it
plays), `speak:off`.

**Layering clips**: the second and third layers of a mood's layer set
play clips of their clip sets (`face@face_human@<who>@moods@layering`:
`..._u` the upper face, `..._m` the mouth, ...) as the blinks play
theirs, each at random after a wait, at a rate and a weight drawn in the
layer's ranges (`randomWeightRange`), laid over the mood by how far a
clip moves each control from its first frame, times its weight (that
blend is inferred; the layers' blend times are not applied;
`gui/models/assembled/layers.rs`). Self-test step `layering:on|off` (a
self-test starts with them off). In the dump surveyed they do not play
yet: the facial layering's own clip set map holds only the blink sets,
and the layering layers' clip sets (`gm_normal_base_01`'s second and
third: 1 to 4 s at 0.4 to 1 of weight, 2 to 7 s at 0.3 to 0.5) are
defined in another `#mt` member of `anim.rpf`, the clip set manager's
9 MiB payload, whose members' names are not known (not read).

## Faces by their network

The detailed heads that own a face network (518 graphs in `packs.rpf`:
the named cutscene characters and both story players) move by it, on
top of the face rig: the title's per-vertex face motion, driven by the
same face controls the moods, blinks and spoken lines set
(`vg_content::face_network`, the window's side in
`gui/models/assembled/network.rs`; the evaluator's feed on facial
movement, the rig chain's steps 3 to 6). Each step in the title's order:

- **The members**: a head's `.#cg` (the face graph), `.#cgc` (its
  weights and index tables, from file +0xb0) and `.#fc` (its face
  set-up) carry its drawable's name, so the native table's 32-bit name
  hash is the head model's own; its compute schemes (`.#cps`, nested
  archive 56) and their formula graphs (`.#cg` and `.#cgc`, nested
  archive 40) the scheme's. They are listed once per archive through the
  native tables (`VG_RPF9_WORKSPACE`) and kept in the cache
  (`<archive>.face-members`). The `.#fc`'s structure is not decoded: the
  scheme taken is the first word of its `PSIN` data that names a scheme
  whose formula graph writes the face graph's input (inferred; the
  story players name two such schemes, of one program).
- **Slots** (`face_network::scheme`): a `.#cps` holds its hash (+0x10),
  its entries (+0x20, count +0x28: a control's hash and its track
  kind's), a `u16` slot per input (+0x30, count +0x38), a component
  count per input (+0x40), and its outputs (count +0x98, entries +0xa0,
  slots +0xb0, a type byte each +0xc0). The face schemes: 78
  `facialtranslation` controls in slots 0-77 (a pair feeds its first
  number), 4 parameters without slots, 75-77 named float parameters
  (kind `0x833288fb`, the engine's float parameter) in slots 82 on: 157
  or 159 slots. The parameters come from the ped's move network (not
  decoded): 0, so the formula's oscillator features stay off.
- **Formula** (`face_network::formula`): the formula graph's one op
  (type 0x4e) runs a program held in its `.#cgc`: half-float constants
  from +0, then a stream of 16-bit units from +0x50 (inputs, constants,
  sections, a fourth number; section k's start at unit 8 + k). A
  section is an entry count and entries, a marker each (0 an empty
  step; else an instruction at the next multiple of 8 units), an
  instruction byte-packed: opcode, destination, lane count, then each
  lane's operands. Opcodes: 2 store an output, 3-14 add, sub, mul, div
  (by the reciprocal), abs, neg, min, max, sin, cos, tan (the argument
  reduced to turns), sqrt; 1 a no-op. Values are one half-float array:
  inputs, constants (from the inputs rounded up to 4), temporaries (lane
  i of an instruction writes destination + 4i). It runs **step-major**:
  entry j of every section is one step. The story players' program: 87
  instructions in 12 steps, 437 features from 159 slots. Run in half
  floats as the title does: single precision would move the vertices by
  at most 0.002 mm more on the feed's line.
- **Graph** (`face_network::graph`): the `.#cg`'s system segment points
  at its op list (+0x18, its length +0x10), records of 32-bit words each
  headed `stage << 8 | type` (clamp 0x0b, gather 0x3c, slice copy 0x36,
  product 0x2e with W stored K × N, transposed product 0x2f with W
  stored N × K, concatenation 0x35, place 0x43, place-add 0x44); tensors
  are `offset << 7 | tag`, offset in 16-byte units, tag 3 the arena,
  2 the `.#cgc`'s graphics, 5 the output. 132 records in 23 stages: a
  clamp of the features to 0..1, a gather by a permutation, eight region
  slices, an 8 → 4 → 2 → 1 encoder and a 1 → 2 → 4 → 8 decoder into a
  15,462-wide accumulator, a final gather: 5,154 points of three halves.
  No bias and no activation, so everything after the clamp is **folded
  at load** into one matrix of only the points the head's vertices use
  (437 × 3,861 for the story players: 1,287 points), each of the 437
  unit inputs run through the records 64 at a time: 0.14 s a head. A
  frame is the clamp and one matrix-vector product. Against the graph
  run op by op with every tensor a half float, as the title stores
  them, the folded single-precision product differs by at most 0.005 mm.
- **Extract** (`face_network::links`): the links ride in the head's
  bone stream (slot 8, four words a vertex, the bones in their low 12
  bits); a network head's records end in 0xB6 and carry in the words'
  high halves A (graph point + 1, 0xFFFF none), B (welded position + 1)
  and C (canonical vertex + 1). Each vertex moves by its point's
  translation, as the title's mapping (`mapping[B - 1] = (A - 1) << 16
  | i`) and extract programs place it: 2,330 of the 2,958 vertices of a
  story player's head.
- **Normals**: rebuilt from the moved points (each stored normal turned
  by how its faces' normal changed: inferred), the faces summed over
  each welded position (B) so that the copies of a point along a seam
  turn alike (each copy on its own faces leaves a pale line along the
  seams), then the head is skinned
  to the posed rig on **its own skin** (head, neck, the face rig's
  bones, the jaw among them) rather than the coarser head's carried
  skin.
- **Left out**: the identity offset (the title adds one per vertex from
  a table read at C - 1; the `.#fid`'s records, from +32 after its
  header, are in no order found), sticky lips (pairs of lip points
  pulled together; their table was not found), the stretch bytes
  (strength 0 as shipped) and the eyes (no rig program or network moves
  them).

Checked on the dump surveyed (`face_network::tests`, `#[ignore]`d, with
`VG_DUMP`): the female story player's head speaking the feed's line
(`drunk_rude_interaction_negative_01`, its 1.41 s voice), the
parameters 0: the largest move per frame has a median of 7.37 mm and a
maximum of 9.81 mm at frame 80, at the left corner of the mouth, as the
evaluator measured (7.4 and 9.8); 54 of the 100 most moved vertices are
of the lips and mouth, 36 of the cheeks; each control of a left and
right pair (lips, lids, nose sides) alone at 0.8 moves a place mirrored
within 4 mm across; the copies of a welded position never part (16
pairs of vertices that only meet at rest, the lips' edges, do); nothing
in, nothing moved. The head the Characters panel builds for her is
another drawable of 8,983 vertices, 7,030 of them linked to all 5,154
points. A frame's chain (slots,
formula, product, vertex moves) takes 0.07 ms on the CPU, so it runs
there; moving, skinning and building the face's models takes longer
than the network itself, and the GPU only receives the moved head as it
receives any moving face.

In the window, the face row's **Face network** switch (on at first)
moves a head that has a network by it when the face moves (*Detailed*;
*Coarse* draws the coarser head instead), with the panel saying what it
is made of and what a frame costs; off, the head takes the carried skin
of *Faces in motion*. Self-test step: `network:on|off`.

## Shading by families

The 3D views are drawn with wgpu and WGSL (`gui/gpu.rs`, the programs
in `gui/gpu/`). A frame of a view: the sun's shadow cascades (one for
an orbit, three out to 1.5 km for a flight, each a 2048 by 2048 depth
map fitted to a slice of the view and moved by whole texels; casters
smaller than a hundredth of a cascade are left out of it), a depth pass
of what is solid, ambient occlusion from that depth (8 samples a pixel
in a hemisphere about the surface, then a blur that keeps to one
surface), and the colour pass into a target of half floats with four
samples a pixel, resolved, tone-mapped (an ACES curve) and laid over the
backdrop. The sky's light is made once by compute programs
(`ibl.wgsl`): a procedural clear sky, its irradiance, its reflections
prefiltered for six roughnesses, and the environment table. In the
world the cubes are made from the timecycle's surroundings with the
clouds laid over their sky (`clouds.wgsl`'s `cs_clouds_around`: each
texel above the horizon marched from the eye as a screen ray is, the air
in front laid over it): the title's reflections read a sky cube made
each frame that holds its clouds (the evaluator's trace), and a pane
that mirrored a clear sky read dark against the title's. Made again only
when the surroundings or the clouds change (the clouds do not move with
time yet): measured at 0.55 ms of the GPU on such a frame (p50 5.29 ms
against 4.75 ms with the cubes kept, two runs each, spread 0.01 ms).

The reflectance model is the title's, as read from its programs (the
deferred lighting of its studio shots and its `PS_IntegrateEnvBRDF`):
GGX distribution, height-correlated Smith visibility, Schlick's Fresnel
with the reflectance at grazing angles taken from the one at normal
incidence (1 but for the darkest), a Burley diffuse with
retro-reflection renormalised, and the environment table integrated the
same way (scale and bias of the reflectance, the diffuse's integral, a
sheen lobe). A dielectric's reflectance is 0.04 times one plus the
material's `fresnel`, lowered for the darkest albedos; normal maps are
read as the title reads them (x and y from the first two channels, z
made from them before `bumpiness` scales the slope). The title shades
into a G-buffer and lights it later; the window shades forward with the
same quantities (albedo, reflectance, roughness, normal, occlusion).

A material is drawn by its **family** (`look.rs`), chosen by its
shader's name and, in an assembly, by what it names. The shader archive
names only the shaders that have programs of their own (their
ray-traced resolve programs), but it also holds a description of every
material shader (913 on a dump: its name led by its length, then the
lists of its vertex and pixel programs, its states and parameters;
`vg_game::sgd5::shader_blocks`), and these name all 357 shaders the
archives' materials use (2.32 million materials over the levels', data,
characters' and story archives): `terrain_decal_ground`,
`standard_decal_blend`, `water_micro_geom`, `minimap_interior`, ... A
name no description gives is still looked for among the names with one
to three variant words added. **The four-layer shaders** (`standard_uber_4lyr_*`, a third of the
world's materials: the ground, pavements, walls; traced in their
ray-traced resolve and pixel programs, `look::Uber`): sixteen textures in
one order (each layer's colour, normal map and surface map, a mask, a
map of parallax steps, an overlay), the surface map's green the
roughness and its blue the height; the mask's red, green and blue weigh
layers 0 to 2 and what is left layer 3, each weight sharpened by its
layer's height (a threshold, a contrast and a softness per layer, in the
material's second block of constants, which lists no names), then all
normalised; each layer takes one of two coordinate transforms, of the
mesh's first coordinate set or its second (the material states no
`lyr1uvset`: the second set had been taken as the first, which stretched
a layer meant to tile 16 times along a road's median over the whole of
it; and no four-layer ground names a `diffusetex` or `lyr0diffusetex`,
so its look left by the tile's path, before the second set was given,
and its second-set layers were still drawn by the first set through the
second's transform: 8 to 30 times too coarse, and turned or mirrored
where the two sets differ, on 70 of the 117 four-layer parts about the
comparison street, the evaluator's feed 46: the owner's "flipped in odd
directions"; both paths take it now). Drawn so:
the colour, the normal (each layer's slope by its bumpiness) and the
roughness blended by these weights, in thirteen more texture slots of a
part (a device's limit of sampled textures a stage is asked up to 40).
The weights are mixed toward the second vertex colour set's by its
alpha; each layer is tinted and overlaid (`uber_layer_colour`) and
shifted by the layers' parallax (bit 23). A layer on the second set is
lit in the mesh's second tangent frame (stream slot 11, a 10:10:10:2
tangent with a 2-bit sign: `mesh::unpack_second_tangent`), as the
title's programs light it: the frame rides in the vertex's room words,
which no four-layer part uses, and the layer's slope is turned from it
into the first set's frame before the layers' slopes are summed (before
it every layer was lit in the first set's frame, so a second-set
layer's relief was turned or mirrored where the sets differ). The
parallax runs per set as well: the dominant layer is marched in its own
set's frame, and each set is shifted as far through the march along the
view in its own frame (before it one shift, made in the first set's
frame, moved the second set's layers the wrong way where the frames
disagree). Not drawn: the detail array. Over the
2.32 million materials counted, the families' status after this round:
`standard` verified (13%); the four-layer, decal, dirt, cutout,
two-layer and parallax shaders traced in part (75%: what each reads and
how it blends is known, what is drawn of it as said here); the rest by
their names (10.5%); the minimap and other special shaders (1.3%) not
the world's.

Ported from the traced programs since (each in `gpu/families/world.wgsl`, its values
in the part's material uniform):

- **Decals**: the alpha is the colour's alpha times the vertices' alpha;
  a blending decal raises it to a power and scales it per target (the
  values follow `decalblendmode`: the colour's scale 8 bytes after it,
  its power 0x18). A decal whose colour scale is 0 writes the normal
  alone and is not drawn. A height-blended decal (`_hbb`) shows where
  its height (`heighttexture` on `heightuvset`'s set, its channels weighed
  by the float4 0x10 before that, between `heightblendmin` and
  `heightblendmax`) wins against the vertices' alpha, both sides raised
  to 1 + 19 `blendsoftness`. Not drawn yet: the per-target normal and
  roughness opacities as such: drawn in one pass at the colour's opacity,
  a blending decal's normal is drawn back toward the surface's by the
  normal's share of that (its scale 0xc after `decalblendmode`, its power
  0x1c); its roughness's (0x10, 0x20) would blend against the surface's,
  which the pass does not know.
  Decals are drawn in their models' order, ahead of the other blended
  parts (which go farthest first), as the title lays them in its G-buffer
  pass as submitted: sorted by their parts' centres they swapped places
  as the eye moved, and a route shield painted on a highway (one part)
  covered the numbers painted on it (other parts) wherever its centre
  came nearer: a "404" drew as "0", other shields blank (the owner's
  report). A shield's numbers are cut by their colour map's alpha from
  an atlas of digits, each digit a quad of its own.
  A two-layer decal (`standard_2lyr_*decal*`) covers by its layers'
  alphas mixed by the second layer's share, as its colours are (not
  traced: inferred): a highway's edge lines are painted by the second
  layer alone, the first's alpha there empty, and they had not shown.
- **Lettering** (`look/lettering.rs`): the words, arrows and route
  shields on upright sign faces (2,337 text geometries decoded, all
  upright; direction words, NORTH, SOUTH, EAST and WEST, common among
  them; road paint is other decals: whole-word and digit textures cut by
  their alpha). `standard_decal_blend_text` (the near
  level; traced in its G-buffer pixel program, the evaluator's feed 48)
  covers where a glyph atlas's distance field (`fontdiffusemap`, red,
  512 by 512) reaches its threshold (`601e5d15`, 0.5), a hard test, the
  threshold lowered by up to `73aac108` (0.05; `f21fcdee` 0 turns it off)
  from 15 to 25 m off and beyond so a far glyph is bolder; the colour's
  and the vertices' alpha are not read; the colour is the tint palette's
  (each glyph its own column) times the diffuse (a bead pattern). Its far
  level, `distance_map`, reads the same atlas (`distancemap`) at 0.5
  smoothed over twenty times the coordinates' step across a pixel,
  coloured by the palette alone. The atlas rides in the second layer's
  normal slot, its values in the layer masks' row (a decal has neither).
  Without the field each glyph's quad had been drawn whole: a gantry's
  words came out as rows of white blocks. Not drawn yet: the planar
  coordinates the near level reads its diffuse, normal and packed maps
  by (ten times the object's x and minus z), the raised edges of the
  font's normal map (`fontnormalmap` by `fontnormalscale`), the dirt.
- **Dirt** (`standard_dirt*`): the dirt map (`diffusetex2`) on the second
  set (`dirtuvscale`, `dirtuvbias`); how much shows is its alpha times the
  vertices' alpha times `dirtfactor` (past a threshold with
  `usealphathresholddirt`); the colour moves toward the dirt's by
  `dirtdiffuseintensity` (overlaid with `dirtblend`), `dirtroughness`
  roughens (with the grazing term, before the antialiasing term, as the
  title adds it).
- **Cut-outs**: only `cutout` shaders, leaves and hair cut holes (the
  title runs the alpha test for these alone; others were cut at 0.19
  before); `hardalphablend` eases the alpha toward a step at the title's
  threshold (a per-frame weather value, 90/255 in every captured frame;
  one half before the evaluator's standard-variants note 3.3), over a
  ramp about it clamped to 0..1, less at coarser texture levels, and the
  pixel goes where an interleaved
  gradient noise stands above it (a screen door for a soft cut; the
  title moves the noise each frame and its temporal filter smooths it).
  Here the kept alpha is the share of the pixel's four samples covered
  instead (as the screen doors below; the samples turn each frame under
  the temporal resolve, which averages them), and
  the ramp is never narrower than half the alpha's change across the
  pixel, so a hard edge is spread over the samples rather than
  stair-stepped. The title has no MSAA and no alpha to coverage: its
  8-position jittered temporal resolve is what smooths its edges (the
  evaluator's ground-fidelity note); we have that resolve under the
  timecycle too (*The temporal resolve*), and keep the coverage for the
  frames without it and the MSAA's own edges.
- **Two layers**: the second layer's share is the second colour stream's
  red hardened by `blendsoftness`, scaled by `blendintensity` (at most 3)
  and offset by `blendoffset`. Each layer is tinted before the mix: times
  one and its palette colour mixed by `lyr0tint` / `lyr1tint`, the colour
  the palette's row gives by the first stream's blue, or the next row's
  by the second stream's alpha (a value whose name is not known, 0x24
  after `lyr0tint`, 0x28 after `lyr1tint`, says which). Each tint is
  masked by its layer's material map's alpha (`lyr0materialbtex`,
  `lyr1materialbtex`), and a blend mask (the texture after
  `lyr1normaltex`) raises the share: the red times one and the mask's
  channels weighed, inverted where asked (the values stand by
  `blendsoftness`: the weights 0x10 before it, the invert 0x18 before, the
  mask's set 0x1c before, the tints' masking 0x70 after). The second layer has
  its own material map (`lyr1materialatex`, kept in the third surface
  map's slot; marked bound in the blend row's fourth value, the flag bits
  being all taken). The metalness blends from the first layer's map
  (`lyr0materialatex`) to it by the share times the second colour's
  alpha; the roughness is not blended: wherever that alpha is not 0 it is
  the second layer's alone (the evaluator's trace of
  `standard_2lyr_interior`). Without it an interior window's glass took
  its room atlas's map (roughness 0.8 to 1.0, measured with a probe; 0.02
  with its own): its sky blurred to grey.
  The second layer has its own normal map too (`lyr1normaltex`, kept in
  the third layer's normal slot, slot 15, which only a vehicle's wear
  mask takes otherwise): each layer's normal map is bent by its own
  bumpiness (`lyr0bumpiness`, `lyr1bumpiness`; 0 leaves the mesh's
  normal) in the tangent frame of its own coordinates' set (the first
  set's the mesh's tangent, the second's the second tangent, slot 11),
  and the two are mixed by the second layer's weight and made unit
  again (`layer_normal`; the evaluator's retro-decal note 4 and
  interior-glass note 1.5). The second layer's frame rides in the room's
  words; an interior window, whose room has them, lights its glass layer
  in the first set's frame and takes the second colour stream's green off
  the share, as its program does. That weight (`layer_weight`) is the
  share times the second layer's colour's alpha, as the programs form it
  (a value whose name is not known, `look::SHARE_ALONE_SWITCH`, switches
  it to the share alone; 0 in every material measured), and the colours and the metalness mix by it too:
  before, the colours mixed by the share alone, so a second layer's clear
  texels still painted their colour. The rows have no bit: rows 16 and 17
  (a standard surface's, which no two-layer look has), row 16's fourth
  value 1. Before it the second layer's relief was not drawn, and the
  first's was lit by a `bumpiness` the two-layer materials do not have
  (1).
- **Four layers**: the mask's weights move toward the second colour
  stream's by its alpha (the vertex carries the whole second stream now);
  each layer is tinted by the first colour stream (a scale and an amount
  per layer, multiplied in (clamped) or by luminance, masked where asked
  by the surface map's alpha, or by what it lacks of one on a layer whose
  overlay is laid by luminance) and the overlay (the sixteenth texture) is
  laid over it by an intensity and an amount per layer (multiplied in
  clamped, by luminance not), the first stream's alpha taking it back to
  the tinted colour. The parallax shaders (`pxm`, `spx`) march the
  dominant layer's own coordinates (after its transform) over its height
  (its surface map's blue) from its height bias (0xd0 in the second
  block), with a reach of its depth (0xe0) times 0.02 times its weight and
  the cube of the largest weight, in eight steps falling to one with the
  distance and the slant, and every layer is read shifted so (the
  evaluator's trace). Before, the depth itself was the reach, added to the
  raw coordinates: on a median whose layers repeat 27 times a set, a
  layer jumped whole repeats from pixel to pixel and read as speckle. Not
  drawn yet: the detail array (read through the ground tiles' kind
  table, below), the world map that cuts the parallax, the
  mask's and overlay's own coordinate sets (0x70,
  0x78; the third set is not carried). A grass median's white was no
  shader fault: its overlay was dropped with the region it was first read
  for, while the next region took it as on the GPU (`Gpu::texture_ids`
  now leaves out what only models about to be evicted use).
- **The four layers' wide normal map** (the eighth texture, the title's
  word 8; its word 6, the shared detail array, is not in the file): read
  on the set 0x90 names (1 the first, 2 the second; the third is not
  carried and the map is then not drawn) through the transform at 0x80
  (scale, offset), moved half a texel in from each edge where 0x94 is over
  1, and bent into the layers' normal in that set's tangent frame as the
  title's programs do: the map's slope scaled by its strength (each
  layer's at 0xc0 weighed by the layers' weights, times one less the third
  colour stream's green), its z made after, and the layers' normal
  reoriented onto it. The same offsets in the `pxm`, `spx`, `dpm` and
  plain programs; the `dfm` ones without `dpm` were not read and draw
  none. The third colour stream (slot 13) rides in the vertex's room
  codes on a four-layer part: its red also takes away the parallax and
  the puddle depth (before, the second stream's red took the puddle
  depth). The parallax now reads its depth and bias from the puddle's rows
  (the same values on every parallax shader), leaving its old rows to the
  map's transform and strengths, and a nineteenth row of every material
  record holds the map's set. The four layers also give the weathering
  its height (the puddles' edge and depth, the cavity boost), as their
  programs write it near the eye: each layer's surface height (its blue)
  moved about 126/255 by a scale (0xa0) and a bias (0xb0) per layer
  (rows 19 and 20), weighed by the layers' weights, scaled for the
  distance and over the facing as `standard`'s sheen is; past 50 m the
  programs add the far terrain's grass term, which is not drawn here.
- **The ground under four layers** (the tiles' terrain term; the
  evaluator's ground-kinds note): the map is cut into 512 m ground tiles
  (697 in `levels.rpf`), each two plain payloads, `TileInfo` (its name,
  corner and bounds) and `TileMaterials` (twelve map ids and a 128-byte
  row per ground kind it is painted with, 8 to 81 kinds), paired by the
  kind index map's id, which is the asset key of the tile's name and
  `_splatmap` (`ground_tiles`). A tile's own colour, normal (in the
  world's axes), roughness and height come in sixteen 128 m sub-tiles,
  four maps each; no file lists them by tile: they are the maps of the
  far terrain's material (`diffusetex`, `bumptexture`,
  `speculartexture`, `materialbtexture`) on the 64 m pieces placed over
  the sub-tile, which matched all 64 the running title held for a
  measured tile. A four-layer material switches each layer to show the
  ground under it (0x30 in its second block, row 22), and the mesh says
  how much the ground shows (the third colour stream's blue, its high
  four bits): the ground joins the height blend as a fifth candidate
  (its height the sub-tile's, a ratio: the surface map's blue over the
  normal map's blue, or the surface's red over the fourth map's green
  where there is one; the numerator alone left it near nothing and the
  ground never showed. Its contrast the kinds' weighed, found by
  filtering the kind and weight maps only between texels of one kind;
  power 10), the layers fade out as that amount nears one (seen: most
  four-layer ground has none, as the title's meshes say; where a mesh
  asks, the tile's maps line up with the world's roads and paths), and every
  value (colour, normal, roughness, the weathering's height) is the
  ground's by its share and each layer's by what it keeps. The window
  reads the four tiles about the eye (`gpu::ground`, bound at 20 in the
  title's own layouts) and indexes their maps per pixel, as the title's
  program does (the device now asks for non-uniform indexing). The title
  reads the ground from a virtual texture where it has pages and from the
  sub-tiles where not, and only then applies no wide normal map: here it
  is always the sub-tiles. On cliffs (steeper than about 45 degrees,
  weighed by the normal's axes to the twelfth) the four kinds' own maps
  are projected along the world's x and y over the tile's height, their
  weights sharpened by each kind's height, tinted toward the tile's two
  tint maps by luminance, and added to the tile's own by the top's share
  (the kinds' maps read at most 512 texels a side, a tile having up to 81
  kinds of three). Near the eye (faded from 10 to 15 m of view depth) the
  kinds' microdetail bends the normal from the detail atlas, the same one
  `standard` reads. Not drawn yet: the view-ray offset and the tile's
  one-channel map the wetness reads.
- **Standard's surface** (`standard` and the shaders laid out like it):
  the colour is the colour map times one moved toward the tint palette's
  colour and then toward a tint colour, by amounts the packed map's alpha
  gives (a mask and a hardening, the hardening also the tint colour's
  amount); before, the palette's colour was multiplied in outright. The
  roughness takes an antialiasing term from how fast the normal turns
  across the pixel. These values have no names; they are found by their
  places (the tint colour the first three-float value after
  `hardalphablend`, the mask and the hardening the two single values
  before it, the antialiasing 0x14 before the mask). The roughness is
  raised at grazing angles too (times one and a value times
  (1 - n.v)^10; that value has no name and no fixed place, so it is found
  by its hash). `translucency` is handed to the lighting per part
  (`more.w`, every part but a garment).
- **Microdetail** (`standard` and the shaders laid out like it): a layer
  of the title's detail atlas (a global 2D array, not one of the
  material's textures; found as the largest whole array with a blue
  channel, the 512 by 512 one of 32 layers in BC7 that the title binds in
  every standard-like draw: the evaluator's feed 41; the 64 layers of 256
  taken before were smoother and brighter) read by the coordinates turned and scaled, times the object's
  scale; its red and green bend the normal map's xy, its blue around one
  half brightens or darkens the colour and moves the roughness, all by a
  mask (a value, or the packed map's red). The layer is a value or picked
  by the packed map's green from a table of 2-bit fields. The values have
  no names; they stand at fixed places after `bumpiness` (a scale of 24
  both ways is none). Against tiling a switch reads it twice at offsets
  a noise steps through and blends the two (the title's noise is a global
  texture, in none of the texture databases: a smooth value noise stands
  in). The four-layer
  materials' detail is another system: its values come from an engine
  table indexed by a material-id texture, not found yet.
- **Emissive layers** (`standard_emissive_layer*` and kin): the glow is
  the emissive map times `emissivecolormultiplier` (a colour).
- **Parallax** (`*_pxm*`): the coordinates marched over `speculartex2`'s
  blue in up to fifteen steps by `heightscale` (and `heightbias`, as
  depth), faded out from 3 to 18 m.
- **Batched props, the lowest level** (`prop_batch_slod*`; the `prop`
  family, `gpu/families/props.wgsl`, values in `look::props`): read from
  its pixel program's translation. It has no maps: its colour is the tint
  palette's (the texel the mesh program fetches and hands over as its
  `COLOR1`), its metalness and roughness two values of its own (value
  hashes `2ebbbd7c`, `7327db0c`); the roughness then grows toward grazing
  angles and by the normal's spread as a standard material's does. The
  higher levels (`prop_batch`, `_lod`, `_dirt`) are `standard` programs
  and draw as `standard`. Not drawn: the levels' dithered cross-fade,
  per-instance overrides of the lowest level's values, the region tint of
  `_regiontint` (a colour the mesh program makes from data not read).
- **Interiors behind windows** (`standard_interior`, `standard_2lyr*_interior`;
  `look/room.rs` reads them, `gpu/families/interior.wgsl` draws them, part
  bit 30 with program 1 in row 13's w): traced in `standard_interior`'s
  deferred program and its mesh program. The eye's ray is bent by the
  glass (its refractive index) and walked into a box behind it, in the
  window's frame; where it leaves the box the room's cube is read (up +z,
  the back wall -y), turned by the room's quarter turn; a card of
  furniture from a four-quadrant atlas stands at a share of the depth. A
  window's vertices carry the room: a third colour stream (slot 13: red's
  low bits the quarter turn, green a fifth of the cell's width over its
  height, blue the card, 255 none, alpha a twentieth of the rooms across)
  and two more coordinate sets (slots 14 and 15: the place on the room
  cell's front; the depth over the height and one less the height in
  metres), unless the material's switch gives the size. By day the room is
  the pane's base colour, lit by the sun and the sky as the facade is (the
  evaluator's feeds 34 and 39): mix(facade, X² mix(facade, room, open),
  1 - the second layer's alpha), X the glass's tint, open the clear share
  where the second layer is not whole; the pane is opaque, nothing behind
  it shows (a tower's offices have no geometry: their rooms are this
  picture). Before, the room was lit by a stand-in share of the window's
  daylight added as a glow. By night its lamps light it (its light cube, the
  glow's multiplier; seven rooms in ten lit, picked by a hash of the
  window's codes: our stand-in, the title's own rule, likely a
  per-instance seed against a timecycle or settings value, not found
  yet), dimmed by the grime
  (the colour's alpha), the glass's reflectance and its Beer-Lambert
  absorption over its thickness. The room rides in three words of its
  own at the vertex's end (`gpu::ROOM_AT`), so a two-layer interior keeps
  its second layer. Cubes are read at 128 a side, light cubes at 32. Not drawn:
  the cube's own metadata texel (a corner of a face that switches modes),
  the light cube's HDR range (read clamped), the card's repeat, the
  emissive map's turn.
- **Special lobes** (`look/lobe.rs` reads them, `gpu/families/lobes.wgsl`
  draws them through one hook at the end of `sun_light`, so the sun and
  the point lights both take them; part bit 30 with program 2 to 4, row 4
  the terms, slot 13 the texture). The title lights these looks by tiled
  lighting programs of their own, picked by a material id in the G-buffer.
  A **retroreflector** (`*retroreflection*`: signs, road markings, the
  decals among them where they have no height blend): the title's
  glass-bead lobe (traced in its tiled lighting: the evaluator's
  retro-decal note, 6.2): GGX in the angle between the light and the eye
  at a fixed width (0.5625, the square of its weather table's measured
  0.75, not the surface's roughness), the Smith masking of the light
  refracted into the beads (index 1.5) squared and of the light and the
  eye, the cover's transmittance both ways (Schlick's at 0.04), over pi,
  times the albedo, by the mask (its texture's red, else the packed map's
  alpha over a threshold, plus a bias; a decal's paint reflects back
  whole, its mask textures, hundreds, one a marking, not read: they
  crowded the region's texture budget and trees lost theirs) times one
  less the wetness number. Not drawn: the title's headlight spot (off in
  every captured frame), the grazing bend of a decal's normal, the
  decal's distance fade and dirt on its mask. **Anisotropy** (`*anisotropy*`):
  the anisotropic GGX lobe in place of the standard one, along the tangent
  turned by the material's turn (half turns), its strength the texture's
  blue at the coordinates times the tiling (the G-buffer's encoding of the
  direction not followed). **Iridescence** (`*iridescence*`, program
  4): Belcour and Barla's thin-film interference in place of Schlick's
  reflectance, the film's thickness its texture's red raised to an
  exponent times a thickness (read as hundreds of nanometres: our reading
  of the scale), its index the material's. The characters' lobes (skin, eyes, hair,
  garments' sheen) are the character shaders'. The **clear coat**
  (paint, a cornea, `*clearcoat*`) is `coat_over`, laid over the lit
  colour as before (reflectance 0.02; the CLEARCOAT program's own terms
  not traced). Not drawn yet: diffraction, haze, glints.

**Plants, cables and emissive layers** (`look/flora.rs` chooses the
program and reads its values; `gpu/families/flora.wgsl` draws it; bits
25 to 28 of a part's flags the program, bit 29 a wind variant). Traced in
the programs' native code; what the title makes at run time is stood in
for and said so:

- **Screen-space reflections** (`gpu/reflect.rs`, `gpu/reflect.wgsl`;
  the evaluator's feed 39): the title traces its reflections on the
  screen first (half resolution, one ray per 2x2 pixels, a hit's colour
  from the previous frame's lit picture moved by that frame's camera),
  then by ray tracing for what the screen cannot confirm, and denoises
  both. Ours is the first half: after the depth pass a half-resolution
  pass takes one pixel of each quad (moved each frame), its surface and
  normal from the depth, and marches the mirror ray through the world in
  48 growing steps (5 cm to about a kilometre) against the depth buffer,
  a hit within one and a half steps behind a surface, refined by
  halving, faded at the screen's edge; its colour is the previous frame's
  picture there (kept by a copy after each frame). The title's trace
  reaches a fifth of the screen and hands the rest to its rays; ours
  marches to the screen's edge. The colour pass takes the hit over the
  sky's prefiltered reflection by how sure it is, whole up to roughness
  0.15 and gone by 0.45 (traced as mirrors; the title traces a GGX lobe at
  every roughness and denoises), never on what is drawn over the depth
  pass (glass, water, liquids: their trace is the surface behind). A
  reflection that finds nothing takes the sky times mix(0.2, 1, d / 10 km),
  d the reflecting surface's distance from the eye (the title's miss
  program for opaque surfaces, read and measured): near, a miss is most
  often missing geometry. That rule is what darkens the tower's curtain
  wall to the teal of the title's frames; the hits themselves show on
  surfaces facing other on-screen geometry. `VG_REFLECTIONS=off` starts
  without them. Not done: the ray-traced second half (the views' rays
  serve the sun's shadows only), the GGX lobe and the denoisers, the
  depth check against the previous frame (12.5 %), local probes.
- **Leaves** (`trees*`; `PS_PropFoliageDeferredTo_GBuffer`): the alpha
  must stand above a threshold that rises where the leaf is seen edge on
  (a base, a power of the facing, a cap), then a screen door keeps the
  alpha times `alphascale` times the title's per-frame door scale, 2
  (its noise offset by the coordinates); the normal map as the scene
  reads it; the roughness is the specular map's green rising toward
  grazing angles by a material factor; no metal. The specular map's red,
  inverted, is the leaf's translucency (read before as a cavity, which
  darkened the sky's light on it): the front takes the sun times
  1 - 0.6 sat(2t) and as much as t comes through from behind (the
  title's forward lobe and its table by n.l not read). The shadow caster
  is the title's own (`fs_shadow`): solid wherever twice the alpha
  reaches 90/255, with no facing test and no screen door; before, the
  cascades used the colour pass's cut and the canopies let the sun into
  their insides, so they read thin and pale (the evaluator's feed 40). The colour stream is the wind's (red a branch,
  green a seed, blue the flutter), not an occlusion. The colour goes
  toward the instance's tint colour (`Tint`'s three low bytes; bits 24 to
  30 over 127 how much where bit 31 is set: `instanced::tint_colour`,
  kept with each scattered prop) times the colour's luminance times a
  material scale, by the specular map's alpha times the second colour
  stream's alpha times that share times a material weight. The
  roughness then takes `standard`'s term against the normal's aliasing,
  at the frame's weight 1.5 (one plus its measured 0.5: the evaluator's
  tree-canopy note, D6); the normal map's slope is scaled by the
  material's `bumpiness` as everywhere (the leaves' +132, read by name in
  the title's parameter lists: the evaluator's wet-data note).
- **Tree imposters** (program 8; `gpu/imposter.rs`, `gpu/imposter.wgsl`):
  the far trees of the instanced forests. The title captures each tree
  into an atlas at run time (`trees*`'s `VS_PropFoliageDeferredImposter`
  and `PS_Imposter`, `trunk*`'s `VS_ImposterTransform`: colour, normal,
  surface and depth) and draws a card over it (`billboard_nobump`'s
  `VS_Octa` and `PS_Octa`: 8 x 8 views on a hemi-octahedron, the three
  about the direction seen blended by its weights among them). The
  window draws each tree's model (read with its imposter) once into an
  atlas of its own of 8 x 8 views on a hemi-octahedron, without
  perspective, its sphere filling each tile (64 texels a side for a tree
  of 6 m radius or more, halved for each halving down to 16): the colour
  (sRGB) and the normal in the model's space with the leaves' tint weight, both times
  the coverage, the leaves kept by their own alpha test and scale through
  a screen door per leaf, the levels below averaging the coverage. The
  card (one square in place of the stub) is turned to the eye, or to the
  sun in a shadow cascade; the three views nearest the direction it is
  seen from (per instance) are each read where the ray through the card
  meets the view's plane through the tree's middle, blended, the
  coverage divided out; the normal turned into the world by the
  instance. The atlases take at most 192 MiB (119 about the forest at
  -2700, 6700 take 160 MiB): past it those not drawn the longest (none
  drawn in the last 300 frames), the farthest first, are dropped with
  their imposter models, which the world view loads again with their
  trees when it wants them. The cards take the instance's tint as the
  leaves do (the atlas keeps the leaves' weight without the instance's
  share). Not drawn: the title's depth offset between the views, the
  capture's specular terms (a roughness of 0.8).
- **Coverage for the screen doors**: the leaves', grass's and cables'
  screen doors are averaged by the title's temporal filter (ours, under
  the timecycle: *The temporal resolve*); a still picture without one
  showed speckle. Their share is covered with the
  pixel's four samples instead (as many as the share asks, an ordered
  threshold per pixel rounding between counts, the samples turned per
  pixel and per surface, as the title offsets its noise by the leaf's
  coordinates: one pattern for every layer left the same holes in all of
  them and a distant canopy thin; the fragment programs return it as
  their sample mask, the depth and colour passes alike), so a canopy
  resolves to the share the filter would give. Grass's hard test at
  32/255 (where its texture is minified) is spread the same way: the
  share past the cut against the alpha's change across the pixel.
- **Wind** (off by default; the ♒ switch beside Night, smoke steps
  `wind`, `calm`, `windat:<seconds>`). What blows is the title's wind
  table (`wind_table.rs`, `gpu/wind.wgsl`; its 680-byte block read in
  the evaluator's feed 54): a direction, a low and a high speed with a
  ramp of 0.002 a metre of height between them, a scale of 0.792 on the
  whole, two noise scrolls (the first displacing the field by up to
  30 m at 0.00025 cycles a metre), the gust channels' scales and two gust
  fronts (moving bands 800 m wide of a random life, speed and turn,
  about the camera's kilometre), and the clock; the wind at a point is
  one function, `wind_at`, which every consumer calls (the leaves,
  grass, cables and trees, and each particle at its own place through
  `ptx::Environment`). It is filled from the weather: a weather composed
  in the weathers' file (`WeatherTypes`: `AM_Clear`, `AM_Thunder_Storm`,
  ...) names its record (`DataName`, whose `TimeCycleName` is the cycle)
  and two timecycle modifiers, its wind and its fetch (`ModWind`,
  `ModFetch`), whose `wind_speed_min`/`max` (km/h), gust values,
  `water_ocean_beaufort_scale` and `water_ocean_fetch` are applied
  before the cycle's own; a cycle chosen by name takes the first weather
  composed of it (inferred). Where neither gives a speed, the record's
  `WindMin`/`WindMax` (m/s, inferred) and `WindAngle` (from east toward
  north, inferred); without the timecycle the measured frame's wind
  (5.55 and 23.29 m/s toward 130 degrees). The leaves of the wind
  shaders flutter as their mesh program moves them (the tree's one wind
  sample at 0.8 of its height, its speed through the wind curve between
  two of the material's speeds mixing two noises scrolling by the clock
  over two pi, along the leaf's tangent, bitangent and normal by
  calm-to-windy amplitudes times the colour stream's blue); the
  shaders without wind move by their micro-movement (smooth triangle
  waves of the program's frequencies by the material's two amplitudes;
  the time's scale is not settled); grass sways by its mesh program's
  two layers (feed 54 2b): the sway (two noises mixed as the wind at
  the instance rises between two speeds, along the instance's axes, by
  the tip's weight in the colour stream's red) and the bend along the
  wind (more the higher on the blade); the layers' weights and the
  bend's values are found by their places after the sway's speeds
  (unnamed). Not read: the wind's volumes, layer 3 of grass (the
  archetype's travelling waves), the wind curve (smoothstep), the
  cable's own table (the ground wind stands in), the previous frame's
  copy (no motion vectors). Stand-ins: the title's noise
  texture (value noise) and the branches' bending, which the title does per branch from a per-model
  buffer the window does not use yet: here the whole tree, leaves and trunk
  (`trunk*_wind`) alike, leans with the wind by the square of the height.
  That buffer is read (`vg_content::branches`): each tree model has a
  metadata file (`#mt`) in `data.rpf`'s nested archive of them, named by
  the model's 64-bit name hash, holding the whole tree's entry and one
  0x70-byte entry per branch (level, ancestor path, length, bend profile,
  curve and gain halves, axes in the parent's frame, model space to the
  branch's frame). Converted to the 80-byte records the wind program
  reads (the branches, then the whole tree; the length's half rounded
  toward zero, the pivot through a general inverse), they match the
  title's uploaded buffer on all 30 trees of the memory dump, heads byte
  for byte and floats within 1e-4 (measured; the evaluator's feeds 60 and
  62). The vertex's colour red is its branch index.
  A plain `trunk` (6.2 M instanced props, about 14% of what is placed)
  takes the trunk's program standing still: the title's mesh program
  moves it a little by six material values, by height, distance and
  angle about the stem, a clock and a short list of pushers (not traced
  yet). The `_vehicle_clip` tree shaders (`trees_standard_vehicle_clip_wind`,
  `trunk_vehicle_clip_wind`) are drawn as their plain twins: the title
  gives them the same mesh programs, and their pixel programs differ
  only by a voxel walk, gated by a per-frame flag, that thins leaves
  inside the cabin of the vehicle the camera is in.
- **Grass** (`grass_batch*`; `PS_DeferredTexturedStdNC`; the
  evaluator's feed 43): the alpha times a scale; where the texture is
  magnified a screen door keeps twice it, else a hard test at the title's
  per-frame threshold, 32/255 (measured; at one half, ours before, blades
  past a few metres thinned to dark broken lines). The shaded normal is
  the blade's leaned toward the ground's under the instance (its up axis)
  by the material's share (+176, 0.7 on the short grass), more from 10
  to 25 m in the wind variant: blades light as the ground beneath them
  does. The second map's red is the translucency, lit as the leaves', but
  the light through from behind by the shaded normal (mostly the
  ground's: front-lit, none; by the blade's face, half the blades let a
  high sun through and the lawn read light and lime; feed 44); the
  roughness as the leaves'. A grass-list instance's colour recolours the
  albedo toward sat(16 × the material's +188 × its luminance) × the
  colour squared, by the second map's blue (nothing where +188 is 0).
  Grass casts no cascade shadows (none in the title's frames). Its normal
  map's slope scale (+44) is its `bumpiness`, applied as everywhere; its
  roughness takes the leaves' term against the normal's aliasing. Not
  drawn: the wind-alignment factor of the push. `terrain_lod_grass*`
  (66,000 materials) is a ground program, not leaves.
- **Far terrain** (`terrain_lod_grass_wetness`, 2% of the world's
  materials; traced by the evaluator): it reads no material value, only
  its maps, which have names of their own (`bumptexture`,
  `speculartexture`, `materialbtexture`: the plain path knew none of
  them, so it drew colour over the mesh's normal). The bump map is the
  normal in the world's axes (no tangent frame), pushed toward the eye by
  the mask's green, whole to 50 m and gone at 2 km; where the mask's red
  says grass and its green blades, the normal turns toward the eye from
  50 m out (a far meadow soft, not shaded like rock); the specular map's
  green is the gloss and its blue the roughness toward grazing (a half no
  change), never metal. Its sheen (the specular map's red, and on blades
  0.2 to 2 by the grass) is read by the weathering as the terrain's
  height (`terrain_sheen`); what the lighting does with it was not
  traced. Not drawn: the title's noise that jitters the turned normal. The two-layer
  `terrain_lod_2lyr_grass_wetness` (0.8% of the materials) is the same
  program over two sets of maps: its second colour, bump, specular and
  mask maps (`diffusetex2`, `bumptexture2`, `speculartexture2`,
  `materialbtexture2`; the four-layer slots a terrain never fills,
  `look::TERRAIN_SECOND_SLOTS`) are read at the second coordinates and
  mixed into the first texel by texel by the second colour stream's
  green, before anything else (no height blend; the bump mixed before
  it is unpacked). Without all four second maps it draws its first
  layer alone. `structure_lod_wetness` takes the plain path, which now knows
  `bumptexture` and `speculartexture` (its maps mean what the plain path
  reads: a tangent-space normal, metalness and roughness), with
  `standard`'s tint (`look::structure_surface`, the evaluator's terrain
  note 2.3): the palette's colour masked by its `materialbtexture`'s blue
  (bound as the packed map) times the mask's strength where `standard`
  takes one less its packed map's alpha, the hardening and tint colour,
  the grazing roughening (-0.3 on every captured draw) and the title's
  frame-wide antialiasing weight 1.5. Its values' names are not known:
  they are read at their offsets (+16, +20, +32, +44). Not drawn: its
  sheen.
- **Cables** (`cable`; `MSNC_VS_Cable`, `PS_Cable_Deferred`): the mesh is
  a strip along the cable, each point twice; its normal stream is the
  cable's direction, its first set's x -1 or 1 across it, its second set
  the radius and the sway's weight (the program takes the side from that
  set's sign; as read here its x is 0 to 1 and its y runs to -20, so the
  side is taken from the first set and the weight kept to 0 to 1). The vertex stage widens the strip across the view to
  `radiusscale` times the radius, never under half a pixel, swings it in
  the wind by `windamount` (phases in the colour stream's red and green),
  and passes the pixel's coverage; the pixel stage keeps a screen door of
  the coverage and a fade (at a distance the title sets per draw: 400 m
  here), rounds the normal about the cable (a quarter turn each side, the
  edges the silhouette; the program's half turn per unit of its signed
  coordinate is not met by the coordinates as read), bends it by the normal map at
  half its slope, turns it toward the eye where the cable is thinner than
  a pixel, and colours it by the texture times `cablediffuse` blended
  toward `cablediffuse2` by the colour stream's alpha, with the metalness
  and gloss of its last value.
- **Emissive layers** (`standard_emissive_layer*`, `_animated*`;
  `PS_DeferredTextured`): the emissive map, read by the set and turn the
  material states, times the vertex colour (the second colour stream:
  white on the neon signs measured; the first stream's blue is the tint
  palette's column, near 0, and took the glow's blue away) and a tint, raised to a
  power per channel, times `emissivemultiplier` (by night a second
  multiplier where one is stated), faded as the surface turns from the eye
  (a power), tinted by the albedo by a share. The title then multiplies
  per-instance colours made at run time (taken as 1). In the scene's one
  emissive unit, with no scale of its own (below).
- **Water on meshes** (`water_micro_geom`, `water_fountain`, `_bath`,
  `_bucket`, ...): their own programs only place the mesh; the title
  shades them with its water surface (its resolve), so they take the
  water family now.
- **Glass and liquids** (`standard_glass_breakable*`; `PS_BreakableGlassNoCrack`,
  `PS_BreakableGlassAlphaTransmission`; `standard_alpha_liquid*`, their
  `PS_AlphaTransmission`; one model and one block of values, 0x20
  apart): light through is absorbed per channel along a path (the least
  thickness, or the formula's mixed in by the colour stream's alpha,
  grown toward grazing by 1 / |N·V| and capped), T = exp(-absorption ·
  path); the colour texture's alpha over a divisor is how opaque it is.
  The title blends the background by T per channel (two outputs) and adds
  the lit surface, and refracts where the index is not 1. Where the
  device blends by two sources (`DUAL_SOURCE_BLENDING`) the same is done:
  a pass of its own (`Pass::Transmit`, `families/transmit.wgsl` in
  `device::TRANSMIT_WGSL`) adds the light the surface sends and keeps the
  background by what comes through, per channel. Elsewhere one alpha
  keeps the background by T's mean, the lit share and the sky's
  reflection are added, and the tint stands in as the sky from behind
  taken by each channel's difference from the mean. The opacity's divisor
  divides (the program takes 1 / max(1e-4, value), sliced from the
  liquids' transmission program), and a global the title sets multiplies
  the opacity after it (not read: 1). `standard_glass` and
  `standard_glass_fp` take the same model with the values they state;
  so does `standard_alpha` (1.3% of the world's materials, drawn as a
  decal before), as the evaluator traced its forward program, with an
  opaque threshold (6be51f18): of alpha a (times the vertex alpha where
  the least thickness is below 0) the coverage c = sat(a / divisor), the
  opaque share o = sat((a − threshold) / (1 − threshold)); what comes
  through mix(1, (1 − F c) T, c) (1 − o) (F the reflectance), the light
  sent the lit surface times o and the reflection times c (its scatter
  term, 2054b735, not drawn). Most of its materials state no absorption
  (divisor and threshold 0.1: blending by a remapped alpha); its water,
  waterfall, fur and other variants are not traced and stay as they were;
  plain `glass` (no materials on a dump) runs generic programs that shade
  nothing of their own (a 960-byte transmission program without a
  texture read). Measured: a
  breakable window absorbs (6, 1.5, 2) per metre over a centimetre (a
  green edge, clear face on); a raki bottle (6, 4, 2) with an index of
  1.45 (it comes out opaque white here: its colour's alpha over the
  divisor of 0.2 is 1 nearly everywhere; the divisor is one, so what the
  title's global opacity scale is would settle it). Not drawn: refraction, the liquids'
  colour table and fill.
- **Not readable**: a sign's text (`signs`, `signs_emissive`: glyphs,
  their colours and the distance-field atlases come per instance at run
  time; the material holds a background mask only), and plain `glass`
  (its generic programs; not traced).

The families:

| Family | Shaders | Drawn as | Read from the title's programs |
|---|---|---|---|
| plain | `standard*`, `prop*`, `cable`, `trunk*`, `signs`, the layered and `uber` ground shaders, unnamed ones | colour (layers, grime), normal map, the specular map's red as metalness and green as perceptual roughness; the two-layer shaders' `lyr0materialatex` as that map; the four-layer (`standard_uber_4lyr_*`) blend below | `standard`: colour, normal, metal/roughness slots traced; the fourth map's alpha is a wetness/porosity term (not drawn); `standard_2lyr`: `lyr0materialatex` red the metalness, green the roughness (traced) |
| paint | a vehicle's `standard_vehicle_2lyr*` material whose colour is in no database (or, where none is, its most named body colour) | from the vehicle's paint and layer records (below): a base and two wear layers, the base's flakes and clear coat, the coat's absorption, dirt and grime; the normal map; the `materiala` map's red and green blending metal and roughness between the layer's ends | `standard_vehicle_2lyr`'s vehicle variation program traced (feed 75) and its CPU writer read (feed 76): records in the title's layouts, filled from the vehicle metadata's records; the slot maps, wear levels and vehicle record stand-ins |
| chrome, rubber, trim | rims, brake discs; tyres; a vehicle's two-layer materials whose colour a database holds | their sRGB colour where they name one, else dark grey (rims chrome, tyres rubber); normal and `materiala` maps; a tyre's own dirt map; a brake disc's glow by the brake lights | slots traced in the vehicle program; the tyre's dirt and the disc's glow (feed 75 §6, §7) with stand-ins for the per-vertex bands and the light record |
| glass | `*glass*`, `*window*` (`standard_vehicle_glass`); a vehicle's `standard_vehicle_alpha` lamp covers (lens) | a vehicle's windows and lamp covers: `standard_alpha`'s absorbing glass with their values, the absorption by the window tint in their paint record; other glass blended by Fresnel, tinted by its colour texture | `standard_vehicle_glass`: `standard_alpha`'s rule with its offsets (feed 75 §5); the dirt on glass, the alternative set and cracks not drawn |
| lamp | `*emissive*`, `*reflector*`, `signs_emissive` | the emissive layers by their program (above); others the emissive map times `emissivemultiplier`; lit with the lights switch or at night | `standard_emissive_layer*`: traced and ported |
| decal | `*decal*`, `*licenseplate*`, `*advert*`, `*_alpha` | blended by its alpha | guessed |
| skin, eye, hair, cloth | the characters' shaders | skin: the picked tone mottled a few per cent over the texture coordinates, pores from a fine noise where there is no normal map (a head's; faded where finer than a pixel), lit by the title's skin lobes (below); teeth plain (their colour or off-white); a garment's second packed map's blue a brightness offset weighted by its green, a sheen (below) | `ped_standard_muv`, `ped_standard_skin`, `ped_standard_head` slots partly traced (the garment's red is a per-character tint mask, not occlusion); the skin's and the garments' lobes traced, their per-material values stand-ins |
| jewel | `*iridescence*`, `*sheen*`, `*diffraction*` | bright metal | guessed |
| gun | `weapon*` | `weapon_standard` as `standard`; `weapon`: its specular map's red a region id (`min(7, 63 r)`), region 0 in the picked finish, the others in fixed finishes | `weapon`'s deferred pixel program traced: per-region records (colours, finish patterns from a texture array, coordinate transforms) are per weapon and not read |
| foliage | `trees*`, `*grass*` (not `terrain_*`), `*leaves*`, `*foliage*` | leaves and grass by their programs (above), two-sided, the sun through from behind | the leaves' and grass's alpha tests, roughness, wind (traced; the branches' bend a stand-in); the light through (guessed) |
| coat | `*clearcoat*` | colour under a clear coat | the ray-traced path ignores the coat (guessed) |
| prop | `prop_batch_slod*` (the batched props' lowest level) | the tint palette's colour, the level's own metalness and roughness | traced in its pixel program's translation (above) |
| water | the level's water quads (`vg_content::water`); without them or the timecycle the sea; the water shaders' meshes (`water_*`) | under the timecycle each quad's surface, shaded after the colour pass over what lies under it, with the weather's waves and the scene reflected (*Time of day, weather and the atmosphere*, *The sea's waves*); else a plane at sea level under the eye | the title's spectrum and dispersion are read; its FFT cascades, tessellation, foam and planar reflection are not: per-pixel waves and a screen-space reflection stand in |

**The characters' skin and garments** (`gpu/families/peds.wgsl`, by
the family; the hook `peds_light` at the end of the scene's BRDF).
Traced in the title's tiled lighting program for skin
(`TL_PS_PBR_MATERIAL_SKIN`) and its subsurface resolve
(`subsurfacescatter`, `PS_SSSResolve`), read in their translations:

- **Two specular lobes**, each GGX with the height-correlated Smith
  visibility, Schlick's Fresnel and the title's fit of the multiple
  scattering (`1 + f0 (1 / E - 1)`, E a polynomial in N·V and the
  roughness), the second mixed over the first by a weight; the sky's
  reflection mixes the two lobes' prefiltered light the same way.
- **Diffuse**: `(1 - F) / pi` per light (no retro-reflection), then
  blurred by the **Burley normalized diffusion** profile
  `s (e^(-s r) + e^(-s r / 3)) / (8 pi)` per channel: the resolve takes
  4 or 8 samples of the lit diffuse on screen at radii from the
  profile's inverse CDF (`3 d ln((G^(1/3) + 1 + G^(-1/3)) / 4u)`,
  `G = 1 + 4u (2u + sqrt(4u² + 1))`), weighs each by the profile at its
  distance over its density, and divides by the weights per channel.
  The renderer draws forward, so the same samples are laid on a sphere
  of the surface's own curvature (the normal's turn across the pixel)
  and each is lit by its own normal: on a flat surface the light is
  unchanged, round a nose or an ear it wraps redder. The title also
  blurs across shadows; here the sun's shadow is not blurred.
- **Transmission**: Burley's transmittance
  `(e^(-x / d) + 3 e^(-x / (3 d))) / 4` through the thickness, times
  `0.17182 (0.75 (1.25 + L·V)^(-3/2) + 2)` (a Henyey-Greenstein phase of
  g = 0.5 over a floor), added to the diffuse; the thickness here is the
  curvature sphere's diameter and the sun's shadow is taken where the
  light enters, on the far side. Its falloff is the title's falloff
  table's (`t77`, made by `PS_AreaLightIlluminance`, traced): the
  illuminance of a spherical light cut by the horizon, normalised to N·L,
  at the signed root of N·L and the light's size; skin reads the row of
  the smallest light, so its diffuse falls off as N·L and its
  transmission as the far side's illuminance under a light of sin²
  100^(-2/3).
- **Garments' sheen** (`TL_PS_PBR_MATERIAL_SHEEN_ANISOTROPY_SSS`):
  Estevez and Kulla's "Charlie" distribution with their fitted
  shadowing, whose five terms the program moves between their two
  roughness ends by `1 - (1 - a)^2`. The world's fabrics (the cloth
  family) take it too.
- **Untraced** (runtime data not found in the dump; stand-ins until
  found): the profile table `t93` (scattering distances 1.0, 0.35 and
  0.2 mm and the thickness range: a buffer the engine fills; no program
  of the shader archive writes it and no data file was found), the
  lobes' roughnesses (0.5 and 0.3) and mix (0.15) (the skin's specular
  maps and a material table give them), the garments' sheen (roughness
  0.5, a half of the albedo's root: the fabric library's records), the
  iris depth. The title's pores are a hex-tiled detail normal map from
  a per-character descriptor (not identified; the names `ped.detailskin`
  and `hair_brdf_lut` occur among the dump's names but in no texture
  database or archive entry); here they stay a noise.

A vehicle's or weapon's material is shaded by its shader's program
where that was read (`look::vehicle`, `gpu/families/vehicle.wgsl`;
part flag bit 31, its values in the material values' rows 0 to 2, a
lamp's emissive layer in rows 3, 16 and 17).

A vehicle's paint is drawn from **paint records** as the title's
programs read them (`look::paint`, `gpu/vehicle_records.rs`,
`gpu/families/vehicle_paint.wgsl`; the evaluator's feed 75 for the
programs and feed 76 for the CPU writer that fills them). The window
builds, per vehicle and in the title's layouts, a vehicle record of
1,580 bytes, a slot map of 260 words per paint use, a paint record of
100 bytes per paint and three layer records of 76 bytes per paint
(the base, wear layer B, wear layer A), and binds them as one storage
buffer (frame binding 19). A draw's slot map is bits 24 to 31 of its
part's word; a pixel's slot is the map's word at round(255 × the first
colour stream's alpha) and its paint the map's word 256 plus the slot,
as the programs find it. From the records:

* the **base and two wear layers**: each layer its colour, its metal
  and roughness ends blended by the `materiala` map (or a fixed
  roughness); wear layer A (scratches) by its mask (record word 10)
  sharpened and thresholded per channel and by the place map, wear
  layer B by its own mask (or A's, by flag bit 1), under A; the mix
  `wBase = 1 - wA - wB`;
* **flakes** under the coat: Worley cells of the size byte over the
  second coordinates times the vehicle's scale, the title's linear
  congruential hash, a flake where its hash is under the density cubed,
  its tilt drawn from the GGX distribution of the tilt byte; past a
  cell a pixel the pattern's level rises, its tilt fades by 2^-L and the
  roughness widens by d³t²(1 − 2^-L);
* a **clear coat** of the base's amount and roughness, reflectance 0.04
  (0.08 by the coat word's bit 27), the base's reflectance re-expressed
  under it, the coat's GGX lobe taking its Fresnel share from what is
  under it, and its absorption (three halves over the layer records:
  sigma, a depth growing toward grazing angles to a cap);
* the **dirt** (the dirt map's first channel by the vehicle record's
  dirt weights: the vehicle's dirt colour, rougher, the coat taken off)
  and the **grime** map; a tyre's own dirt map; a brake disc's glow by
  the brake lights times mix(VEH+180, VEH+184) by night;
* the **three-stop colour shift** (flag bit 28) is ported but never set
  for a vehicle (only another entity kind's writer sets it, feed 76).

The layer records' words come from the vehicle metadata as the title's
writer makes them (`look::paint::writer`, its byte rules fitted on
every record of each table: rebuilt from the files, 94.8% of the live
layer records match in every field): the base's colour, palette row
and layer from the preset's palette record, wear layer B's from the
palette's wear-B colour set (set by the material, variant 0 standing
in for the per-vehicle byte), wear layer A's from the material's own
palette record, the roughness sets, the specular (pearl) colour, the
paint type's coat, flakes and absorption, and the material's flake
records (`vehicle_colours` resolves the preset to these records). The
base's colour follows the panel's primary and secondary pickers.

Which part takes which paint is the preset's **slot table**
(`vehicle_colours::slots`, feed 78 §11), built as the title's builder
does: the mods' part definitions list the part ids (the first colour
stream's alpha) a part key covers, a RULE sends a colour group to a part
key on the channels of its mask, and the group's ASSIGN, COLOUR, FINISH,
SPECULAR, WEAR and TINT settings write their channel for every part they
reach (the part definition's priority first, the RULE's second, the
later setting on a tie; a COLOUR's alternatives keyed by the winning
ASSIGN's class, a SPECULAR's by the FINISH's config); each part's wear
preset then follows its material and wear level, and parts with equal
paints share a slot (the variant and tint read at the slot's index, as
the title's compaction leaves them). Every part starts from its
**model's defaults** (feed 79 §14): the model colour data (struct
f14244fd, keyed by a 64-bit name its vehicle spec names at +0x18) holds
default sets (per part a palette and a specular colour's names, and a
material set's name), material sets (per part a material's name), a
6-byte entry per part and the dirt-mask list (slot table +0xd00; where
that list is empty, byte 4 of each part's entry). Each default is found
by its name: the file's precomputed index arrays are stale on 8 of 70
records. An ASSIGN's references are found by name, a COLOUR's,
SPECULAR's and FINISH's by their stored table index (the place in the
one image that holds the whole table), as the title does. A part's wear
preset comes from the wear record its material names (material +0x34,
READ by comparison on 762 of 763 materials), at its wear level. From
the files alone this builds the feed's worked presets exactly: stanier's
first preset 124 slots and deviant's base spec preset 122, slot 0's
palette, specular, paint type, material and wear preset as the feed
gives them. Every slot is a paint made by the
writer (flag bits from the paint type and material); the body's slot
maps send every part to its slot (where the model has no colour data,
only the parts a rule painted), the slots painted with
the preset's primary and secondary colours following the pickers. On
the deviant this gives the feed's interior: seats in their textile
material and palette, carpet, belts, roof lining, chrome trim. Not
known, and stood in for (marked in the code): the mods taken as active
(every mod the preset lists, in order: how the title turns a preset into
its mod state is only partly traced, feed 79 §13), the default set's
entry (the first, as on 346 of 347 live vehicles), the alternative
material a part's byte 3 sends its wear to (material +0x38 by the
resident object's layout; no part of the worked presets sets it), the
per-vehicle wear level (1), wear-B default (0) and seed, the paint record's wear words (the live records' commonest,
wear layer A raised by the self-test's `wear:<0-1>`), the vehicle
record (the live vehicles' commonest values, the dirt slider as its
dirt amount), and a paint whose type is unnamed (a gloss coat;
`pfinish:<default|gloss|metallic|preset>` forces one). A vehicle's
windows and lamp covers are `standard_alpha`'s absorbing glass with
their own values (feed 75 §5); their absorption is multiplied by the
window tint the preset names, in the windows' paint record (+96), as
the glass's mesh program takes it (a clear grey where none is named).
The `materialb` map's alpha, less a material value, goes to the
G-buffer as a material of its own (not drawn).

A vehicle's **cabin** has no shader, drawable or texture dictionary of
its own (feed 77 §9, MEASURED on four models): the dashboard, seats,
door cards, steering wheel and lining are vertices of the body's own
`standard_vehicle_2lyr` materials (with `_2lyr_decal` stitching, a
`_2lyr_cutout` grille and `_emissive_layer` dials), drawn by the same
programs. What makes them the cabin is their first colour stream's
alpha, a part id (global: interior parts 40-58, 172-195, 201-207), which
the slot map sends to the cabin's own paints. So an assembled vehicle
keeps its first colour stream (other assemblies drop it), and the body's
slot maps send the interior parts to two cabin paints, hard trim and
textile (`look::paint::cabin`): flag bit 3 (no simple dirt) and no coat
on both, a textile's flag bit 14, fixed roughness and second-lobe word,
as the live interior paints hold them; the lobe and the G-buffer flag
128 that bit 3 also sets are carried, not lit (the lighting's entry is
open). Where the preset's slot table paints a cabin part (below), the
part takes that paint; the two stand-ins, in neutral colours, stay for
the parts no rule paints. The cabin's textures are the material's: its own
interior normal map, and on a textile two shared fabric pattern masks
in the wear masks' words, so the wear layers grain it. The first colour
stream's alpha is not a coverage or dirt weight on a vehicle; the
material's `diffusetex` is read by no program (its id is a default
found in no dictionary).
A vehicle's lamps (its `*emissive*` materials) belong to its lights by
the bone most of their points ride on, as the title switches each light
by its bone: `headlight`, `taillight`, `brakelight`, `indicator`,
`reversinglight`, any other (an interior's, a siren's); the paint panel
has a switch for each (head, tail and other lit by default) and a lamp
whose light is off does not glow. A lamp's bone is its points' rigid
bone, else a skinned lamp's first influence through its part's mask of
bones. Where no bone names a light, or one mesh reaches across most of
the vehicle (the `akane`'s reflectors, the head and tail lamps of both
ends on one bone), each pixel takes its light by where it stands along
the vehicle: headlights in the front fifth, tail lights in the back
fifth, the rest other (the vehicle's long axis and the way it faces from
its `bumper_f`/`bumper_r`, `bonnet`/`boot` or light bones). A lamp
whose material is an emissive layer (`standard_vehicle_emissive_layer`)
glows by that program's chain (feed 75 §6.3: its map times the vertex
colour and its tint, raised per channel, by its day and night
multipliers, faded from the eye, times its light record: white, on or
off by the switch, as measured). Other lamps: tail and
brake lights glow red, indicators amber, the rest white, a guess by the
light, as the programs' drafts (`xharness drafts`, sliced back from the
emissive target) put the game's colour in data the dump does not hold:
a lamp's bowl (`standard_vehicle_2lyr_reflector`, the vehicle variation
program) glows in its part's paint record's colour (three bytes of the
per-part records), gated by two bits of the part's flags (28 and 29)
the game sets as the lights switch; an emissive layer
(`standard_vehicle_emissive_layer`, the dashboard's gauges on the
`akane`) glows as its emissive map times a vertex colour times
`emissivecolormultiplier`, raised per channel to a material value
(`5fcb8723`), times `emissivemultiplier` moved toward a night value
(`823d5749`) by a global night factor; a lens (`standard_vehicle_alpha`)
passes what is behind it by a grey transmittance (its transmission
program writes one value to all channels), so it tints nothing; the multiplier (1 to 30) is held to 4, past
which the tone curve washes a coloured light out to white. The assembled view's self-test has
`night`, `lamps:<head+tail+brake+indicator+reverse+other|all|none>`
and, for weapons, `finish:<rrggbb>`.

Every texture the `akane`'s lamps and lenses name was looked up: the
real ones are found in the vehicles' texture database (the lens and the
lamp bowls share one normal map, a 1024² atlas of lamp patterns; the
lens's colour map is flat olive with its pattern in the alpha, 88 to 230
of 255; the bowls' paint-layer colour and `materiala` slots, the
`materialb`, dirt and some normal slots name ids that are the engine's
constants for absent maps, unresolved by design). The bowl's glow is
flat per part in its program, so the pattern the title shows comes from
its lighting of the bowl and lens normal maps; drawn here, the glow is
fuller on the facets of the normal map turned toward the eye (a stand-in),
and an untextured bowl takes its light's colour by day too (its part's
paint record carries it in the title).

A vehicle's glass is the absorbing glass above (its absorption values,
`1c250a16`, 1500 a metre with a share of 0, times the window tint's
absorbed colour from the paint record: feed 75 §5.4); the glass's
alternative set, its dirt and the cracks (a crack texture placed by
damage data the dump does not hold) are not drawn.

Where a vehicle's colours would be: each vehicle's archive (in
`levels.rpf`, one nested archive a vehicle) holds a few `#mt`
payloads: one a structured payload (`PSIN`) of its models' levels of
detail and bounds, the others memory images of floats. No archive holds
a payload whose name hashes match 1,170 likely paths of colour, variation,
handling or vehicle data (`carcols`, `carvariations`, `vehicles`,
`handling`, `vehiclelayouts`, `weaponcomponents`, ... in 9 folders, 5
extensions; looked for in `common`, `data`, `packs`, `script`, `story000`,
`core_restofworld`, `appdata0` and `levels`). `data.rpf`'s weapons pack
holds `weapons.#mt`, the same kind of level-of-detail payload, not the
weapons' tints or components.

The world's views draw the sea, and every 3D view has a **Night**
switch (☽, smoke step `night`): a dim blue moon for the sun, the sky
light at a thirtieth, a higher exposure, and the lamps and signs lit.
Under the timecycle (next) the switch goes to 23:00 or 13:00.

## Vehicles and traffic in the world

The World view's **Vehicles and traffic** section (smoke steps below)
puts the title's vehicles into the region: parked at its vehicle spawn
points, driving its road paths, and one driven by hand on the physics
(`gui/world/traffic/`, `physics/vehicle.rs`; the readers are
`vg-content`'s `roads.rs` and `vehicles.rs`).

| What | Where it is read | How firm |
|---|---|---|
| Car generators | `CMapData` describes `carGenerators` (of `CCarGen`) in every map, but the array is empty in all 163,448 maps surveyed and no directory describes `CCarGen` | firm: none in this dump |
| Vehicle spawn points | the scenario points of the types a `CScenarioVehicleInfo` record defines (`data/scenario/info/code`, by its `Name`): one type holds 67,267 points (61,100 naming a model set), another 1,196 | the types firm; the keyword grouping of activities does not see them (their names are not known) |
| Which vehicle stands there | the point's `ModelSet` names a set of a `CAmbientModelSets` payload; a vehicle set (12,881 sets in all) lists `Models` by `asset_key` of the model's name with a probability, and the vehicles' size | firm; the variations' colour indices are -1 ("any") in all 4,911 records, and no colour palette is among the payloads |
| Handling | `data/vehiclehandling` (PSIN): 1,097 entries, each a name, a parent (a class: `CAR`, `VEHICLE`, ...) and a list of parts; a part an entry lacks is its class's | the members named by public handling names firm (`fMass`, `fSteeringLock`, `fBrakeForce`, `fSuspensionCompDamp`, `fGearRatios`, ...); centre of mass, inertia, grip, engine torque and revolutions, final drive and top speed read by their values only |
| Road paths | 703 directories of root `CPathRegion`: 164,712 nodes (place, flags, speed limit as a half float in m/s, density, group, street) and 342,452 links (lanes along and against, lane width, length) | addresses, links and speeds firm; which lane count runs along a link from divided roads (98% of 1,460 one-way links on fast roads have the opposite carriageway on their left); flag bit 3 water, bit 0 tracks |

The model sets and the scenario info files are ciphered in the archive
and are read through the native tables (`VG_RPF9_WORKSPACE`); without it
only the handling is found and no vehicle is placed.

**Parked vehicles** stand at the spawn points within the radius of the
eye (150 m, 40 at most, 8 kinds), each the model its set picks by the
set's probabilities, assembled as the Models view assembles it, facing
the point's heading, its wheels on the point. **Traffic** drives the
road links at the nodes' speed limits, right of a two-way link, of the
kinds parked about, started on the road nodes within the radius (a
gated street or the open country may have none: then no car drives, and
`waitvehicles` does not wait for one); it moves only in the physics'
fixed steps, so **Freeze** holds it. **Drive** puts a vehicle with a handling entry on the
road nearest the view's middle as a rapier ray-cast vehicle: its mass,
centre of mass, inertia, suspension travel and dampers per axle, grip,
steering lock, brakes, drive bias and gears are the handling's; W S
throttle and back, A D steer, Space brakes.

UNTRACED stand-ins (the title's data holds no such value, or only by
value): the spring rate (the weight compresses the springs by half their
travel), the dampers as shares of critical damping, the greatest grip as
the tyres' friction coefficient, the brake force as a deceleration in g,
the steering lock in radians, a front drive bias of 0 as rear-driven,
the engine's torque, revolutions, final drive and top speed by value,
the wheels' radius (the assembly's guess); the traffic's acceleration
(2.5 m/s²), braking (7 m/s²), gaps (3 m and 1.4 s) and the speed of a
node without one (30 mph). One paint colour for all vehicles (the
picker's), as in the Models view; the lamps' groups by place assume an
unturned vehicle.

**What it costs.** A kind of vehicle is assembled once per detail and
shared by every vehicle of it: the vehicles are instances of its
models (a frame each), drawn as one run per model, so N vehicles of K
kinds cost K assemblies (`traffic/models.rs`). A vehicle is drawn from
its `_hi` models near the eye, its `_mid` models at their finest level,
then at their coarsest (where the cabin drops to the lod shader, feed
on the vehicle shaders, 9.7), and its far model (`<name>`, one
lod-shaded body) beyond; an assembly holds one level of each drawable.
The switch distances come from the bodies' own drawables (their level
distances at +0x70, read): the `_hi` model hands over to the `_mid`
where the `_hi` drawable's finest level ends (inferred: the title's
model switches are the vehicle's config floats, not read), the `_mid`
drops to its coarsest level where its finest ends, and to the far model
at the farthest distance its drawable states; where a drawable states
none, 25 m and 80 m (ours). On the 31 kinds the busy run read, no
`_hi` drawable stated a distance (so the 25 m hand-over is ours) and
every `_mid` drawable's finest level was also its farthest, ending at
30 m: those kinds go from `_mid` to the far model at 30 m and never
take the coarse `_mid` step. A far car's body and parts never read their
`_hi` models (its wheels, shared by every kind, take any of theirs),
and a kind stands in at another detail while the one wanted is read.
At most 32 kinds and details stay resident (eight kinds at four; one
in use in the last 2 s is never dropped), two are read at once, and a
kind no vehicle wanted for 20 s is dropped with the models no other
kind shares (ours too: the title's population and streaming budgets
are not read). The world's own eviction leaves the resident kinds alone. The
exhausts play only within their smoke's range. Until 2026-12-10 a
vehicle whose models still waited for their paced upload was taken as
dropped, read again and queued again every frame: the World view's
memory grew about 0.5 GB a second with the traffic on until the 8 GB
cap stopped it (HEAD and the tree alike, measured).

Smoke steps: `parked:on|off`, `traffic:on|off`, `traffic:<cars>`,
`exhausts:on|off`, `markers:on|off`, `roadlines:on|off`, `vehicles:<radius>`,
`waitvehicles`, `frames:<n>`, `lookcar[:<distance>]`,
`lookparked[:<distance>]`, `drive[:<name>]` (after `waitcollision`),
`hold:<throttle>:<steering>:<seconds>`, `stopdriving`.

## People at the scenario points

The World view's **People** section stands the persons the title's
model sets place at its scenario points about the eye (60 m, 40 at
most, of 12 persons assembled at once: ours; `gui/world/people/`, the
reader is `vg-content`'s `people.rs`). Like the vehicles' sets they are
ciphered in the data archive and need the native tables'
workspace (`VG_RPF9_WORKSPACE`).

| What | Where it is read | How firm |
|---|---|---|
| Which set a point uses | the point's `ModelSet` (`marks::point_details`): 300,209 of the world's 381,075 points name a set of people | firm |
| The people of a set | a set's `Models` records (72 bytes): the model key at +0 is 0 for a person, who is the `ProfileId` at +32 with its `Probability`; 5,333 sets list 9,983 people | names firm (member hashes), the zero key measured |
| The profiles | one payload of the data archive: a hash map by profile id of 3,708 profiles; each names its ped model (the asset key of the model's name) and `Outfits`, the names of the model's choices it may wear (none: all) | the map and `Outfits` firm; every set person has a profile (measured) |
| Who the person is | the model's choices (the catalogue of outfits, J1) give whole outfits; the outfit's `heads` item holds the hash of its head drawable's name, whose body type and owner say which character of the assembly it is | measured: 7,099 of the 9,983 set people dress as one of 148 characters; the rest are animals, not stood |

Each point picks a person by its set's probabilities and one of the
allowed outfits, seeded by the point (the title's choice of outfit is
not read: the choices carry no weights). The person is assembled as the
Models view assembles that character wearing that outfit (its garments,
its head the outfit names, the body sections cut to fit), once, and
shared by every point it stands at; it stands relaxed on the point,
facing its heading, at the point's hours. Not played: what the title
does at a point (sitting, leaning, the scenario's clip). The garments'
colours are the view's slot colours where a palette's rows are left to
the title to pick while it runs, and the skin tone is the view's (both
are per person in the title; the view's shading is shared).

Smoke steps: `people:on|off`, `people:<radius>`, `waitpeople`,
`lookperson[:<distance>]`. `vicegripz names` counts the sets, the
profiles, the people who dress and the points that name a set of people.

## The title's own programs (a reference tool)

`title-render` draws a region offscreen with **the title's own GPU
programs** instead of the WGSL families: 6StarWarrant's shader lab
decompiles the console's programs into naga IR and packs them (a
snapshot folder named by `--pack` or `VG_TITLE_PACK`, read at run time,
never part of the repository). It has a device of its own with wgpu's
experimental mesh shaders. It is a reference to compare the WGSL
families against, not a renderer: the window draws everything with the
hand-written WGSL families and never runs the title's programs (the
World view's title path was removed on 2026-12-09, by the owner's
decision that hand-written WGSL stays the renderer).

- **The pair.** A material shader's description lists all its programs,
  then its techniques, each a list of passes naming a vertex (or mesh)
  and a pixel program in those lists (`vg_game::shader_states`: the
  layout there). The G-buffer pair is the pass of its
  `deferred_drawmeshlets` technique (`deferredalphaclip_drawmeshlets`
  for a cut-out material). The names alone mislead: `prop_batch` pairs
  `PS_DeferredTextured_<a>` with `MS_VS_TransformD_<b>`, while its forward
  pass's `MS_VS_Transform_<c>` meets the same pixel program's inputs.
  Where a description's techniques are not read or it has neither, the
  pair is inferred: the deferred pixel program and the mesh program of
  the same eight-digit suffix, else the first that may draw a G-buffer
  whose outputs meet its inputs. A program is found in the pack by the
  64-bit FNV-1a of its shader container (`ShaderFile::key`); two records
  of one name can differ (the batched `MS_VS_TransformD` is not the
  single placement's).
- **The interface.** Where the pixel program reads location L + 16, the
  console passed L as pairs of half floats in one word; the mesh
  program's store to L is split in the IR (low halves to L, high halves
  to a new output at L + 16).
- **The bindings** are fed by what they are, binding by binding
  (`gui/gpu/title/emulate.rs`): the archive's vertex block (the mesh
  program's root view) and meshlet group (the buffer whose first word it
  masks with `0x1ffff`), the camera (`b0` space 1, 6StarWarrant's
  reading), the material's constants (`b4` space 2) from its values by
  offset, two row-vector matrices per placement (`MS_VS_TransformD`
  reads this frame's and the last's, model to the world relative to the
  eye), the material's textures as a heap whose element k is the texture
  at table place k with a word table k → k (inferred: the mesh program
  reads place 2, the tint palette, the pixel program places 0, 1, 3, 4
  and 5, which are the colour, the second specular map, the detail
  array, the specular map and the normal map of `standard`), and the
  placement's palette row (the mesh program's 8-byte records at
  `Table { ud: 8, offset: 2336 }`: word 0 as a float picks the tint
  palette's row, a negative one the material's own `b4[0]`; fed the
  placement's `tintValue`, the row the WGSL families take). A batched
  prop's mesh program reads instead 64-byte placement records (`t244`,
  `t245` the last frame's) through an instance list (`t246`), and the
  eye as a position in its 32 m cell (`b0` at `0xd0`) with the cell
  (word 55, x and y as signed halves); each record is three float4s, the
  k-th the turn's column k with the position on axis k last, in the
  world's space, then the tint word (13) and word 15 (metalness and
  roughness bytes, the culling's distance scale; not in the kept
  instance, zero). The instance list's words are `0xFFFF0000`: record 0
  at full cross-fade and distance fade (the title's culling writes
  `record | crossfade << 16 | distance fade << 24`). Everything
  else is zeros or a blank texture and is listed as untraced in the run's
  report.
- **Probes** (`--probe`): the pixel program's colour output changed in
  its IR to show the first heap sample's coordinates (`coordinates`),
  its texture at heap element 0 (`texture`), or an input as it arrives
  (`input:<location>`; `MS_VS_TransformD` writes the tint palette's texel
  at location 0).
- **Linking a pair** (`pipeline::link`, one place). Packs from the lab's
  6405009 on name every output and input with the signature registers it
  carries (contract 10b): such a pair is **linked by semantic**
  (`linksem::link_pair`, copied with `link.rs` and `pullvs.rs` from the
  lab at commit 0d8043e), each pixel input component taken from the
  vertex-side component or half carrying the same signature element (0.0
  where none does, the console's default), and both programs rewritten:
  the pixel program's locations renumbered densely from 0, so the linked
  pixel program is the one drawn. A pair whose linked pixel program reads
  a location past the device's inter-stage variables (it asks for the
  adapter's own limit) is refused with that limit named. The compute
  form's pull program is linked the same way (`pullvs::build_linked_pair`).
  Packs whose pixel
  programs name their inputs' forms (`in{L}` dwords, `inh{L}` halves;
  the lab's 6fb441d on) go through **the lab's own pair linker**
  (`link.rs`, contract 10): it
  unpacks the packed f16 parameters the pixel program reads as halves,
  prunes the outputs it never reads, and reports the linked workgroup
  bytes. Older packs keep ViceGripz's path: packed f16 interpolants split
  as the pixel program reads them (low halves at L and high at L + 16, or
  for 1092b46 halves of dwords 0-1 at L's components 2c + h, of dwords
  2-3 at L + 16), unread outputs taken out (`prune.rs`). Either way a
  pair is refused where its mesh program is over a budget: 128 output
  components a vertex, 32 KiB of output, 28 KiB of workgroup memory
  counting the output naga stages there (measured with `--capture`: over
  it, co-resident workgroups overwrite each other's vertices), and 48 KiB
  of workgroup memory and output together (6StarWarrant's measure on this
  GPU). Programs that bind an image's memory as a buffer (contract 6) are
  refused until it is bound.
- **The heap remap table** (contract 11, packs from 6405009): a program
  reads heap element `heap_remap[slot]` for the title heap slot it
  computes. This path writes its materials' heap indices itself, each
  already the element bound there, so the table (`resources::heap_remap`,
  one word for each of the title heap's 1,245,184 slots) maps those slots
  to themselves and every other slot to element 0. From the 0a0a63e
  packs a heap buffer array reads its structured stride per element
  (`heap_view_info`, group 2 binding 1001): all 0 here, as every heap
  buffer element this path binds is the zero buffer; a descriptor-choice
  buffer array reads its options' strides (`choice_view_info`, group 1
  binding 2): the stride of the table view each option names, as the
  program records that view.
- **Compute forms** (`computeform.rs`, the lab's 8dfe7cf packs on): a
  mesh program still over a budget once linked is drawn through the
  compute form the lab made of it (pack entry `program + 0x100`): the
  compute program, fed as the mesh program, writes each workgroup's
  vertices and primitives into a dump, then the lab's pull vertex program
  (`pullvs.rs`, copied with `link.rs` from the lab at 97b841e) draws three
  corners of every primitive record with the unchanged pixel program. The
  dump is one 64 MiB arena every pair shares, a region a draw (its own
  size), bound in group 3; a frame needing more is drawn in chunks (each
  chunk's dispatches, then its draws), and a pair with a draw over half
  the arena falls back, logged. Before any pipeline is made the linker's
  `interface_errors` runs wgpu's inter-stage checks; a pair that fails
  them is logged as pairing-failed. Both title-render and the window draw
  compute forms.
- **Descriptor words** (contract 9, `descriptors.rs`): a program that
  reads a descriptor's fields as numbers gets a `desc_tableN` buffer of
  the T#, V# and S# words (RDNA 2 ISA tables 37, 45, 46, format codes of
  table 47) of exactly what this path binds at each table offset and heap
  element. Base addresses, a T#'s tiling and compression words and a
  V#'s format, swizzle and out-of-bounds fields have no source here and
  are written as 0; a drawn pair whose programs keep such bits is noted
  in the fallback log (`descriptor-words`, the reads listed).
- **The G-buffer** is written in the title's formats (sRGB colour, three
  plain targets, half-float velocity); the colour target is written as
  the picture and all targets beside it.
- **The bridge's room** (`room.rs`): each pixel program also writes a
  target of its own, the placement's palette row and room packed as the
  families' instances carry them, so the bridge's lighting lights title
  pixels indoors as the families light theirs (a pixel program that
  cannot take it is lit as outdoors).
- **`--capture <mesh key>[:<model name part>]`** redraws the largest draw
  of a mesh program (of a model so named) with every position and every
  output at a location it writes copied out, sets each position beside
  ViceGripz's decode of the same meshlet vertex, its clip w and depth
  beside the camera matrix's worked in f64, and each output component
  beside the vertex streams ViceGripz decodes (the matching stream, a
  constant, a half-float reading, or the stream it follows by rank), with
  the linked pair's output and input names per location
  (`<stem>-capture.txt`).
- **What is not translated is skipped and counted**, by parts and by
  triangles drawn, never drawn another way (offscreen; in the World
  view it is drawn by its WGSL family, below).
- **Refused programs.** A mesh program the lab flags (an `approximations`
  key starting `FLAGGED`: cross-lane operations wrong at NVIDIA's 32
  lanes; on a pixel program the label is stale and only noted),
  and one with loops whose exit never changes (the lab's
  `invariant_loop_exits` in `meta.jsonl`; for older snapshots without it,
  ours: the approximation "descriptor fields rebuilt from texture or
  buffer queries" with a loop whose exit test reads a size query and
  nothing that changes from turn to turn) is not drawn. Each pair's
  first draws run in a submission of their own, waited for with a time
  limit; one that does not finish is logged and the run (or the window)
  stops, so a program that never ends cannot hold the GPU.
- **The camera.** `--view eye:x:y:z:turn:tilt` sets the camera as the
  window's self-test step `eye:` does (a flight), and a window's
  `snap:` step prints its camera and the view's size in pixels (`snap
  camera: ...`), so the two pictures can be taken alike; `--overlay`
  writes the colour target with every drawn part's points as ViceGripz
  decodes them, projected by the same camera, in red. Measured at
  a street test point (the same eye, 937 by 628): the points lie on the title's
  surfaces, and the near geometry of both pictures lines up to the pixel.

The G-buffer as `PS_DeferredTextured` writes it (read from its
translation): target 0 (sRGB) the albedo times one minus the
metalness; target 1 red one minus the roughness, green to alpha the
normal in two 12-bit octahedral coordinates; target 2 the reflectance
f0 as `sqrt(1 - sqrt(1 - f0))`; target 3 (emissive, wetness, the
material's kind) depends on frame constants and draw records fed zeros
and is not read. The textures are the WGSL view's own (the sRGB view
where the texture is stored as sRGB); a tint palette is uploaded again
as a row of texels, as the mesh program reads it.

**The fallback log** (for 6StarWarrant's shader lab). Every part not
drawn by the title's programs is counted in `<cache>/title-fallbacks/<snapshot>-<YYYYMMDD-HHMMSS>.jsonl`
(UTC), one JSON object a line, written whole again when new parts come
its summary on standard error. One record per
material shader, programs and reason:

| field | what |
| --- | --- |
| `snapshot` | the snapshot folder's name |
| `shader` | the material shader's name |
| `reason` | `no-shader`, `no-pair`, `untranslated`, `flagged`, `loop-risk`, `pairing-failed`, `binding-unresolved`, `pipeline-error`, `blend-untraced` (a decal-bucket material whose shader declares no blend state in its description, the title's code setting it, or one laid out otherwise: its WGSL family draws it; a decal whose shader declares one, `vg_game::shader_states`, is drawn by the title's programs with that state, per target, in a pass after the opaque parts, and never in a compute form), `gpu-time-limit`, `slow` (drawn, but over 2 ms a draw), `mismatch` (compare mode), `skipped`; and notes that are not fallbacks: `stale-flag`: drawn, its pixel program carrying a `FLAGGED` label 6StarWarrant calls stale (from snapshot r5g-137c12c pixel programs' cross-lane uses are proven width-safe; a `FLAGGED` key on any other stage is refused), `descriptor-words`: drawn, its programs keeping descriptor-word bits written as 0 for want of a source (`approximations` lists each read: program side, table, element or heap word, the bits and the fields) |
| `programs` | each program's `name`, `key` (16 hex digits: the FNV-1a 64 of its container, as the pack and `meta.jsonl` name it), `program`, `stage`, and for one not translated the lab's `reason`, verbatim |
| `error` | wgpu's or naga's message, whole |
| `approximations` | the `meta.jsonl` keys that triggered a `flagged` or `loop-risk` record |
| `binding` | for `binding-unresolved`: the binding's `class`, `register`, `space`, `kind`, `stride`, `key` from `meta.jsonl`, and what it `had` |
| `timing` | `median_us` a draw and `draws` (`slow`) |
| `loop_report` | with a loop-cap diagnostic snapshot (`LAB_LOOP_CAP`: a storage buffer at group 1 binding 1 of a program): the two words read after the pair's first draws, the capped loop's header offset + 1 and its hits; printed on standard output |
| `mismatch` | reserved for the compare mode |
| `parts`, `draws`, `triangles` | counts summed over the session (triangles times placements) |
| `samples` | up to 5: `archetype`, `placement` (its number in the world's placements, offscreen only), `position` |
| `bounds` | the box about every sample's placement, `[[x,y,z],[x,y,z]]` |

At most 500 records a session; past that a last line `{"snapshot":
..., "more": {"parts", "draws", "triangles"}}` counts the rest.

## Time of day, weather and the atmosphere

**The timecycle** (`vg_content::timecycle`). The title's weathers are
plain XML payloads of the common archive, one `timecycle_keyframe_data`
per weather (27 in the dump: `Sunny`, `HIGHPRESSURE`, `CLOUDS`,
`OVERCAST`, `Rain`, `Fog`, `misty`, `THUNDER`, `SandStorm`, the
`CLOUDSCAPE_*` and others), named by a `CContentsOfWeatherXmlFile`;
48 more payloads are its modifiers (`timecycle_modifier_data`: named
sets of variables over the cycle's; a room's modifier, named by its
hash, and its submodifiers apply wholly where the eye is, and the
self-test step `modifier:<name>` applies one as the title's scripts do,
`modifier:off` none; a modifier may set the sun's direction outright). A file holds one cycle with regions `GLOBAL` and `URBAN`, each
some 1,400 variables of 13 keyframes: the direct light's colour and
strength (`light_dir_col_*`, `light_dir_mult`), the sky's light on
surfaces (`ambient_sky_intensity` and its colour), a physically based
atmosphere (`sky_new_*`: planet radius 6,360 km, top 100 km, Rayleigh
and Mie colours and scale heights 8 and 1.2 km, Mie asymmetry 0.78, an
ozone layer), the sun's illuminance (`sky_scattering_sun_illuminance`
99,968 lux) and colour through the day, the fog near the ground
(`local_atmosphere_fog_*`: 0.0002 to 0.0007 per metre, holding to 100 m
and fading to none 400 to 900 m above that along a cubic, `(1 - (h -
height)/falloff)³` over the curved ground, as the title's fog march
reads it (the evaluator's feed 49); read before as an exponential it
reached far too high, a third of its density at the top of the falloff
and a white wash up the clear sky; its sun's phase asymmetry is the
air's Mie eccentricity, about 0.8, and the global density multiplier
is the local fog volumes', not this fog's), the automatic exposure (`postfx_exposure_*`: key 0.18, the
shares left out at either end, limits, a compensation curve) and a
filmic tone curve (`postfx_tonemap_filmic_*`: Hable's a 0.10, b 0.40,
c 0.10, d 0.20, e 0.01, f 0.30, white 4). The files do not say which
hour each keyframe is: read from the values (moonlit keyframes 0 to 2
and 11, 12; twilights 2 and 10; the warming sun of 8 to 10) they are
taken as 00, 03, 05, 06, 07, 10, 13, 16, 18, 19, 20, 21 and 23 h. The
sun is computed (the files' `sun_direction_override` is 0): the textbook
solar position at 26° north in mid-July (rising 06:20, setting 19:40),
the world's +x east and +y north; the moon is taken full, opposite the
sun. The atmosphere's colours are turned back into coefficients by the
scale that makes the files' defaults Earth's measured ones (Rayleigh
5.8, 13.6, 33.1 per 1,000 km; ozone 0.65, 1.88, 0.085).

The World view reads the weathers once on a thread (under a second;
`VG_TIMECYCLE=off` keeps the fixed day and night); its toolbar then has
an hour slider (default 16:00) and a weather list, and the self-test
the steps `time:<hour>`, `weather:<name>` and `timecycle:off` or `on`
(the fixed light in the same run, to compare). The Models view keeps the
fixed light.

**The frame under the timecycle** (`gui/gpu/atmosphere.rs`, `air.rs`,
the programs `air.wgsl`, `sky.wgsl`, `atmosphere.wgsl`,
`exposure.wgsl`, `grade.wgsl`, `water.wgsl`). The light is physical
(lux, cd/m²) and every target holds it multiplied by the exposure:

- *The sky's tables*, made on the GPU as the title's own `sky_scattering`
  programs make them (traced from their machine code): the transmittance
  from any height and angle (256 by 64 at texel corners, 32 steps at the
  steps' middles with the first counting half, heights held 50 m above
  the ground, the ozone's density held to 0..1; made again when the air
  changes), the light scattered more than once (32 by 32: an 8 by 8 grid
  of directions even in bearing and polar angle, 20 steps, 6 with the sun
  down, the planet's shadow, no ground, one over one less the share
  scattered again; read with the title's second sample, weighted by
  `sky_new_multiscattering_extra_boost`, as if the sun stood
  `sky_new_multiscattering_angle_offset` degrees higher: that angle's
  conversion is the title's code and stood in for), and each frame the
  sky about the eye in two tables, one per lux of the sun's light and one
  of the moon's (192 by 108, the upper half only: across the cosine of
  the bearing from the light, down from the zenith to the horizon
  squeezed toward it; 24 steps, the planet's shadow a soft cylinder, the
  Rayleigh, Mie and multiple-scattering sums phased at the end).
- *The light on surfaces*: the sky with the lit ground below it as a
  latitude-longitude table, times the timecycle's sky light, made into
  the view's own irradiance and prefiltered cubes (as `ibl.wgsl` makes
  the procedural ones) whenever the hour, the weather or the eye's height
  (by 50 m) changes.
- *Indoors* (a placement in a room of a placed interior,
  `Placement::indoors`): the light comes in through the room's openings
  (`rooms::Layout::openings`: its portals to the outside, and at 0.3 those
  of the rooms its other portals join, placed by the interior's instance;
  `gui/world/room_light.rs`). Each opening lights a surface by Lambert's
  formula for a polygon (the irradiance a quad of uniform radiance gives,
  from the angles its edges subtend) times the surroundings seen through
  it (the prefiltered sky toward it, blurred), so a wall by the window is
  lit by the sky and the far corner is not; the sun that comes in lands
  on the floor through the shadow cascades. Its light (each opening's
  area times its cosine to the sun, only through a window it shines in
  by) lands on a patch: where the line from the window's middle along
  the sunlight leaves the room's box. The patch gives the first bounce
  back as a lit face of albedo 0.3 (the cosine both ways over the square
  of the distance), so the walls and ceiling about the patch are lit
  warm; the later bounces are spread over the room's faces evenly (one
  over one less the albedo; `gpu/rooms.rs`, `rooms.wgsl`). The room's
  own lamps' light (each lamp's candela over its cone's solid angle,
  lamps reaching a metre or more) is spread the same way. A room whose
  layout is not known takes a sixth of the sky light and 0.6% of the
  direct light as before.
- *Lights kept to their rooms*: a light placed through an interior
  stands in its placement's room (`Light::room`); every room of an
  interior with a drawn placement is numbered and its portals listed
  with the room each leads to. A surface in a room is lit by another
  room's light, or the outside's, only when the line to the light
  passes through one of its portals to that room; an outside surface by
  a room's light only through that room's portals to the outside
  (`rooms.wgsl`). With the eye in an interior its rooms' lights are lit
  by day too, the outside's only at night.
- *The direct light*: the sun through the air (its transmittance at the
  eye's height, so a low sun comes out orange) times the timecycle's tint
  and strength, or after sunset the moon; its shadows are the cascades,
  cast from it.
- *After the colour pass*, one compute program per pixel: the water quads'
  surfaces (drawn into a target of their own where nothing solid is
  nearer, shaded in `sea.wgsl`: *The sea's waves* below), then the fog and the air between the eye and what the pixel
  shows, marched in 24 steps through the shadow cascades over the first
  400 m (the haze lit by the sun in shafts, by its Henyey-Greenstein
  phase) and 8 beyond, the air's own scattering (aerial perspective) from
  the same tables; then where nothing is drawn the title's sky composite
  (`sky_dome`'s `CS_SkyMain`): the two tables read by the title's cubic
  B-spline taps, times the sun's light tinted by `sky_scattering_sky_col`
  and the moon's, by `sky_new_intensity_sky` (none where the view meets
  the ground: the title draws the ground there); the night layer from the
  title's stars texture (`stars` in `textures.rpf`: its milky way's
  panorama, its sparse and its dense stars, the dense ones in the milky
  way's band), twinkling near the horizon, faded in above it, none behind
  the moon, with the visual settings' `stars.*` (colours, intensities,
  bands, tilings, fade and twinkle heights, the twinkle's gain and bias,
  the galaxy's and the pole's axes) times the timecycle's `sky_stars_*`;
  the air glow's base (`sky_air_glow_base_*`); the sun's disc (its light
  through the air times `sky_scattering_sun_disk_intensity_multiplier`,
  darker toward the limb by the program's own 0.8, limb = 1 - 0.8 (1 -
  mu)) and the moon's (a half sphere lit by the sun, `sky_moon_col` times
  `sky_moon_iten`). The title draws both discs after the composite, as
  fans 375 m and 500 m in radius at 20 km (1.074 and 1.432 degrees)
  added where the depth is still the far plane, and its composite holds
  the sky under a ceiling of the sun's illuminance first: so here the sky
  is held under that ceiling and the discs are added after it. The
  cycles' disc sizes (default 2) are taken to scale the fans, the default
  giving the read sizes (not traced). Untraced, flagged: the moon's texture and the air
  glow's texture are not found (the moon counts as 1, the glow's textured
  part is left out); the composite's fill toward the sun (its colour is
  filled by the title's code; its strength was 0 in both frames read)
  is left out; the order in which the stars'
  axes are turned, the twinkle's phase and the sky's turn with the clock
  (`stars.frequency`, `stars.rotationRate`) are the title's code's; the
  second multiple-scattering sample's shift is half the change in the
  sine of the sun's height.
- *The sea's waves* (`ocean.rs`, `wind.wgsl`, `sea.wgsl`; feed 53). The
  weather's Beaufort number and fetch (`water_ocean_beaufort_scale`,
  `water_ocean_fetch`) raise a sea by the title's spectrum: its
  fetch-limited JONSWAP term (peak frequency 21.99 g/U (gX/U^2)^-1/3,
  alpha 0.076 (gX/U^2)^-0.22, peak enhancement 3.3, widths 0.07 and
  0.09), its directional spreading (all round blended toward a cos^2
  lobe about the wind, none against it) and deep-water dispersion
  (omega = sqrt(g k)), all read. The title runs it as an FFT over three
  256 by 256 cascades; here 64 waves are drawn from it on the CPU (16
  log-spaced bands from half the peak's wavenumber to 40 radians a
  metre, four directions each drawn from the spreading, a random phase,
  the amplitude the band's share of the variance) and summed per pixel.
  Inferred: the wind speed U = 0.836 B^1.5 m/s, the fetch read as
  kilometres, the spreading's blend (0.75), the discrete normalisation.
  A wave finer than the pixel's footprint (longer along the view at a
  grazing angle) fades out and its slope goes into a variance along and
  across the view (the title's slope variance roll-off, stood in for):
  the glint (a Gaussian lobe of facet slopes, Cox and Munk's, inferred)
  widens by it, and the reflection is gathered along the screen's
  vertical through the mirrored point under a Gaussian as wide as the
  spread those facets give the mirrored rays (twice the slope's spread
  along the view, in pixels; 11 taps, at most 90 pixels a spread), so a
  far light's reflection draws out into a long vertical streak, broken
  where the spread is wide. Nothing is random per pixel: the view has no
  temporal resolve. Toward the shore each wave gets what the depth leaves of its
  amplitude, the largest first (the title fills its layers so; per wave,
  and the waves taken together in quadrature, inferred: summed outright
  a storm's long waves took all of a harbour's depth and left a mirror). The scene is reflected by a march on the screen (40
  growing steps against the depth buffer from the wavy surface, the
  colour pass's light at the hit with the air in front of it, fading at
  the screen's edges), the sky where the ray leaves the screen; the
  title draws a planar reflection pass instead. The flat sea and the
  mesh water (`scene.wgsl`) take the same waves. Measured (the
  atmosphere's stopwatch, `gpu/stopwatch.rs`, means over some 60 frames,
  run to run within 0.02 ms; 1600 by 900, a harbour at night filling
  half the picture): the per-pixel program 0.09 ms without waves or
  reflection, 0.20 ms with the 64 waves, 0.30 to 0.35 ms with the
  reflection's march too. Not done: the FFT cascades, foam and
  whitecaps, the shallow-water window, the exposure and shelter maps
  (so a harbour takes the open sea's storm, whose long waves take its
  depth and leave it smooth), rivers' flow textures.
- *The clouds* (`gpu/clouds.rs`, `clouds.wgsl`), as the title's
  volumetric system makes them (`scattering_transmittance_system`). Each
  weather's record in the weathers' file names two textures of a shared
  dictionary of `textures.rpf` (`CloudMapA`, three coverages; `CloudMapB`,
  two); in a weather that is not changing the title's three map pairs
  are all that pair (measured), so the cover only matters during a
  change (`Clouds::cover`: a stand-in, the larger of the cycle's
  `cloud_cover` and the weather's `CloudType`; one capture's 0.0056
  fits neither). A density field of 256 by 256 by 16 over a 32 km square
  that repeats is made from the pair and the height profiles
  (`cloud_map_lut`) whenever the pair changes; density at a point is
  that field, the noise volume (`cloud_volume`, 128³, read through the
  dictionary's volume shape) at 4 km, 1 km and 200 m and four layers'
  constants (the title's code's, measured); the layers' density scales
  act in the light's march only, the view's takes each layer as it is
  (read in the title's programs), and the profiles are read clamped to
  their edges as the title reads them (wrapped, a coverage just above 0
  took in the full column's profile, a dense rim round every clear
  patch). The weather mask (`weather_gradient`) is a gradient across the
  tile, a wipe for changing weathers: it chooses between two map sets
  that are the same in a steady weather, so it is not read. The slab is the cycle's
  (`local_atmosphere_cloud_height`, `_height_top`) over a planet of
  346.7 km. A quarter-sized grid's rays are marched through it (steps of
  30 to 250 m, twice as long where the field is empty), each sample lit
  as the title lights it: a march of four to eight taps over 500 m
  toward the sun or the moon, the title's ramps by density between its
  droplet phase (Jendersie and d'Eon, 5 µm) and an isotropic lobe, and
  the light from all round. Stood in for: the title's density shadow map
  by three taps past 500 m through its remap (floored at a third), its
  multiple-scattering cache by the sky's light from above, its
  empty-space volumes by the longer step. Toward the sky the air in
  front of a cloud is laid over it (its share by the transmittance table
  to the cloud's mean distance). The atmosphere pass joins the grid
  under a 4 by 4 tent weighted by alike distance. Measured at a 1,040 by
  610 view: 0.19 ms median a frame (0.45 against 0.26 without clouds).
  Not yet: the wind's scroll (the clouds stand still), the ground fog of
  the same system, rain and lightning; the density's scale is unchecked
  against a capture in a cloudy weather.
- *The temporal resolve* (`gpu/temporal.rs`, `temporal.wgsl`; the
  title's TAA2, the evaluator's ground-fidelity note 1.3 to 1.8): under
  the timecycle the scene's projection moves by under a pixel each frame
  (the title's eight-phase R2 sequence, `jx = fract(0.5 + n/g) - 0.5`,
  `jy` by `g²`, g the plastic constant; y flipped into clip space) and,
  after the particles and before the exposure, a compute pass rebuilds
  each pixel from its 3x3 neighbours by Lanczos-2 at the jittered
  offsets, finds it in last frame's picture by the camera's move and the
  nearest depth about it (one matrix from this frame's clip space to the
  last, made in double precision: in single precision the world's
  coordinates moved a still picture by a tenth of a pixel a frame and
  the history blurred), clips that history to the neighbourhood's mean
  plus or minus one spread, and keeps 0.97 of it for a still pixel down
  to 0.90 for one moving a tenth of a pixel or more. The screen doors'
  noise moves with the frame (`frame.temporal.x`: the pixel plus
  5.588238 times the frame count plus 9 over 64, the title's), and the
  coverage's samples turn with it, so the resolve averages them. The
  materials' textures are read 0.585 of a mip sharper while it runs
  (`biased`, `frame.temporal.y`): the title's samplers' bias for its
  two-thirds render, inferred, which keeps some of the detail the
  pixel-wide average takes (measured at a close view of grass: the
  one-pixel detail 24.2 against 26.3 with it, 50.3 without the resolve).
  Not as the title: our 4x MSAA stays (the title has none); only the
  camera's move is known, so what moves of itself (swaying grass,
  vehicles) is held by the clipping alone; the history is read through
  a Catmull-Rom filter (the title's read not traced); its disocclusion
  fade (a depth term by 500) and thin-feature test are not ported; no
  upscale (we draw at the window's size) and no output dither.
  `VG_TEMPORAL=off` turns it off.
- *The exposure*: a histogram of the frame's log luminance (every second
  pixel each way) over the part of the screen the timecycle's spot meter
  names (`postfx_exposure_spot_meter_*`, its middle and size taken in the
  screen's -1 to 1 coordinates: the whole screen by default), each pixel
  counted by its distance where `postfx_exposure_luminance_depth_weight_*`
  turns that on (the title's smooth steps from the near weight to the
  middle one to the far one), the mean luminance of the pixels between
  the timecycle's shares left out (the title's `meanKept`), then the
  title's `CalculateExposure`: with `postfx_exposure_use_key_value_mode`
  0 (the weathers') the log2 exposure `scale ln(L + horizontal) +
  bending L + vertical - 10` of the visual settings' `Exposure.curve.*`
  (-1.15, 6.9, 0, 0), a second curve (`Exposure.curve.blend.*`) blended
  in by `postfx_exposure_blend_curve_weight`; in the key value's mode the
  log2 of the key over the mean plus the compensation curve at that
  (the title bakes its curve into a table in its code: the timecycle's
  power curve, or a modifier's seven points read as a Bezier curve,
  stand in); within the limits `postfx_exposure_min` and `_max` (the log2
  of what the light is multiplied by; equal, they fix the exposure, as a
  script's modifier does), shifted by `postfx_exposure` and its tweak;
  the exposure moves 8% of the way a frame (the title moves by its frame
  time; untraced), and the next frame is drawn with it (copied into the
  scene's uniforms on the GPU). The title's
  metering has no portal logic in its programs: its
  `spot_meter_portal_width_multiplier` and `cubemap_mult_close_to_portals`
  act in its code, which is not read; they are not used. Its scene scale
  (the "lux compression", a factor from the mean luminance through
  thresholds set in its code) is taken as 1.
- *The local exposure* (the title's `BilateralGrid` and composite, where
  `postfx_local_exposure_enabled` is set: by a modifier, the weathers
  leave it off): a bilateral grid of the frame's log luminance, cells of
  64 pixels by 32 brightness levels between the frame's darkest and
  brightest, each pixel split between the two levels about it; each pixel
  is then taken toward its own base (the grid sliced at its brightness,
  toward the blurred brightness by `blur_lum_amount`; the title's blur
  passes are not traced, the cells' means read bilinearly stand in):
  the base about a middle grey by `sh_contrast` below it or
  `hl_contrast` above, the detail over it by `dt_contrast` (all 1: no
  change).
- *The tone curve*: the timecycle's Hable curve over the light times 0.7
  (the title's curve is a table made from these parameters and not read;
  0.7 puts a sunlit scene's mean at a middle grey).

Every emissive family (the emissive layers, `standard_emissive` and the
signs, the interiors' rooms, the vehicles' emissive layers, the
particles) glows at 1 cd/m² per unit of its emissive colour times its
multiplier, times the timecycle's `global_emissive_scale`, always on (the
sun outshines them by day): the title writes an emissive in the scene's
own units with no factor of its own (the evaluator's feed on interior
emissives, §1). Until 2026-12-13 each family had a hand-set scale (0.5,
300 and 0.075 cd/m² a unit). The vehicles' lamp bowls keep 25 a unit
until their brightness is traced. Under the fixed day and night an
emissive takes the lights' own scale (0.02). The world's lights light
the surfaces at their intensity taken as candela.
The timecycle's weather also says how wet the world is, as the title's
rain map settles where the clouds rain (the evaluator's wet-surfaces note
3.1, wet-data note 1): a composed weather's precipitation module
(`ModPrecipitation`, applied as a modifier like its wind and fetch) sets
the rain probability and the map's accumulation and drying rates; where
it rains at all, the wetness (the map's red) and the soak (its green)
fill if they gain faster than they dry, else they empty. A drizzle's
module accumulates nothing (drizzle leaves the ground dry); the
weathers' file's `Rain` is not read for it (0 in every composed rain
weather). Both are then held within the timecycle's
`minimum_`/`maximum_wetness` and `_soak` (the title clamps its map's
samples by them: the old fog and drizzle cycles' dew, the missions' wet
streets), and go to the frame's uniforms (`indoor.z`, `indoor.w` of
`scene.wgsl`). Taken as steady (the title's map fills in 5 to 20 s of
rain) and the clouds as raining everywhere.

**Wet surfaces** (`gpu/families/wet.wgsl`; traced: the evaluator's
wet-surfaces note, with the wetness numbers of its terrain and
standard-variants notes). The title's three steps, with the frame's
wetness standing for its rain map's red and the soak for its green:
each pixel's wetness number (to 0.2539 damp, above it standing water):
the plain surfaces' rain damp by their vertex normal's slope (none
below an up component of 0.375, whole 0.65 above), grass a damp share
of the rain, the far terrain its own block (rain damp, puddles from
rain on flat ground, pools baked into its mask's blue, which wet it in
dry weather too), and the ground shaders (`*_ground` but decals; traced
in `standard_ground`, its variants taken to share it: the
standard-variants note 2.2) the same block driven by their vertex
colour's green (a puddle mask where the integer at hash c68dc426 is
4785, the baked wetness scaled by the value at 5ce9b178; their softer
flat test weighed down by the packed map's blue, the height; the
title's overlay term in it not read); then the weathering, which reads
back a standard-family surface's height from its sheen term (the sheen
bias plus its scale times the packed map's blue less 126/255, times a
scale growing with the distance from 0.1 within 10 metres to 2 from
200, over the facing; traced in the G-buffer and weathering programs,
the scales the GROUND table's compiled defaults): hollows get up to
twice the damp (the cavity boost, by the height as the puddles see it,
faded out from 10 to 100 metres: the branch the weathering program takes
for every kind of surface but one), and standing water's edge and depth
are measured against the height. The far terrain's height is its own
sheen term (`terrain_sheen`: the specular map's red, plus a sheen on
blades, faded in to 50 metres), so far meadows hold no puddles; the
four-layer ground's is its layers' blended height (its programs' near
form, used at every distance: past 50 m they add a grass term not
drawn); other parts are flat. Then porous albedo (porosity from the
reflectance, none past 0.08, and the roughness, from 0.3 to 1) darkened
to between 0.35 and 0.65 of itself by its luminance, and a water layer,
a film where damp (thicker on smooth sealed surfaces) or a whole sheet
where water stands (its level rising with the standing share from -0.05
to 0.05, by the GROUND table's 0.1: read as 1 before, which flooded
from the first standing water), its normal turned up as it covers and what lies
under it darkened by Beer-Lambert over the water's depth (an absorption
of 60 per channel, measured in the title's frame, times what the colour
lacks of white; the depth the water's level over the surface, at least
0.01; traced in the special-features weathering program) and, where
the dump holds the title's tint maps (`environmenttintmap`, the water's
colour, and `environmenttintdata`, its turbidity in the red, from the
shared `graphics` dictionary over the whole map: the evaluator's
wet-textures note), clouded toward the water's colour by the turbidity
over the depth, the ground's own normal flattened by the same share, and
lit back by the water's scattering (20 a channel); the maps ride in the
frame's texture table, their places in the frame's spare values; then the
lighting: the base's reflectance taken against water (index 1.33) under
a water lobe of reflectance 0.02 (the coat's lobe) whose roughness goes
to 0.1 by the layer's weight squared (0 on flat ground fully wet, 0.3 on
grass). Only what stands out of doors on the world's plain surfaces,
batched props, the far terrain and grass is wetted. Not drawn: the
title's shelter test (ground under roofs and bridges stays dry there by
a map not found), the noise that breaks puddles' edges and the region
map (taken at their middles), the far structures' and the plants'
heights (their own sheen terms), standing water on the
four-layer ground and other non-terrain surfaces, ripples (the wind's
too faint at the strength measured, the rain's rings drawn by a pass not
seen), droplets on smooth surfaces (their map is drawn at run time by a
pass not traced), and the screen's
reflection in the water lobe (the sky's is used).

A material that states a `translucency` lets the sun through from behind
by that share (leaves by at least 0.35), in every view.

**The world's lights at night** (`vg_content::lights`, `gui/lamps.rs`,
`gui/world/lights.rs`). The maps list their lights for the distance in a
map's `DistantLODLightsSOA` (`CDistantLODLight`): arrays of `position`,
`RGB` (red in the low byte; read the other way the street lamps came out
magenta; the top byte is 255 or 254, which the title's program reads as
an index into a table of directions, 255 none), `intensity` and
`lightType` (1 a point, 2 a spot, 4 a capsule), and one `category` (a u16:
0 small, 1 medium, 2 large) for the map, in maps that hold no entities.
Measured: the levels' archive holds 492,298 (381,582 of category 0,
70,985 of 1, 39,731 of 2); the first pass over its directories takes
about 35 s, then the list is kept in the cache folder (`<archive>.lights`).
A map's `LODLightsSOA` (`CLODLight`: `direction`, `falloff`,
`falloffExponent`, `coneInnerAngle`, `coneOuterAngleOrCapExt`) is in
another map whose `parent` is the distant lights' map, one entry per
distant light in the same order (68 and 68, 191 and 191 in the
samples); every one of the 492,298 pairs so (`lights::lod`). A distant
light takes its LOD light's reach (`falloff`: the middle 1.75 m, one in
ten 10 m and more, a street lamp's 15 m), direction (a street lamp's
straight down) and, for a spot, its cones: the outer and inner cone
bytes taken as half angles in 255ths of half a turn (a street lamp's 99
and 42: 70 and 30 degrees; the evaluator's feed on distant lights, §4,
measured the title's light records against them). It takes its clip
plane too: the LOD map's plane list (a `CMapData` member 592 bytes after
`LODLightsSOA`, two arrays: unit normal and offset, and a width f per
plane) and each LOD light's [first, end) pair into it (two u16; 130,761
of the 492,298 have one, the evaluator's red tower beacon (0, 0, 0.2,
1.037) as the title holds it), held as the title's light record holds
it, (normal / |f|, offset / |f| + 1 where f > 0); a width of 0 is left
out (its record form was not seen). The struct's array of 32-byte
records is not the planes: world coordinates per group of lights.

At night the World view hands the view the distant lights within 10 km of
the region's circle and the light effects within 500 m, each once (some
maps place the same model twice at one place: its lights counted four
and five times); the lit ones in view are chosen (up to 131,072, the brightest to the eye
first: intensity over distance, as a distant light's point is as bright
as its intensity over its depth; the distant ones within 3, 6.5 or 10 km
by category, the title's `lodlight.distant.<category>.range`, the light
effects with a corona within 300 m and the others within 150 m), again
only when the eye or the view moved (by a quarter metre, or a thousandth
of a view plane) or the hour or the lights changed, and sent to the GPU
again only then: choosing them from the region's 730,000 lights and
475,000 windows takes 9 to 12 ms (the lights 7 to 8, the windows 2 to 4,
measured over the motorway at night), which a still view no longer pays
each frame; the grid below takes about 1 ms a frame. The first 8,192 of
them light the surfaces, through a grid of the view (`gui/gpu/light_grid.rs`:
64 by 36 tiles (16 by 9 before: the night drive's GPU 10.61 ms then,
7.25 ms now, for 0.2 ms more on the CPU) and 24 slices along the depth, the first to 2 m and the
others even in the logarithm of the depth to 2 km; each cell lists the
lights whose reach meets it, a spot's only within the sphere about its
cone (over the city at night the colour pass 7.77 ms before, 7.59 ms
after), made on the CPU each frame, and a surface
takes the lights of its cell, reading each one's place and reach before
the rest of it, as most do not reach it: 7.64 ms before, 7.34 ms
after): inverse square of the distance, eased to
nothing at the reach (a light's own, else 3 to 40 m by the fourth root
of its intensity), spots in their cone, capsules as points. Hair takes
the first 64. A distant list's light stands in for a light effect while
that is not drawn. Every distant list's light lights surfaces only in the
title's band of light volumes (the evaluator's feed 38, measured in the
title's frames: deferred volumes of the effect `lod_lights` from about
110 m out, none nearer, where each light on is its own light effect):
nothing nearer than 100 m to the eye, all from 150 m, out to 500, 1,500
or 3,500 m by category (small, medium, large), eased out over the last
tenth; beyond, only its point is drawn. Out of its band it is left out
of the grid (`light_grid.rs` `lights_surfaces`), and a surface weighs a
light's share before its lobes: over the city at night with traffic the
colour pass took 9.25 ms on the GPU with them in, 7.74 ms without (RTX
5060 Ti, 1600 by 900), the picture the same. Its colour is its bytes over 255,
not decoded (the volume's law). Before, one without a light effect found
lit what was near as it was, at every distance: a red tower beacon of
15,000 cd flooded the roof under it. A light is multiplied by its clip
plane's sat(dot(plane.xyz, surface - light) + plane.w)² (it keeps a lamp
from lighting what it is mounted on: the tower beacon whole at and above
its height, nothing from 5.2 m below) and a spot by the title's cone
curve: with c = sat((cos to the surface - cos outer) / (cos inner - cos
outer)), c(c⁴(3 - 2c²) + c - c²) (`light_shape` of `scene.wgsl`, hair
too). A light effect takes the plane, and a spot its twin's way and
cones, from its distant list's twin at the same place of the same kind
(`world/lights.rs` `lend_shape`: the title's tools write the lists from
the effects). Not read yet: a per-light gate by hour or state. A distant list's light that stands in a room of a
placed interior (its point in a room's box, `rooms::Layout::room_at`) is
left out: the lists stand in for the outside, and a room is lit by its
own fittings (a prison cell's LOD ceiling light of 2,574 cd, 0.9 m over
the eye, whitened its walls). **A stand-in, until the member that
scales them is found:** many fittings' light effects read an intensity
of 1 (the cell's ceiling spot: 1 cd, falloff 6 m; its distant list's
light at the same place 2,574 cd, falloff 6 m), so a light effect of 1
cd or less takes the intensity of a distant list's light within 10 cm
of it with the same reach (to 0.5 m; `world/lights.rs`
`lend_strength`). The lights of the sealed directories (an interior's
fittings) are read where the owner's reader is set up
(`VG_RPF9_WORKSPACE`), kept in `<archive>.sealed-lights`. The intensity is
taken as candela: the distant lists' middle light 45 and one in ten 1,600,
the light effects' middle 30 and one in ten 413 (lamps of tens and
hundreds of candela).

Every light is drawn as the title draws it (`vs_glow` of `scene.wgsl`):
a distant light as its program `VS_DistantLights3d`/`PS_DistantLights`
does, with the constants the title sets from `visualsettings.dat`'s
`distantlights.*`: a point 0.625% of the view's width across (8 pixels
at 2560), as bright as its colour (the bytes over 255, not decoded from
sRGB) times its intensity times 128 times the projection's horizontal
scale (1 over the tangent of half the horizontal angle: the title's
constant read 162.019 at 1.26578, so it follows the zoom; a fixed 156
before) over its depth along the view, times
e^(-0.0007 depth), times the street lights' HDR intensity 20, its fade
in by category (from 30 to 37 m, 37 to 100 m, 70 to 150 m) squared, its
falloff squared across the point, twinkling beyond 100 m (by a noise over
the world drifting with time, between 0.15 and 1.85 times; the title's
noise texture is not read), added to what is in front of it. No point
is drawn nearer than 498, 1,171 or 3,289 m by category, the nearest the
evaluator's frame held (where the title's CPU starts the set is not
found); nearer, a light is its volume and its lamp body. Drawn nearer,
the points hung in the air between the buildings at night, at lights
whose lamps were not there to hold them. **Not yet as the title:** the
lamp body, a glowing box per light from
`DISTANT_QUAD_LOD_LIGHT_EMITTERS`, is not drawn (its box sizes and
brightness are not found), so a coarse model's lamp heads are dark
nearer than the points start. A
light effect with a corona (`coronaSize` and `coronaIntensity` above 0; most
have none) is drawn as a corona: a square of 0.85% of the view's height
per unit of its size, or its size times 0.35 m where that is larger,
its colour times its intensity times 375 (`misc.coronas`:
`intensityScaleGlobal` 2.5, `constantSizeIntensityGlobal` 150), faded
out from 200 to 300 m; the title's corona sizing is done on the CPU and
not read, and its occlusion test is the depth test here.

**The light effects** (`vg_content::lights::effects`). Every
`CLightAttrDef` of the levels' archive (672 bytes, 1,182,018 records) is
in the array `instances` of a `CExtensionDefLightEffect` (141,315, each
with an `offsetPosition`), on an entity or an archetype. Its members
are found by their names (the files' hashes of `posn`, `colour`,
`intensity`, `falloff`, `timeFlags`, `direction`, `coneInnerAngle`,
`coneOuterAngle`, `falloffExponent`, `tangent`, `lightType`, `boneId`,
`coronaSize`, `coronaIntensity`). A light may hang on a bone of its model:
`boneId` (+604) is the hash of the bone's name in lower case (checked
against the skeletons of a dozen lamps), and its `posn`
is in that bone's space. Of the levels' archetypes' 128,352 lights,
83,172 hang on bones (most of a street lamp's, on its head); the model's
skeleton (`vg_content::skeleton`) is read for each such archetype when
the lights are read (all but 4 found, in 0.65 s) and the light placed by
the bone's frame (`lights::on_bones`). A map entity's lights on a bone
are left out (its skeleton is not read there), and so is a light on no
bone within 0.25 m of its model's origin. The same pass as the distant
lights reads them (kept in the same cache file): a map entity's lights
placed by its record, an archetype's kept in its space and placed at its
placements about the region, lit at the hours their `timeFlags` give.
Not read yet: the models' own lights (if their drawables hold any), the
interiors' entities' effects; capsules are lit as points. A light
effect's `colour` is the third of its three colours (an orange in the
sample), not the first; a spot (type 2) shines along its `direction`
within its `coneOuterAngle`, whole within its `coneInnerAngle` (where
given and inside the outer; else softened over the last fifth of the way
from the outer cone's cosine to 1), by the title's cone curve above; a
spot whose direction lies within 0.3 of level, with no twin to take its
way from, is lit as a point (the street lamps' spots point along their
arms as read, their twins straight down: the frame of `direction` is not
understood). A light goes to the GPU as six vectors of four (96 bytes:
`lamps.rs` `GpuLight`), the plane and the cone's scale after the sixteen
floats it had.

**The lit windows** (`vg_content::windows`, `gui/gpu/windows.rs`,
`windows.wgsl`). The title lights its buildings' windows at night with
programs of their own (`VS_DistantWindowEmissives`,
`PS_DistantWindowEmissives`, `CS_DistanceWindowEmissivesCulling`,
`visualsettings.dat`'s `windowemissives.*`). Their data is in the maps:
a `CMapData` holds at +1040 a struct of three lists; one is a window per
28-byte record (its type found by its member `groupId` at +24): a corner
(three floats), the window's width and height as two vectors of three
half floats, its `groupId`, and a byte (0 to 255; a cell of the title's
16 by 16 atlas of window looks is a reading); another list holds the
groups (112 bytes: a box of two vectors, the building's key at +32, a
seed at +40, a small number at +44 (0 to 4 as read), and four 16-byte
lists of the group's windows). The window lies back from its corner
along both vectors (`corner - s across - t up`, s and t from 0 to 1), as
the title's vertex program builds its quad and box (READ in the
evaluator's capture), and the maps agree: a facade's windows in a row
stand `|across|` apart, each touching the next. (Read before as a middle
and half extents, each window was drawn twice its size about its
corner: the light sat half outside its building.) The levels' archive
holds 526,152 windows in 65 maps (35 s for the first pass, kept in the
cache folder as `<archive>.windows`).

The title's vertex program lights a window by a per-group record built
elsewhere (two brightnesses, the seed, a start and a spread in minutes,
two colours): its offset is the seed plus bits 6 to 11 of the window's
word through MurmurHash3's finaliser, modulo the spread; the window takes
the first state once the time of day is past the start plus that offset,
else the second (a colour of 0: unlit); its colour is the state's bytes
times its brightness over 255, held at 255. The start, spread,
brightnesses and colours are not in the maps nor in `visualsettings.dat`;
where they come from is not found. Here a stand-in: four in ten lit,
chosen by a hash of each window's place, in a warm, neutral or cool white
of 0.05 (0.4 to 1.6 times, by the hash; bytes over 255) times the
timecycle's `window_emissive_intensity_multiplier`; an unlit window is
handed, black, within 400 m (its box darkens a room; farther, only the
lit ones matter). At night the windows within 1.5 km of the region's
circle are handed to the view, and the nearest 65,536 within 2 km in view
drawn, after the depth pass, into a target of two layers the colour pass
reads (`windows.wgsl`, the evaluator's feed on interior panes, A1.3):

- **Boxes** (the title's `DISTANT_WINDOW_EMISSIVES_DEFERRED`): its pixel
  program acts only on pixels its G-buffer marks as interior windows (the
  interior programs set the mark) and multiplies their emissive by 50
  times the box's colour (black: the room goes dark). Ours shades forward,
  so the boxes write that factor where the frame's surface (the depth
  buffer read back to a place) lies in the box (0.5 m either side of the
  glass, inferred), and an interior window's pixel (`families/interior.wgsl`)
  multiplies its room's light by it; outside any box the room keeps its
  own light. The title's G-buffer program has no hour and no switch for
  the room's lamps (A1.1): the stand-in share of lit rooms is gone, the
  boxes decide.
- **Quads** (`DISTANT_WINDOW_EMISSIVES`): added on pixels that are not
  interior windows (both pixel programs read the pixel's material class,
  a 16-bit id modulo 30: the deferred acts on classes 4, 23 and 24 with
  the interior flag, the forward glow on every other class, unless its
  block's word +104 says everywhere), so on a coarser model's facade:
  the colour times 250
  times the look's texel to the power 1.3 (the atlas is not found: a
  flat white texel here).

Both sizes come from a curve by the window's depth (a base and three
steps over four distances), times a growth with depth held between 1
and 4 (READ): the boxes' curve is 1 throughout (the capture's constant
block), the quads' `additiveQuadScales` 0, 0.2, 0.5, 1 at 80, 100, 200,
500 m (so no quad nearer than 80 m; the file's values taken as the
block's steps is inferred). The growth's divisor is two values not read:
here the depth where a pixel spans 0.5 m (inferred). Ours, not the
title's: a quad lights a pixel only where the frame's surface lies on its
plane (within 1 m, or two pixels far off), so no window light lies
outside a drawn building or on the sky (where the title's forward quads,
depth-tested one way, could), and its light is spread over each pixel by
the share of the pixel the window covers (a box filter), so a window
smaller than a pixel dims instead of flickering. The coarser models
keep the interior programs through the first two levels (about the
downtown tower: the LOD's and the first SLOD's materials are
`standard_2lyr_interior` and kin, as the finest model's), so the boxes
light them as they do the finest; the coarsest (levels 3, 4) are
`structure_lod`, `standard` and `standard_emissive_layer` (their own
lit windows in the emissive layer), and take the quads alone.
`VG_WINDOWS=off` leaves the target clear (to measure and compare).

An interior window's room is masked by the window's colour alpha a (0
clear glass, 1 frame) as the title's `standard_2lyr_interior` masks it
(the evaluator's trace): the room's light times sat(1 − a), times, where
the glass scale is switched on (material values fcb8b63c = 1, scale
4c9a8b79, names not known), the scale and a cut q(a) = 1 − 0.9 sat(6.375
a) below 40/255 and 0.1 (1 − sat(1.186 (a − 40/255))) above; and the
room's colour gives way to the facade's albedo by sat(1.244 (a − 0.196))
(plus 0.4 between 25 and 45 of 255). Ours had dimmed the room by 1 −
0.92 a (a value, ee5799de, the title's program does not read): at a =
0.5 it let 54% of the room through where the title lets some 3%.

**The interiors' lights.** The entities of an interior's definition
(`CEntityDef` of a `CMloArchetypeDef`) carry light effects too: they are
kept in each entity's space by the interior's directory and the entity's
number among the directory's entity records, as an interior's placed
entity names them (`Placement::item`, `ordinal`, with `archive`), and
placed with it (cache `VGLIGHT9`); the archetypes' lights of the
props inside are placed at their placements as outside.

A picture the self-test asks for (`snap:`) waits until the lights and
the timecycle are read and the view's light has not changed for 60
frames (the exposure moves 8% of the way a frame): before, a night
picture could be taken before the lights were there, the night left
without its lamps.

**Which program draws a character's material.** A material names its
shader by the hash of its name (`ped_standard_head` 379efcef,
`ped_standard_skin` 210fbc6a, `ped_standard_eye` 89a1cf72,
`ped_standard_muv` d5ed50f4, `ped_standard` 7574b09b). In the shader
archive a shader's own name is on its compute programs only
(`ped_standard_head:CS_RaytracingResolve_*`, three each: the material
evaluated at ray hits); the drawing programs are stored once and shared,
21 runs of character pixel programs (`PS_PedTextured*`,
`PS_DeferredPedTexturedNC_*`) for some fifty character shaders, so the
archive does not say which pixel program a material takes. The head's and
the skin's ray-hit programs are the same code but for their registers and
constants' places: one evaluation, seven texture samples, its textures by
index from the draw's table (eight entries, as the G-buffer programs take
them); a head's drawable names none of them, so they are chosen while
the title runs.

What is not the title's: the sun's place (computed), the keyframes'
hours (read from the values), the exposure's scale and the tone curve's
table (above), its light probes, ray-traced shadows and global
illumination (stand-ins: the sky's light cut indoors and a share of the
direct light bounced),
the subsurface scattering (the title blurs the diffuse light in screen
space and adds a transmittance; here a wrap), hair (strands from grooms
there, cards here), the eye's and the paint's layers in detail, and
every colour that comes from per-character or per-vehicle data that is
not read.

Measured (headless compositor at 60 Hz, 2560 by 1440, other jobs
sharing the machine). The textured flight of *Keeping a flight fluid*
(40 s north at 60 m/s): OpenGL before p50 16.67 / p95 16.94 / p99 17.20
/ max 27.1 ms, 7 frames over 20 ms; wgpu at parity p50 16.67 / p95 16.86
/ p99 17.13 / max 25.9 ms, 3 over 20 ms; with the lighting p50 16.67 /
p95 16.88 / p99 17.15 / max 26.6 ms, 6 over 20 ms. The region view
(150 m about the middle of the self-test, streaming to its 6 million
triangles, about 5,800 frames) with `VG_FRAMES`, which now also logs
the GPU's time for the views' passes (timestamps; `gui/gpu/timer.rs`):
the plain path GPU p50 3.5 ms, 112 frames over 20 ms; the lighting as
first written GPU p50 4.7 / max 9.7 ms, the window's encoding up to
5.6 ms a frame once loaded, 1,038 frames over 20 ms; after one cascade
for an orbit, leaving out casters under a hundredth of a cascade, 8
occlusion samples and no state set twice, GPU p50 4.1 / p99 6.0–7.4 /
max 6.8–7.6 ms, encoding about 3 ms once loaded, 242 and 349 frames
over 20 ms in two runs (the frames over are those once most of the
region is loaded, when the window's work and the GPU's together pass a
display interval). The flight's GPU times come out in two groups (0.1
to 0.2 ms and about 1.9 ms) that are not explained yet.

## Particle effects: the effect library

The title's particle effects are described in `data/effects/ptfx/fxlists.rpf`,
a nested archive of `data.rpf` holding 147 effect lists (`ptxFxList`,
`.#pt` resources), one per asset (`core`, `ent_core_amb`, ...); the
engine family is the one of GTA V and RDR2's `ptfx`. The reader
(`vg_content::effects`) finds them among the payloads the scan found
(the table of contents is not read): the nested archive whose first
memory image reads as an effect list is the library, and each image
after it, up to the next nested archive, that reads as one is a list
(147 of 148 in the dump; one image there is none). `vicegripz effects
<data.rpf>` prints per list its effect, emitter and particle rules and
the totals; `--effect <name or hash>` one effect's tree, its textures
described from `data/ttdb/vfx/ttdb_vfx.ttpf` beside the archive
(`--textures` names another). It prints only.

A list's root names it at +0x10 and holds three dictionaries, effect
rules at +0x28, emitter rules at +0x30, particle rules at +0x38
(+0x20 a hash array of the rules' names in lower case, +0x30 as many
pointers). Measured over the dump: **2,821 effect rules, 8,900 emitter
rules and 8,229 particle rules**, 11,233 event emitters, every rule
read, which are the evaluator's counts. Names repeat across lists; a
lookup takes the first list that has the name.

- **Keyframe property** (0x40 bytes): +0x10 its entries, +0x18 their
  count, +0x30 the hash of the property's name (`ptxu_Size:m_whdMinKFP`
  in lower case), twice. An entry (0x20 bytes): +0 the time, +4 one over
  the time since the entry before (measured; 0 on the first), +0x10 a
  float4. A scalar keeps its least value in x and its greatest in y.
  How the title reads between entries is not known; the reader blends
  linearly (inferred from the stored reciprocal) and holds the ends.
- **Effect rule** (0x240 bytes, version 4.2 read): +0x50 loops (-1 for
  ever), +0x70 pre-update time and step, +0x78 duration, +0x80 playback
  rate, +0x90 the cull sphere's offset and +0xa0 its radius, +0xa4 fade
  and +0xa8 cull distances, +0xac the LOD evolution's range, +0xb8 five
  keyframe properties (colour tint min and max, zoom, data sphere and
  capsule), +0x38 its event emitters (0x88 bytes: +0x10 the part of the
  effect's time, +0x40 and +0x48 the names of an emitter rule and a
  particle rule of the same list, which its pointers at +0x50 and +0x58
  lead to on every one, measured).
- **Emitter rule** (0x300 bytes, version 4.1): +0x30 creation and +0x38
  target domain, +0x40 ten keyframe properties (spawn rate over time
  and over distance, life, playback rate, speed, size, acceleration,
  dampening and matrix weight scalars, inherited velocity). A domain
  (0x1b0 bytes): six keyframe properties from +0 (taken for position,
  rotation, outer and inner size and two unnamed), +0x18c its shape
  (0 box, 1 sphere, 2 cylinder, inferred; 4 on the meshes' drips only,
  taken for emission from the host model).
- **Particle rule** (0x430 bytes): +0x170 the first flipbook frame's
  range, +0x178 its name, +0x188 its behaviours, +0x2f0 eleven 64-bit
  texture ids, +0x370 shader option pairs (lighting, projection and
  diffuse mode, soft, refract, alpha threshold, trail), +0x388 the
  draw-variable texture, +0x411 how it is drawn: 0 sprite (7,200),
  1 model (625; these list drawables at +0x3b0, but 24), 2 trail (404;
  each with a trail behaviour and the `trail` option), measured.
- **Behaviours** start with their keyframe properties (no header), so
  their kind is told by the properties' hashes; 20,194 have none (age,
  draw and others, not told apart). An animate-texture behaviour's last
  frame number follows its one property (+0x4c): the steam's is 63, 64
  frames in a 2048×2048 atlas.
- The draw-variable texture (+0x388) is 4 rows of 16 RGBA16F samples
  at a 256-byte pitch (its count, 128, is one row's bytes), read by the
  sprite vertex program and the CPU batches' pre-render; its 13 values'
  meanings are open. It is not the behaviours' curves: those are a
  texture at +0x1b8 that only the 2,445 GPU-simulated rules have (a
  two-row header of 29 slots, then one 16-sample row per curve, each
  its keyframes evaluated at c/15); the title evaluates the CPU rules'
  keyframes on the CPU. The live textures in the captured frame match
  the stored ones byte for byte (the evaluator's feed 55).

**Evolutions** (`effects/evolution.rs`): named game values (`speed`,
`throttle`, `temp`, `damage`, `LOD`, ...) that move an effect's curves
toward other curves. A list is 0x38 bytes: +0x00 an array of
evolutions (0x18 each: a pointer to the name, +8 its lower-case hash),
+0x10 an array of evolved properties (0x18 each: +0 an array of curves,
+0x10 the hash of the keyframe property moved, +0x14 a blend mode),
+0x20 a map of the properties by hash (not read; its buckets and
entries at +0x28 and +0x30). An evolved curve (0x30 bytes) holds +0
keyframe entries as a property's, +0x20 the evolution's number in the
list, +0x24 what drives it (0 a game value, 1 the level of detail, 2,
3, 4 the camera's forward, top and side views: every one of 12,634
curves of `LOD` has 1, measured against the names), two bytes after it
kept raw. An event emitter's list is at its +0x30 (11,123 of 11,233
have one) and carries the curves of its emitter rule, its domains and
its particle rule's behaviours (their property hashes differ by role,
so a curve finds its property by hash alone); an effect rule's at +0x48
names the same evolutions and holds the effect's own curves (414
lists). Blend modes over 41,374 properties: 1 on 40,363, 2 on 940, 0 on
67, 3 on 4. The simulation blends `v + (c - v) * w` per evolution (the
GPU update's formula, feed 55 §7.3); mode 2 takes the greatest of the
evolutions' blends, the others apply them in turn (inferred: mode 2's
curves rise from a base of 0). The blended curve is made once per change
of the values (rounded to 1/64), at the union of the keys, which is exact
for linear curves; an empty curve blends from its default (100 for a
percent scalar, inferred).

Not read yet: the GPU's keyframe slot table at the root's +0x20, the
GPU evolution block at an event emitter's +0x60, the model particles'
drawables. A behaviour's own fields after
its curves are kept raw (0x60 bytes, the colour behaviour's reaching
furthest), with each property's invert byte (+0x38 of the reader's
0x40-byte block); the simulation names the ones it reads. What places
effects in the world is the next section. Every structure keeps its bytes raw beside what is read.

## Particle effects: where the world places them

Most effects in the world are carried by models: a
`CExtensionDefParticleEffect` (160 bytes) on an archetype, on an
interior's entity or on a map's entity says where in its owner's space
an effect stands (`offsetPosition`, `offsetRotation`), which
(`fxName`, a key) and what starts it (`fxType`: 0 ambient, running by
itself; 1 collision, 2 shot, 3 break, 4 destroy, 7 in water, which wait
for an event), with `boneTag`, `scale`, `probability` (0 to 100),
`flags`, `color` and `guid`. The names are the directories' own type
descriptions'; eight more members (four values, four arrays) have only
hashes and are kept raw
(`vg_content::effects::extension`). The records are not in an owner's
`extensions` array themselves but in containers it references (two
types, with inline arrays of records); the reader finds them by the
descriptions. A record's array 01e4b6bd holds what the reader calls
instances (64 bytes: an offset, a turn, a scale, a colour, and a hash
that, where set, goes with an offset of its own, as if relative to
something it names; inferred). They are kept, not placed: the record's
own offset is the placed one.

The key leads through the entity effect info (`data/effects/
vfxentityinfo`, a plain `PSIN` payload of `data.rpf`; its root's 13
maps stand in the order of `fxType`) to an entry whose `ptFxHashName`
is the effect rule's key in the library. An ambient entry (312 bytes)
also gives `ptFxAssetName`, `minWindSpeed`, its evolutions (`evoName`
and a value), and, by offset, a culling distance (+136: moths 15 m,
flies 10, most 100) and four hours (+160 to +172: fade in from, to,
fade out from, to; moths and fireflies 19, 20, 5, 6), both inferred;
the rest is kept raw (`effects::entity_info`). Which payload it is is
kept in the cache folder after the first search.

A pass over an archive's directories (only those whose first page
describes the record's type) reads every record of every `fxType` and
keeps them in the cache folder (`<archive>.particles`): 33 to 42 s
for `levels.rpf` the first time, read back at once after. An archetype's definition is found in many
directories, with the same records in each; the first is kept. On the
dump: 63,185 records on archetypes, 3,880 on map entities, 2,894 on
interiors' entities; 52,223 ambient. Every ambient key is in the map.

`effects::ambient_in_region(world, extensions, info, centre, radius)`
places the ambient records of what stands in a region: an archetype's
at each of its placements there (an interior's entities among them),
an interior definition's at its instances, an entity's at its own
placement. An effect's frame is its owner's matrix times the record's
offset and turn (the turn applied as stored, inferred); each comes with
the effect, scale, colour, probability, culling distance, hours, its
room where it stands in an interior, and what placed it (to find its
record and instances again). It does not draw them. For the 300 m about
the evaluator's test point (-747, 190) it takes 1.6 to 1.7 ms (three
runs) and places 3,146 effects of 26 kinds: moths 1,076, the meshes'
drips 1,036, air conditioners' haze 431, flies 192, gutters 100,
cockroaches 70. World-wide: 283,693 of 145 kinds in 161 ms, the
meshes' drips 73,991 and the moths 71,161 first.

The evaluator counted 3,628 and 305,539. Its archetypes' part agrees
(2,965 near the point against 3,077 here, which also counts the
interiors' entities' placements); the difference is its count of the
interiors' entities' records, which it multiplied by every placement
of the entity's model in the world (657 near the point, 63,354
world-wide) where they are placed here once per placed entity (63 and
14,747). The moths' world-wide lead in its count comes from there.

`vicegripz effect-placements <levels.rpf> --world=x,y,radius [--data
<data.rpf>]` prints the records per `fxType`, the effects a region
places by owner, the distinct effects with their counts and culling
distances (named by the library), and a few with their places. It
prints only.

## Particle effects: the CPU simulation and its sprites

Placed effects like steam, fire pits and moths are simulated by the
title on the CPU; `crate::ptx` (the app crate, no GPU or window types)
is that simulation, after the title's executable as the evaluator read
it (feeds 61 and 65, with the address of each function): an effect
plays at a frame in the world, each event emitter spawns particles in
its emitter rule's domains, and every frame each particle is aged and
run through its particle rule's behaviours, behaviour by behaviour in
the rule's list order (velocity, acceleration, rotation, size,
dampening, wind, flipbook, colour, noise, attractor), the dead
dropped, then the frame's new particles spawned (they get no update in
their birth frame, only their behaviours' births over the part of the
frame after them). Every formula is one small function in `ptx/rules.rs`,
each saying whether it is read or inferred.

Read: the random picks (stateless, a hash of the particle's seed and
the property's seed, its name hash, turned to 1 - r by the property's
invert byte; a min/max pair is one pick for every lane); the domains'
sampling (a box's outer size is its half extent, the inner size hollows
each shape; +0x88 is the outer size and +0xc8 the inner, though the
title's own name list gives them the other way); the spawn (count =
floor(amount + carry), the creation point plus an offset along its
normal, velocity = (target − creation) × speed, not normalised, plus
the normal's speed; life over the emitter's playback rate); each
behaviour's update (dampening v *= max(1 − k dt, 0) per axis; the wind
quadratic in the gap, d |d| influence dt; the flipbook at frames a
second, or start to last once over the life; sizes (h, h, w, w) × 0.5 ×
the tblr scalar; the colour blended between up to five curves by
thresholds; the emitter's size, acceleration and dampening scalars in
percent; the spawn amount, rate a second × dt × the time scale, and a
one-shot emitter's, emitter rule byte +0x2f0 = 1: its rate's pick taken
as a count, spawned whole once a loop when the effect starts, every
particle born at the frame's start, truncated with no carry; a particle
no Size behaviour sizes is 1 m each side, the point initialiser's
halves of 1.0). Inferred: the time scale taken as the event's playback
rate, that a one-shot's start flags mean the first frame of a loop, the noise
behaviour's table (a sine stand-in), gravity's value (9.8), the
attractor's domain (not read, so attractors do nothing), how the draw
uses a stretch left to it, the effect's zoom in percent. `vicegripz
effects <data.rpf> --effect <name> --simulate <seconds>` plays an effect
at 60 steps a second and prints its particles, points, where they lie
and the cost of a step.

The World view plays the region's ambient effects
(`effects::ambient_in_region`, the records read on a thread when a
region is first shown) of placements drawn at their finest level and of
shown optional sets, each while the camera is within its culling
distance and the hour within its fade hours (fading in and out over
them), its probability a fixed pick per placement; and the self-test's
`fx:<effect>:x:y:z`. The library, the entity effect info and the
particle textures (every texture database under the dump, the particle
one `data/ttdb/vfx/ttdb_vfx.ttpf` among them, with the alias table;
side at most 1024, BC4 and BC6H uploaded as they are) are read on
threads. A rule's texture id may be an alias: the nitrous flames'
colour (`0c537fce63f70c68`, in no database) is kept once as
`b4d3615307934cc8`, a 4 by 4 white default in `peds_loose.ttpf` (the
title's memory holds the id in its alias table).

The sprites (`gpu/particles.rs`, `particles.wgsl`) are drawn into the
timecycle's light after the atmosphere and before its exposure is
metered, so only with the timecycle's sky: per batch (a particle rule)
sorted back to front, the farthest batch first, quads pulled from a
storage buffer, one draw per batch, premultiplied (additive batches
with alpha 0). A batch reads its colour texture, else its shape atlas
through its colour ramp (fire), else its alpha atlas, else its emissive
sprite; distortion-only sprites (heat haze) are not drawn. A colour
texture with an alpha atlas beside it takes its alpha and its
flipbook's frames from the atlas (its red where the atlas has one
channel, BC4, its alpha where it has four, BC7): the exhausts' and
misfires' smoke name the title's 4 by 4 white stand-in as their colour,
which alone draws every puff as an opaque square. (inferred: the
title's sprite program reads one diffuse texture's alpha; which slot it
binds for these rules is not traced) A rule whose only texture is a
colour of 4 by 4 texels is not drawn at all: 110 of the library's 245
rules with a `ptxu_Light` are such (the nitrous flame's, fires' and
explosions' glows, each a square metres wide if drawn), and of the
white stand-in's rules without a light only six name it alone (fog and
haze); the rest read it under an alpha atlas. (inferred: no recorded
frame shows these draws; particle lights are not played yet) Emissive
rules add their light and the rest blend by their alpha; rules with
the `refract` option are not drawn (inferred: the title picks additive
or blended per draw by bit 0 of the flags word at byte 16 of the draw's
constant block; the CPU code that writes it is not found, and the 22
sprite draws of the one captured frame, smoke and dust of the frozen
prologue scene, all have it clear: flags `00880000`, `00880010`,
`00890000`, read from the title's memory). The
rule's byte +0x410, once taken for the blend, is its **sort mode**
(read: the title copies it into the GPU emitter record's word at 388,
which the GPU draw-batch program turns into the sort key: 0 the
distance from the camera, 1 that negated, 2 the age, 3 that negated, 4
a random pick; the title's merge sort draws the least key first);
smoke and flames have every value (`effects` counts them). Each batch
is ordered by its rule's mode (`ptx::point::SortMode`; the random pick
is a hash of the particle's seed, ours, and a byte above 4 leaves the
points as they lie); batches are still drawn the farthest first.
Measured under a held nitrous (about 1,200 points, five 5-second
spans each): sorting and packing 0.023 to 0.036 ms a frame sorted back
to front, 0.015 to 0.048 ms by the modes, within the spread. The
flipbook's grid is not stored: columns the power of two at or above
√(frames × aspect) (inferred, matching every atlas seen). Lit sprites
take the sun (through the shadow cascades at the pivot, wrapped about
the facing) and the sky; steam takes the sun from either side; emissive
ones their colour × their emissive, as cd/m². Read: the title's sprite
pixel program multiplies texture, colour and the point's emissive (the
draw-batch program's pick between the rule's emissive keys, unscaled)
by two per-draw factors (1 in every captured draw) and by the second
word of the lux compression record, 1/lux, which the composite
multiplies back: one unit of lit light per unit of emissive; the
timecycle's `particle_emissive_intensity_mult` is 1 in every cycle at
every hour. Inferred: that the title's lit light is cd/m² as ours (its
sky is thousands by day). Until 2026-12-10 a unit was 4,000 cd/m²
(inferred). Sprites fade where they
meet the scene's depth and near the eye. Fog on particles, the light
atlas, trails, model particles, refraction and mesh domains are not
done. Measured on the steam and fire pit together (240 points): the
CPU simulation 0.02 ms a frame, sorting and packing 0.014 ms, the GPU
pass 0.01 ms.

## Vehicles' effects: exhaust, backfire, nitrous

The vehicles' effect info (`CVfxVehicleInfoMgr`) is a `PSIN` payload of
`packs.rpf`, ciphered there, so it is found through the native tables
(`VG_RPF9_WORKSPACE`) among the archive's top metadata members, once,
the member kept in the cache folder (`effects/vehicle_info.rs`). Its
root holds 86 small maps of a key to a record; every record is kept
with its members by the payload's schema and its bytes. A vehicle record
(`CVfxVehicleInfo`, 76 bytes) is 19 keys into other maps: +0 the exhaust
record, +20 the wheels', the rest kept by hash. An exhaust record (36
bytes) names, by key, its smoke (`CVfxVehicleExhaustSmokeInfo`:
`ptFxHashName`, `ptFxCutOffSpeed`, `ptFxRange`, `ptFxScale`,
`ptFxSpeedEvoMin/Max`, `ptFxTempEvoMin/Max`,
`ptFxThrottleEvoOnGearChange`), its nitrous, ignition, start-up, stall,
misfire, backfire and quick-shift effects (`ptFxHashName`, `ptFxRange`,
and a scale or four unnamed values). Counted: 643 records, 88 vehicle
records (81 with an exhaust), 13 exhaust and 10 smoke records; the
exhausts name 20 effects, all in the effect library. A vehicle record's
key is `VFXVEHICLEINFO_<NAME>` in lower case; the generic car's
(`CAR`, 89dfe45c) serves 64 models. Which record a model plays is a
field of its model data (feed 74 takes it for `vfxInfoName`), not read:
a vehicle plays the record of its own name where there is one, else
`CAR`'s (inferred); the Assembled view steps through the others.

The pipes are the body skeleton's bones `exhaust`, `exhaust_2`, ...
(the elegy has one, the 216cstreamer four), each effect at its bone's
frame with no offset (read, feed 74 §3), one instance per pipe and kind
(`ptx/exhaust.rs`). The smoke loops while the engine runs, the forward
speed is at most `ptFxCutOffSpeed` (20 m/s for cars) and the eye within
`ptFxRange` (60 m); its evolutions: `speed` = ramp(|v|, speed min, max),
`temp` = ramp(the air's degrees, temp min, max), `damage` = ramp(engine
damage, 0, 1000), `throttle` the throttle, `tunnel` 1 indoors; every
scale capped at 50 (read). Starting the engine fires the ignition once
per pipe (its `sputter` and `strain` falling from 1 to 0 over a
second, `damage` over 0..2000), then the start-up the next frame. The
air is 23 degrees where nothing gives it (the dump's, measured: the
generic car's idle `temp` 0.6). Backfires come from the title's audio
(exhaust pops on a throttle lift, a shift or the rev limiter); here a
button fires one at each pipe. A backfire's flame emitters are
one-shot (byte +0x2f0, see "Particles"): each backfire bursts its 1 to 3
flames at once, living 0.05 to 0.15 s (`effects --simulate`: 3
particles at 0.1 s, 0.24 to 0.30 m wide); its side emitters have no
spawn rate and spawn none, as stored. The misfire's spawn rates ride on
its own `misfire` evolution, set to 1 while it plays (inferred). The
nitrous plays 1,015 particles, almost all of its lit smoke; its top,
lingering and ignition flames have no Size behaviour, so are 1 m each
side (sprites up to 2 m wide, measured with `effects --simulate`). Until
2026-12-10 its side and bloom flames, its sparks, the backfire's sparks
and the lit smoke were left undrawn as "blend byte 2"; that byte is the
sort mode (see "Particles"), and they are drawn now, additive as
emissive rules (inferred). The title's sprite pixel program picks its
lane (transmittance 1 for additive, else 1 - alpha) by bit 0 of a flags
word at byte 16 of a constant block of the draw, so per batch, not per
particle (read); what the CPU writes into that bit is not traced. The
self-test's `freeze:<ms>` arms the next shot: the effects play that many
milliseconds from it, then hold still until `freeze:off`, so a burst
lasting a tenth of a second can be pictured. Seen so, at night behind
the elegy's pipe: the backfire's flame grows from the pipe over its
first 35 ms, drifts off it and is gone by 0.15 s, with spark
streaks; its core clips to white (the emissive scale, 4,000 cd/m² a
unit, is ours). The nitrous draws as a white mass about 2.5 m across:
its unsized flames are 2 m sprites at emissive 1 to 20, so it waits on
the title's emissive scale. The misfire has only smoke rules (its
`misfire` evolution spawns about ten puffs), so it shows no flame, as
stored. Nitrous plays while the boost
is on, three seconds a press (inferred); a looping one-shot is stopped
after a second (inferred).

A vehicle record also keys an engine group (struct 9c16e563: +0 its
engine-damage record, +8 the overturned one), found by its struct's hash
as the maps are not named (`effects/vehicle_info/engine_damage.rs`). An
engine-damage record (`CVfxVehicleEngineDamageInfo`, 3fb15300, 48
bytes: +0 `ptFxHasPanel`, +16 an array of entries) lists effects
(struct 8f1be117, 112 bytes: `ptFxHashName`, `ptFxAttachBoneId` the
lower-case hash of a bone's name, `ptFxAttachBoneOffset` in the bone's
frame, `ptFxRange`, a scale, a key of its params). The params (21bc1e6b,
28 words) give the damage range (start and end, each drawn per vehicle
between a min and a max), `ptFxProbability`, the bonnet's open-ratio
range, the `speed`, `damage` and `panel` evolutions' ranges and a
trigger mode (layouts and names read, evaluator's feed on the
vehicles' effects §2b). The generic car's has 28 entries: smoke at the
engine from damage 100 to 120, under the wheel arches from 50 to 60, a
bonnet fire from 1000, wreck fires from 1500 to 2000, battery sparks,
radiator smoke and leaks (`ptx/engine_damage.rs`). An entry plays while
the damage lies in its drawn range, the bonnet's ratio in its range,
the vehicle drew it by its probability and the eye is within range;
the draws are a hash of our own (the title's generator is not traced).
Not played: the event modes (a radiator pop, the bonnet opening or
shutting, the explosion), entries that wait for the zone's fire or a
timer, and the fire, deformation and second-zone evolutions.

**In the Assembled view** an Exhaust section starts the engine, sets
the throttle (0..1), the air's temperature and the engine damage
(0..5000, the damage's scale: the smoke's and ignition's evolutions,
and the record's engine-damage effects at their bones, the bonnet shut
and the vehicle standing, inferred), and fires a backfire, nitrous or
misfire. The sprites are lit by the timecycle's
air (and drawn only with Studio shading), so the timecycle is read into
the view when the engine first starts. Self-test steps: `engine:on|off`,
`throttle:<0-1>`, `backfire`, `nitrous`, `misfire`, `air:<degrees>`,
`damage:<0-5000>`, `exhaust-info:<NAME>`, `freeze:<ms>|off`,
`wait:<seconds>`. **In the
World view** every driving vehicle within its smoke's range idles its
exhaust at no throttle (inferred: the title starts and stops engines by
what its drivers do), at its speed along the road; a parked one, with
no driver, has its engine off; the
traffic section's Exhausts switch (self-test `exhausts:on|off`) holds
them off.

## Vehicles' colours: presets and mods

There is no colour table per model (no `carcols`): a database of mods
does that work, in `packs.rpf`'s nested `vehicle_metadata.rpf` (1,962
resourced metadata images, not ciphered; the evaluator's feed 73;
`vehicle_colours.rs`). Each image is a page directory whose blocks hold
records with their name's hash at `Name`; the records are found by
their structs' hashes and read by their members' hashes, which these
images hash in lower case (`Name` is e6e17f14). A **preset** (51019114)
names its model (`handling`: the model's name, lower-case hash) and
one mod per slot; a **mod** (0caef606) its slot and its settings; a
**colour** setting (c328e66e) its group's palette colour, a
**specular** setting (84f5099b) its specular colour, a **finish**
(1f6c6730) its paint type and config, a **rule** (501ff112) which mesh
part key a group paints at which priority, a **tint** (ec982b65) a tint
colour. A **palette colour** (f1379639, 88 bytes) holds +0x0c its base palette
row (-1: none, the colour is the paint's own) and +0x10 its layer,
+0x14 the sRGB colour (R, G, B, A from the lowest byte), +0x20 and
+0x30 the wear-B rows of two sets of three variants with their layers
at +0x2c and +0x3c, +0x40.. the wear-B colours (feed 76, read from the
paint writer: an earlier fit of the base row to +0x20 held on 783
records by chance); a **tint colour** (40f4fa58) the light absorbed and
let through. An **assign** setting (b94308f5) names a group's paint
material, second colour, paint type and specular. The paint types
(2b84f07e), materials (9e4de959), roughness sets (307f162c), flake
records (cf980e6f) and wear presets (cc518af0) are kept as whole
records by name for the paint writer, and a resolved preset names per
body slot its paint type and config (finish) and material (assign). A slot's
label is a string member: up to 15 bytes in place (the last byte 0x80
and the length) or a reference and a 16-bit length. Read in 0.6 s over
1,961 images: 3,879 presets, 52,783 mods, 12,275 settings, 1,523
palette colours, 44 tint colours (the aggregate images repeat records:
the first of a name is kept); 3,683 presets resolve a primary body
colour. Which preset the title's spawner picks is not known. The
Assembled vehicle shows its first preset, a stepper over the others
(`preset:<n>`): the primary and secondary body colours become the paint
pickers' (sRGB to linear), which stay to change by hand; the window
tint is shown and kept for the vehicle shader, not drawn yet.

## Scripts

Missions and the codes of safes are game logic: compiled scripts. The
plain scan finds their payloads: `script.rpf` holds 1,012 and
`pack/story000/story000_script.rpf` 2,309 payloads that start with
`PSIN`, plain zlib, each a small table of 16-byte entries (an id and a
size) and sections behind it, most of them of low entropy, ending in
the trailers `LGID`, `LRSC`, a page directory and `CHKS`. No readable
text is in them. Their format is not read and nothing here turns them
into anything; whether they are the bytecode itself is not
established. Both archives also hold high-entropy stretches the scan
calls *unread* (51 MiB in `story000_script.rpf`, 0.3 MiB in
`script.rpf`): not read, and not looked into.

## Export

`export-region … --out x.glb` and `export <rpf> <n> --out x.glb` write
glTF 2.0 binary: a mesh per model (positions, normals, texture
coordinates, a primitive per material), a node per placement with its
matrix under a root that turns z up into glTF's y up, positions taken
relative to the region's middle, and the colour textures embedded as
PNG (512 texels a side at most). Checked by reading the file back with
an independent parser (counts, bounds, index ranges); not opened in a
3D program here.

## Editing placements

**In the window.** A click in the region view picks a placement (a ray
against the boxes of the instances; the smallest box it passes
through), a click with Ctrl or Shift adds one or takes it out. The
first one's record is shown with fields for its place, a turn about
the up axis, its scale across and up, and Delete; the others are
moved, turned and scaled by as much, as one step. A **gizmo** at the
first one (an arrow along each world axis, a ring about the up axis)
takes the pointer before the camera: a drag along an arrow moves by
the drag's share along it, a drag on the ring turns. Every change is
a step that can be taken back and done again, the scene follows at
once, and a list of the edits has a Revert for each. An interior's
entity is shown but not edited (its record stands in every copy of
the interior). Nothing of this touches the dump; `gui --patches <dir>`
reads a folder of patches at the start and saves there.

**Patch files.** Edits are kept as text, one file per archive, in a
folder of the user's (`patch.rs` has the format):

```text
vicegripz patch 1
archive <file name> size <bytes> header <hash of the first 64 bytes>
entity <payload its map starts at> <its number in the map> position <x> <y> <z>
entity <payload> <number> rotation <x> <y> <z> <w>
entity <payload> <number> scale <across> <up>
entity <payload> <number> delete
```

`render-region --patches <dir>`, `export-region --patches <dir>` and
the window's Load apply them to the placements read. **Deleting** has
no rule in the format that could be established by structure: no flag
is known to hide an entity, and no shipped entity has a scale of
nothing, a draw distance of nothing or one under 5 m (of 1,699,392
map entities 180,134 state one). A deleted placement is not drawn here
and is written back with a scale of nothing; the window says it is
untested with the game.

**Writing back, on a copy only.** `apply-patches` turns a patch into
an **overlay**: a list of (offset, bytes) to lay over the archive,
which itself is opened for reading only. What it rests on:

- An entity's fields are written at the offsets the map's own
  description of its entity type gives; nothing else of the page
  changes.
- A map's page is one zlib stream. The stream behind it starts at the
  next multiple of 16, and the bytes between are zeros: a page packed
  again has the old stream's length and that padding for room, and
  nothing in the archive may move (that would need the table of
  contents).
- **The archives' pages were packed by libdeflate at its highest
  level**: packing a page as it is gives the file's own stream byte for
  byte, where stock zlib's is longer in nearly every case. So an edited
  page comes out within a few bytes of the old one. Where it is longer
  than the room, a slower packer (zopfli) is tried, whose streams are
  shorter.
- A stream that comes out more than the padding shorter is made longer
  again with empty stored blocks behind its header, so that it ends in
  the old stream's last 16 bytes: a reader that finds the next stream
  by its place (this one does) finds it where it was.
- The check: the overlay is laid over a private copy-on-write mapping
  of the archive and the map is read by the same reader; it must
  unpack to exactly the old pages with the edits. `apply-patches`
  prints that for every map.

**How a layer that runs the title could read through an overlay (a
design note; nothing of it is built, and the title has never read an
edited page).** Such a layer's storage code serves the title's reads of an archive by offset
and length. Behind a switch that names an overlay file, a read would
be answered from the file as now and then have every overlay piece
that overlaps it copied over the answer; the pieces are few, sorted by
offset, and found by a binary search. The overlay is checked against
the archive once (size and header hash) and refused otherwise. Since
the pieces replace streams of the same room, no size or offset the
title knows changes. Open: whether the title checks a page's packed
length or a checksum of the packed bytes anywhere (the table of
contents holds sizes; a stream made longer with empty blocks keeps the
old length to within its last 16 bytes for that reason), and what it
does with an entity of no scale.

**What the game would need to show an edit (an outlook; nothing of it
is built).** A moved, turned or scaled entity of a map needs no more
than the overlay above and a layer that reads through it: the record
keeps its size, the map's page its room. The map's stated extents and
streaming box are not changed; an entity moved far out of them may not
be streamed in where it now stands, so an editor would widen them in
the same page (they are the map type's own members). An interior's
entity cannot be edited per copy: its record is the interior's;
editing it changes every copy, and a change to one copy would need a
new interior definition. A new entity (a duplicate) needs a new
record: the map's page grows past its stream's room, which moves what
follows it in the archive and changes sizes the table of contents
holds, so it is not possible without that table. Deleting safely
needs the title's meaning of the entity flags, or tests in the game.

## Physics

The World view simulates the title's collision, props and walking in a
solver of our own (rapier, `apps/vicegripz/src/physics/`, the only code
that names it): fixed steps of 1/60 s beside the frames, at most four a
frame; **Freeze** in the toolbar holds every body where it is
(`freeze`, `unfreeze` and `step:<n>` in the self-test). Sizes, masses
and surfaces are read from the dump at run time; what is not traced is
said so here.

**Collision** (`vg-content/src/bounds.rs`, `collision.rs`). The map's
collision is the `#bn` members of the native tables (system segments
only), read through the owner's reader (`VG_RPF9_WORKSPACE`). A bound
has a header of 0x70 bytes: +0x10 its kind, +0x11 flags, +0x14 the
radius of a sphere about it, +0x20 the high corner of its box and +0x2c
its margin, +0x30 the low corner and +0x3c a count of references, +0x40
the box's middle and +0x50 its centre of mass. Every map member
surveyed is a composite (kind 6): +0x70 its children, +0x78 their
matrices (64 bytes each: the turned x, y and z axes, then the position;
checked on a fragment's child turned a quarter turn), +0x88 their type
and include bits (two 64-bit words each), +0x98 their number. Its
children are polygon meshes (kind 5, with the title's own tree over
them; kind 4 is the same without the tree, in fragments): +0x88 the
polygons (16 bytes each), +0x90 the step of the vertices' coordinates
and +0xa0 their origin (a vertex is three signed 16-bit numbers times
the step plus the origin), +0xb0 the vertices, +0xd0 and +0xd4 their
numbers, +0xf0 the materials (8 bytes each), +0x118 a material number
per polygon, +0x120 the number of materials. A polygon's fourth byte is
its kind: 0 a triangle (+4 three vertices, +10 the polygons across its
edges, checked to agree), 1 a sphere (+0 its middle, +4 the radius), 2
a capsule (+0 and +8 its ends, +4 the radius), 3 a box (+4 four corners,
each pair's sum less the other's twice an edge; the edges come out
square to each other on the dump's boxes), 4 a cylinder (as a capsule).
In every hundredth member, triangles outnumber boxes forty to one,
boxes capsules three to one, capsules cylinders four to one; spheres
are rare. Fragments add round primitives sized by their header's box
and margin (0 a sphere, 1 a capsule along the box's long side, 2 a
capsule of two radii, 8 a disc, 9 a cylinder); kinds 13 and 14 collide
as their boxes (their shapes are not read).

Which member covers a place is read off its header: one pass reads
every member's first 0x40 bytes (through a writer that stops the
reader once they are in) and keeps the boxes in the cache
(`<archive>.bounds`), about half a minute once. A few percent of the
members hold the origin: they stand in a space of their own, the
interiors' collision, named after the interior it belongs to, and are
placed by each instance of that interior (its turn as stored), found
by name through the names gathered.

The children's type bits most often are 0x3e, 0x3c and 0x02 alone,
then 0x10, 0x1c, 0x20 and rarer ones. A child with 0x02 alone sits
beside one with 0x3c, which lacks it, and 0x3e is both: so 0x02 is
taken for what blocks a walker (the title's "mover"), 0x10 for what
vehicles and props meet; children with neither are left out. **A
stand-in**, read off the pairing, not traced to the title's code.

`vicegripz collision <dump> --center x,y [--radius r] [--balls n]`
reads the collision about a point into the solver and drops balls on
it. Within 150 m of an interior, a beach front and a city street: about
100 to 160 members, 0.4 to 0.6 million triangles and 34,000 to 65,000
primitives, read in 0.1 to 0.5 s and put in the solver in 0.15 to 0.23
s, 80 to 105 MiB; of 100 balls dropped 20 m none fell through; a step
0.2 to 0.5 ms.

**Surfaces** (`vg-content/src/physdata.rs`). The materials file
(`common:/data/materials/materials.meta`) lists each material's name,
friction, elasticity and density. The collision polygons' material
words do not index it: their low 15 bits are evenly set like a hash
(rare flag bits above), and neither the low byte (or 9 or 10 bits) as a
number into the file's order, its names sorted or sorted by hash, nor
the low 15 bits of the names' hashes (joaat, FNV, CRC, the archives'
64-bit hash, with and without case and prefixes) match. **Not
traced**: every collider has the file's `DEFAULT` material.
`data/materials/mbs_material_database.meta` holds soft-body materials
(density, restitution, friction, Young's moduli), for cloth.

**Walking.** **Walk** in the toolbar puts the camera's feet on the
collision and carries out Fly's own motion through a capsule character
(gravity, steps, sliding along walls; `walk`, `stroll:<m/s>:<s>`);
**Solid** makes Fly stop at walls. The capsule is the title's standard
ped's, from `data/pedbounds` of `data.rpf` (a `PSIN` payload; its
members `Radius`, `GroundToRootOffset`, `HeadHeight` above the root,
`KneeHeight`, `Mass`, found by the hashes of their names): it reaches
from the ground to the head, and steps up to the knee height are
climbed (below it the title's ground probe carries a ped). **Stand-ins**:
the eye at the middle of the head's sphere (no eye height is read); the
steepest slope is the solver's default.

**Props** (`vg-content/src/fragment.rs`). A fragment's root: +0x10 its
archetype, +0x28 its children (80 bytes each), +0x36 their number. The
archetype: +0x20 its bound (a composite, one child per piece; so in
nearly all fragments surveyed), +0x40 the moments of inertia and +0x4c
the mass (their inverses at +0x50), +0x60 the gravity factor, the
highest speed and spin, the buoyancy factor, +0x70 six damping vectors
(linear and angular, each a constant, a speed and a squared-speed
term). A child: +0x00 its turn, +0x10 its place, +0x20 its moments of
inertia and +0x2c its mass, +0x30 its bound, +0x38 and +0x40 its type
and include bits, +0x48 its group. The groups lie in place at +0x20
of the root, 0x70 bytes each, their number at +0x34: +0x08 the hash of
the group's name, +0x16 its parent group (0xffff for the root), +0x1a
its first piece and +0x1c the piece after its last, +0x28 its strength
as a half float (-1: it never breaks off); the halves after it (force
carried up and down, joint stiffness, soft angles' limits) are not
read. The fragments placed within 60 m of the eye become bodies once
the collision under them is in, asleep where they stand, with the
fragment's mass, centre of mass (the pieces' by their masses), moments
of inertia, gravity factor and damping (the speed terms' largest
component). **Shove** pushes the prop under the pointer; the groups
that hang on another and are no stronger than the push break off with
the groups hanging on them. **Break** parts it into all its groups
(`shove:<m/s>`, `break`). A moved prop is drawn by its instance's
matrix, which the view sends to the GPU each frame. **Not traced**:
which fragments the title keeps fixed (all are movable here), the
strengths' units (taken as newton seconds of the push), the joints. A
renderer follow-up: the broken parts'
own drawing (per-part transforms); until then a broken prop is drawn
whole with its heaviest part.

Kept simple on purpose: one reader per format, by structure; nothing keyed
on file names; unknown fields are shown as numbers and called unknown.

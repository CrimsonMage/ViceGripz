# ViceGripz

A viewer and editor for the content of an Xbox Series game dump, for Linux.
It reads the files of a dump you supply and shows what is in them, on the
command line and in a window:

- **Textures**: every texture of the streamed texture databases, every mip,
  slice and channel, as a list or as thumbnails, exported as PNG.
- **Models**: read whole from their memory images, with normals, texture
  coordinates, materials (their layers, grime and occlusion) and skeletons,
  drawn on the GPU and exported as glTF (`.glb`) or OBJ.
- **The world map**: the placements of every archive joined to their models,
  on a map that zooms from the whole world down to the street, and in 3D,
  a region at a time or in a **fly mode** over the whole map with levels of
  detail, a minimap and a compass.
- **Scenario points** (where characters do things) with their hours and
  activity groups, and **interactables** (doors, ladders and what the
  player may use), each with the evidence for it, as categories you can
  show, hide and fly to.
- **The Models tab**: every model of the dump in one list, with its stated
  name, category, size and triangles, filtered and sorted, and shown alone
  with its materials, textures and skeleton.
- Shader records with their native GPU programs decoded to text, audio
  banks played and exported as WAV, and placements moved, turned, scaled
  and deleted into **patch files** kept beside the dump (the dump itself is
  never written).

It was developed against one title's dump, and it reads that engine's
formats. `docs/vicegripz.md` describes how each format is read and what
is not readable.

**This repository contains no game files.** You need your own dump of the
game. ViceGripz is not affiliated with or endorsed by the game's developer
or publisher.

## Building

Linux and Rust (the version pinned in `rust-toolchain.toml`; `rustup`
installs it on the first build). A C compiler is needed for one
dependency (libdeflate). The window needs OpenGL and Wayland or X11 at run
time, loaded when it opens, so nothing beyond those libraries has to be
installed to build it.

```sh
cargo build --release -p vicegripz                         # target/release/vicegripz
cargo build --release -p vicegripz --no-default-features   # the command line only, no window
```

## Running

```sh
vicegripz stats  <dump dir>                  # files by kind, textures by format
vicegripz scan   <dump dir>                  # index the archives' payloads (once; resumable)
vicegripz world  <dump dir> [--plot x.png]   # join placements to models, and a picture from above
vicegripz gui    [dump dir]                  # the window (the folder is remembered)
vicegripz list   <file.ttpf>                 # the textures of a texture database
vicegripz export <file.ttpf> <n | id> --out x.png
vicegripz export <file.rpf> <n> --out x.glb [--textures <dump dir>]   # a model
vicegripz --help                             # everything else
```

The full list of commands, and the window's self-test (`gui … --smoke …
--screenshot x.png`), are in `docs/vicegripz.md`.

**The cache folder.** Indexes of the archives and the dictionary of names
are kept in `~/.cache/vicegripz` (`$XDG_CACHE_HOME/vicegripz`, or
`--cache <dir>`), never in the repository. The first scan of a dump takes
a while; later runs read the indexes. They are named by each archive's
name and a fingerprint of the file (size, time, first bytes), not by its
folder, so a dump folder that is renamed or moved is not scanned again;
indexes kept under older names are taken over. On the first run, if that folder is
empty and `~/.cache/victory-view` exists (the folder of the viewer
ViceGripz was split from), its indexes and dictionaries are **copied**
into it, not moved, so the dump is not scanned again. Only files in the
formats this version reads are copied.

**Exports** go where `--out` (or the window's export folder) says, and are
refused inside the repository.

## Controls

| Where | Input | Does |
|---|---|---|
| Anywhere | **Ctrl+B** | fold or unfold the dump's files at the left (folded while a file is open, until you choose; remembered) |
| Anywhere | **Ctrl+Shift+B** | fold or unfold the inspector of the view shown |
| App bar | the segmented views, theme, **Settings**, **?** | switch view; the look; the export folder and shading; the keys |
| Map | wheel, pinch | zoom about the pointer |
| Map | drag | move |
| Map | double-click | zoom in about the click |
| Map | **+**, **−**, **Fit** | zoom about the middle; the whole world again |
| Map | click | pick the middle of the region to load |
| 3D view, fly | **W A S D** | fly forward, left, back, right |
| 3D view, fly | **Q**, **E** | down, up |
| 3D view, fly | **Shift** | four times as fast |
| 3D view, fly | wheel, **+**, **−** | set the speed |
| 3D view | drag | look (fly) or turn about the middle (orbit) |
| 3D view | click | pick a placement; with **Ctrl** or **Shift**, add or take out one |
| 3D view | drag a gizmo arrow or ring | move along that axis, turn about the up axis |
| 3D view | **M** (pointer over the view) | hide or show the minimap |
| Minimap | wheel, **+**, **−** | zoom (60 m to 30 km across) |
| Minimap | click | go there (a flight teleports, an orbit turns about it) |
| Minimap | drag the top-left grip | resize |
| Inspector | **Teleport to** `x, y[, z]` and the arrow (or Enter) | move the eye |
| Inspector | the arrow at the end of a category's row | fly to the nearest one and pick it |
| Inspector | the eye at the start of a category's row | show or hide it |
| Assembled, characters | **Relaxed** / **Bind pose**, **Hide skin under clothes** | the stance; body sections cut to fit the garments |

Edits can be taken back and done again, are listed with a Revert each, and
are saved as patch files in the folder named in **Patches in**.

## Legal stance

- **No game files are shipped.** The repository holds only code and
  documents written for it. You bring your own dump; everything is read
  from it at run time on your machine.
- **No keys and no decryption.** The archives' table of contents is
  encrypted, and ViceGripz never reads it: payloads are found by what
  marks itself in the plain data, and what is encrypted stays closed. No
  key is in this repository, none is looked for, and none is derived.
- **Nothing derived from a dump goes in the repository**: no assets, no
  converted files, no pictures, no lists of names or hashes taken from the
  game. The asset policy is in `CONTRIBUTING.md`, checked on every commit
  by `cargo xtask policy`, and at run time by refusing to write indexes or
  exports inside the source tree.
- **No game or console files at all**, not even format constants: the
  BCPack texture compression's constant tables are read at run time from
  your machine (`~/.local/share/vicegripz/bcpack-tables.bin`, or the path
  in `VG_BCPACK_TABLES`). Without them BCPack textures (about one chunk in
  ten) show an error and everything else works.

## Notice

ViceGripz was split from the content viewer (`victory-view`) of
**[Vulkan-Victory](https://github.com/CrimsonMage/Vulkan-Victory)**, a
compatibility layer that runs an Xbox Series title on a PC through Vulkan,
which in turn builds on **[VIctory](https://github.com/Marvisak/VIctory)**
by Marvisak and its contributors. The BCPack decoder, the shader container
reader and the GFX10 instruction decoder in `crates/vg-gfx10` come from
those projects. The history before the split is in Vulkan-Victory's
repository.

## Credits

WMA Pro's codebook tables (`crates/vg-formats/src/xma/codebooks.rs`) are
FFmpeg's, from `libavcodec/wmaprodata.h`, licensed LGPL-2.1-or-later and
used here under its terms.

The RDNA 2 opcode tables (`crates/vg-gfx10/src/gfx10/isa/`) are generated
from AMD's machine-readable GPU ISA specification (MIT; the notice is in
`isa/mod.rs`).

Developed with [Claude Code](https://claude.com/claude-code).

## License

GPL-3.0-or-later, as Vulkan-Victory and VIctory, from which this code is
derived. See [LICENSE](LICENSE).

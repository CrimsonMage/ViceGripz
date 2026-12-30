<p align="center">
  <img src="docs/assets/vicegripz-banner.webp" alt="ViceGripz" width="100%">
</p>

# ViceGripz

ViceGripz is a Linux and Windows viewer and editor for the content of an Xbox Series
game dump. Point it at your own dump and it reads the archives, textures,
models, shaders, audio and world data directly, without the game running.
It has a command line and a window.

What you can do with it:

- Browse every texture in the streamed texture databases (all mips,
  slices and channels) and export them as PNG.
- Open any model with its materials, textures and skeleton, and export it
  as glTF (`.glb`) or OBJ. Vehicles, weapons and characters can be
  assembled from their parts, and characters can be dressed in the
  game's own outfits.
- Explore the world: a map of every placement that zooms from the whole
  island down to a street, and a 3D view you can load a region at a time
  or fly across the whole map.
- See scenario points (where people sit, work, smoke and so on), doors,
  ladders and other things the player can use, and show, hide or fly to
  each kind.
- Fill the world with parked cars, traffic that drives the road network,
  a car you can drive yourself, and people standing at the scenario
  points.
- Read shader records, play and export audio banks as WAV, and move,
  rotate, scale or delete placements. Edits are saved as patch files next
  to the dump; the dump itself is never modified.

It was built against one game's dump and reads that engine's formats.
[`docs/vicegripz.md`](docs/vicegripz.md) explains how each format is read
and what still can't be.

**This repository contains no game files.** You need your own dump.
ViceGripz is not affiliated with or endorsed by the game's developer or
publisher.

## Building

You need Rust (the version in `rust-toolchain.toml`; rustup installs it
on the first build) and a C compiler for one dependency (libdeflate). On
Linux the window needs Vulkan (or OpenGL) and Wayland or X11 at run time,
and the ALSA headers (`libasound2-dev`) to build. On Windows it needs the
MSVC build tools (Visual Studio's "Desktop development with C++") and
draws with Direct3D 12 or Vulkan.

```sh
cargo build --release -p vicegripz                         # target/release/vicegripz (.exe on Windows)
cargo build --release -p vicegripz --no-default-features   # command line only, no window
```

On Windows, a few things are Linux-only for now: background loading
threads are not lowered in priority, the frame readout shows no CPU
time, and memory figures read `n/a`.

## Getting started

Scan the dump once, then open the window:

```sh
vicegripz scan <dump dir>       # index every archive (resumes if stopped)
vicegripz gui  [dump dir]       # open the window; the folder is remembered
```

The world only includes archives that have been scanned. The window
joins placements to models and gathers names the first time it needs
them; `vicegripz world <dump dir>` and `vicegripz names <dump dir>` do the
same ahead of time and report what they found.

Some data (the vehicle and people model sets, the scenario info, the
collision) is encrypted inside the archives. To read it, set
`VG_RPF9_WORKSPACE` to a workspace folder whose `input` holds the
archives and the game's executable. Without it the window still works,
but there are no parked cars, traffic, people or collision.

## Commands

Run `vicegripz <command> --help` for the options of each.

| Command | What it does |
|---|---|
| `gui [dir]` | The window. `--open <file>` opens a file, `--world x,y,radius` loads a region of it |
| `stats <dir>` | Files under a folder by kind, and textures by format |
| `scan <path>` | Index an archive, or every archive in a folder |
| `world <path>` | Join placements to models; `--plot` draws them from above |
| `names <path>` | Build the name dictionary and report how much of the world it names |
| `list <file>` | The entries of a file: textures, archive payloads, shader records, audio streams |
| `info <file>` | A file's header and a summary of what it holds |
| `export <file> <entry> --out <path>` | Write one entry: a texture (`.png`), a model (`.glb`; `.obj` writes its points only), audio (`.wav`), a shader record (`.txt`) or raw bytes |
| `export-region <path> --center x,y --out x.glb` | The placements around a point as one glTF file |
| `render-region <file> --center x,y --out x.png` | Draw a region in software |
| `check <path>` | Decode every texture and audio stream and count failures |
| `cache-textures <dir>` | Decode all compressed textures ahead of time |
| `collision <dir> --center x,y` | Load the collision around a point into the physics and time it |
| `rpf9 <command>` | List, verify, read, inspect and edit archive entries through their native tables |
| `clips <anim.rpf>` | The animation clip dictionaries |
| `effects <data.rpf>`, `effect-placements` | The particle effect library, and the effects a region places |
| `materials`, `region-materials` | The materials and shaders of a model or a region |
| `catalogue`, `models`, `census`, `types`, `footprints`, `texture-refs` | Surveys of the archives' contents, for format work |
| `apply-patches` | Turn an archive's patch file into an overlay that can be laid over it |
| `title-render` | An experiment: draw a region with the game's own GPU programs |

The window also has a scripted self-test mode (`gui … --smoke <steps>
--screenshot x.png`); the steps are listed in `gui --help` and in
`docs/vicegripz.md`.

### Where files go

Indexes and the name dictionary live in `~/.cache/vicegripz`
(`$XDG_CACHE_HOME/vicegripz`; on Windows `%LOCALAPPDATA%\vicegripz`; or
`--cache <dir>`), never in the
repository. The first scan takes a while; later runs reuse it. Indexes
are keyed by each archive's name and a fingerprint of the file, so
renaming or moving the dump folder doesn't trigger a rescan.

Exports go wherever `--out` (or the window's export folder) says. Writing
inside the repository is refused.

## Controls

| Where | Input | Does |
|---|---|---|
| Anywhere | Ctrl+B | Show or hide the file list on the left |
| Anywhere | Ctrl+Shift+B | Show or hide the inspector on the right |
| Map | Wheel or pinch | Zoom around the pointer |
| Map | Drag | Pan |
| Map | Double-click | Zoom in |
| Map | +, −, Fit | Zoom around the middle, or show the whole world |
| Map | Click | Choose the middle of the region to load |
| 3D view, flying | W A S D | Forward, left, back, right |
| 3D view, flying | Q, E | Down, up |
| 3D view, flying | Shift, Ctrl | Four times as fast, a quarter as fast |
| 3D view, flying | Wheel, +, − | Change the speed |
| 3D view | Drag | Look around (flying) or orbit the middle |
| 3D view | Click | Pick a placement; Ctrl or Shift adds or removes one |
| 3D view | Drag a gizmo arrow or ring | Move along that axis, or turn |
| 3D view | M | Show or hide the minimap |
| 3D view, driving | W / Up, S / Down | Throttle, brake and reverse |
| 3D view, driving | A D / Left Right, Space | Steer, brake |
| Minimap | Wheel, +, − | Zoom |
| Minimap | Click | Go there |
| Minimap | Drag the top-left corner | Resize |
| Inspector | Teleport to `x, y[, z]` | Move the camera |
| Inspector | Arrow at the end of a category | Fly to the nearest one |
| Inspector | Eye at the start of a category | Show or hide it |

Edits can be undone and redone, are listed with a Revert button each, and
are saved as patch files in the folder set under **Patches in**.

## Legal

- **No game files are included.** The repository holds only code and
  documentation. Everything is read from your dump on your machine.
- **Nothing taken from a dump goes into the repository**: no assets,
  converted files, screenshots, or lists of names or hashes. The policy
  is in `CONTRIBUTING.md`, checked on every commit by `cargo xtask
  policy`, and enforced at run time by refusing to write indexes or
  exports inside the source tree.
- **One exception:** the BCPack texture format's constant tables
  (`crates/vg-formats/src/bcpack/bcpack-tables.bin`, about 78 KB) are
  included, by the project owner's decision. They can't be derived and
  are part of the format, not this project's work, so this repository's
  licence doesn't cover them. Set `VG_BCPACK_TABLES` to use another copy.

## Credits

- WMA Pro codebook tables (`crates/vg-formats/src/xma/codebooks.rs`) are
  from FFmpeg's `libavcodec/wmaprodata.h`, LGPL-2.1-or-later, used under
  its terms.
- The RDNA 2 opcode tables (`crates/vg-gfx10/src/gfx10/isa/`) are
  generated from AMD's machine-readable GPU ISA specification (MIT; the
  notice is in `isa/mod.rs`).
- The BCPack decoder follows Tim0219800's `bcpack-decoder` specification
  (MIT) and Microsoft's `silicon-rans` sample decoder (MIT).

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).

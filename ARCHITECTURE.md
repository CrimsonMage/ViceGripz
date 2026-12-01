# ViceGripz Architecture

This document is the ownership map referenced by `AGENTS.md`: the crates,
what each owns and must not own, and the direction of every dependency.
Status: **draft for the user to approve** (2026-11-30). The renderer is
moving from glow to wgpu (branch `render-r1`); where it ends up living is
an open item below.

## Core idea

Everything is read from the user's own dump, on their machine, and drawn by
our own renderer. Nothing from the game is stored in the repository, and
nothing is written into the dump.

```
dump (user's files, read-only)
  │ bytes
  ▼
vg-formats (platform formats) ─┐
vg-game (the title's files) ───┼─► vg-content (models, materials, world, assembly) ─► vicegripz (app)
vg-gfx10 (shader containers) ──┘                                                       ├─ command line
                                                                                       └─ window: egui + wgpu / WGSL
caches, indexes, exports ─► ~/.cache/vicegripz, --out paths (never inside a source tree)
```

## Core rules

- Read-only on the dump: edits are patches beside it, or an overlay file
  written by `apply-patches`; the archives are never rewritten in place.
- Payloads are found by scanning the archives; the table of contents,
  which is encrypted, is read only where the owner's decryption supports it.
- One-way crate DAG; composition only in the app crate.
- Each crate exposes the smallest surface its dependents need.
- Format crates are pure (bytes in, structures out, no I/O); file access,
  caching and memory mapping live in `vg-content`.
- Everything that writes derived data goes through
  `vg_content::ensure_outside_repo`.
- The renderer draws from `vg-content`'s renderer-neutral description
  (meshes, materials, skeletons, placements); it never parses game files
  itself.

## Crates

| crate | owns | must not own |
| --- | --- | --- |
| `vg-formats` | platform-level formats shared by every Xbox Series title: textures (tiling, BC/BCPack decode), XMA audio | the title's files, game semantics, I/O |
| `vg-game` | the title's file formats: archives (`rpf`), texture databases (`ttpf`), audio banks (`adat`), shader records (`sgd5`) | platform formats (formats), I/O, GPU objects |
| `vg-gfx10` | the console's shader containers: native RDNA2 (GFX10) programs, stages, resources, decoded machine code as text | executing or translating shaders, I/O |
| `vg-content` | reading a dump for viewing: archive scans and indexes, texture lookup, models and materials, skeletons, poses and skinning data, assembly (vehicles, weapons, characters, clothing), the world (placements, archetypes, scenarios, map), names dictionary (run time only), patches, caches, the asset-policy guard | GPU resources, drawing, UI |
| `vicegripz` (app) | the composition root: command line (stats, scan, list, export, world, render-region…), the window (egui shell, theme, panels), the renderer (wgpu device, GPU resources, WGSL shaders: hand-written and committed ported families, passes), glTF export | parsing game formats (it asks `vg-content`) |
| `xtask` | policy, code-shape checks (`cargo xtask policy`, `quality`), hooks | runtime code |

## Dependency direction

```
vg-formats ─┐
vg-game ────┼─ vg-content ─ vicegripz (app)
vg-gfx10 ───┘
xtask: none of the above
```

- `vg-content` → `vg-formats`, `vg-game`, `vg-gfx10`.
- `vicegripz` → `vg-content`, `vg-game`.
- `vg-formats`, `vg-game`, `vg-gfx10` depend on no workspace crate.

## Open items

- The renderer: whether it moves out of the app into a `vg-render` crate
  (depending only on `vg-content`'s description), and whether that crate
  is shared with 6StarWarrant's `warrant-render`.
- Ported shader families: where the WGSL sources live once there are more
  than a handful (a `shaders/` folder per family in the renderer).
- Editing: the patch format's scope beyond placements.

# Porting changes from Vulkan-Victory's `victory-view`

ViceGripz was split from Vulkan-Victory
(<https://github.com/CrimsonMage/Vulkan-Victory>) at commit `101c677`
(*victory-view: a map that zooms to the street, a sunset theme, a minimap
and compass over the 3D view*). The history starts fresh here. File names
inside each crate are unchanged, so a later `victory-view` commit maps onto
this tree file for file.

## Paths

| Vulkan-Victory | ViceGripz |
|---|---|
| `apps/victory-view/…` | `apps/vicegripz/…` |
| `crates/victory-content/src/…` | `crates/vg-content/src/…` |
| `crates/victory-game/src/…` | `crates/vg-game/src/…` |
| `crates/victory-formats/src/…` | `crates/vg-formats/src/…` |
| `crates/victory-core/src/policy.rs` | `crates/vg-content/src/policy.rs` (folded in; the only part of `victory-core` the viewer used) |
| `crates/victory-shader/src/dxbc.rs` | `crates/vg-gfx10/src/dxbc.rs` |
| `crates/victory-shader/src/native.rs`, `native/fspx.rs` | `crates/vg-gfx10/src/native.rs`, `native/fspx.rs` |
| `crates/victory-shader/src/gfx10/{mod,fields,opcodes,sp3}.rs` | `crates/vg-gfx10/src/gfx10/…` |
| `docs/viewer.md` | `docs/vicegripz.md` |
| `xtask/src/{policy,quality,complexity}.rs` | `xtask/src/…` (`main.rs` keeps only `policy`, `quality` and `install-hooks`) |
| `.victory-root` | `.vicegripz-root` |

Not carried over: `victory-core`'s `config.rs`, `logging.rs` and `heap.rs`
(the viewer used none of them), the rest of `victory-shader` (the
translation: `vk`, `ir`, `io`, `spill`, `wave`, `dxil`, `sampler`,
`translation_fingerprint`), and every other crate.

## Identifiers

| Vulkan-Victory | ViceGripz |
|---|---|
| `victory_content::…` | `vg_content::…` |
| `victory_game::…` | `vg_game::…` |
| `victory_formats::…` | `vg_formats::…` |
| `victory_core::ensure_outside_repo`, `PolicyError` | `vg_content::ensure_outside_repo`, `PolicyError` |
| `victory_shader::{Container, HwStage, NativeProgram, native_programs, ShaderError, gfx10::…}` | `vg_gfx10::…` (same names) |
| the binary and messages `victory-view` | `vicegripz` (the window's title `ViceGripz`) |
| `VV_FRAMES`, `VV_DUMP`, `VV_NAMES_TOP` | `VG_FRAMES`, `VG_DUMP`, `VG_NAMES_TOP` (any new `VV_*` becomes `VG_*`) |
| `VICTORY_BCPACK_TABLES`, `VICTORY_BCPACK_CASES` | `VG_BCPACK_TABLES`, `VG_BCPACK_CASES` |
| `vg_gfx10::ShaderError::Unsupported` | dropped (only the translator made it) |
| `victory_game::{KnownBuild, KNOWN_BUILDS, identify}` | dropped (the layer's, unused here) |

## Kept as they were

- **On-disk formats** of the cache folder: the magics `VVINDEX1`
  (`scan.rs`), `VVWORLD4` (`world.rs`), `VVINTER5` (`interior.rs`),
  `VVNAMES1` (`names.rs`) and the overlay's `VVOVERLAY1` (`patch.rs`), and
  the files' names. The first four constants are `pub(crate)` here because
  `migrate.rs` reads them. A port that changes one of these formats bumps
  its magic as usual; `migrate.rs` then copies only old files that are
  still in the current format, with no change of its own.
- The patch format: written with the first line `vicegripz patch 1`; files
  starting `victory-view patch 1` are still read (`OLD_FIRST_LINE` in
  `patch.rs`).

## Added here

- `crates/vg-content/src/migrate.rs` and its call in
  `apps/vicegripz/src/items.rs` (`cache()`, `adopt_old_cache`): the first
  run copies `~/.cache/victory-view`'s index, world, interiors and
  dictionary files and `window-state` into an empty `~/.cache/vicegripz`.
- `crates/vg-gfx10/src/lib.rs` (new, small), and two decoder tests changed
  because they went through the translator: `opcodes.rs`'s
  `s_ttracedata_imm_is_sopp_0x28` no longer builds the IR, and
  `fspx.rs`'s `a_container_with_an_accc_part_translates` became
  `a_container_with_an_accc_part_gives_its_program` (decoding instead of
  translating).
- `vg-gfx10`: the unused `gfx10::inline` helper is removed.
- `xtask/src/policy.rs`: the checks for lists of hashes and lists of names.

## Porting a commit

Take the commit's changes to the viewer's paths, rewrite paths and
identifiers with the table above, and apply them. With this file saved as
`port.sed`:

```sed
s#apps/victory-view/#apps/vicegripz/#g
s#crates/victory-content/#crates/vg-content/#g
s#crates/victory-game/#crates/vg-game/#g
s#crates/victory-formats/#crates/vg-formats/#g
s#crates/victory-core/src/policy\.rs#crates/vg-content/src/policy.rs#g
s#crates/victory-shader/src/#crates/vg-gfx10/src/#g
s#docs/viewer\.md#docs/vicegripz.md#g
s/victory_core::ensure_outside_repo/vg_content::ensure_outside_repo/g
s/victory_content/vg_content/g
s/victory-content/vg-content/g
s/victory_game/vg_game/g
s/victory-game/vg-game/g
s/victory_formats/vg_formats/g
s/victory-formats/vg-formats/g
s/victory_shader/vg_gfx10/g
s/victory-shader/vg-gfx10/g
s/victory_view/vicegripz/g
s/victory-view/vicegripz/g
s/\bVV_\([A-Z]\)/VG_\1/g
s/VICTORY_BCPACK/VG_BCPACK/g
```

```sh
git -C <vulkan-victory> format-patch -1 <commit> --stdout -- \
    apps/victory-view crates/victory-content crates/victory-game \
    crates/victory-formats docs/viewer.md \
  | sed -f port.sed > /path/outside/the/repo/port.patch
git apply --check /path/outside/the/repo/port.patch && git apply /path/outside/the/repo/port.patch
```

Checked at the split: the patch of `101c677` rewritten this way applies in
reverse to this tree without a conflict. Expect hand-merging where the
changed lines are among the few edited here (the list above; the top of
`docs/vicegripz.md` and its code map). A commit that makes the viewer use
more of `victory-shader` than the decoder, or more of `victory-core` than
the policy guard, needs that code copied into `vg-gfx10` or `vg-content`
first. Any `victory_*` name, `victory-view` or `VV_` left in the result
(`grep -rn 'victory\|VV_' apps crates`) was missed by the rewrite, apart
from `migrate.rs`, `patch.rs`'s `OLD_FIRST_LINE` and the credit in
`vg-gfx10`'s `lib.rs`, which name the old code on purpose. Then
build, test, and run `cargo xtask policy` and `cargo xtask quality`.

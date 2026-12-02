# ViceGripz Agent Rules

This file is normative. `AGENTS.md` and `ARCHITECTURE.md` are not edited
without the user explicitly asking.

`ARCHITECTURE.md` is the ownership map: what each crate owns, what it must
not own, and the one-way dependency graph. Read it before any change that
adds a crate, moves code between crates, or adds a dependency. Every change
MUST fit it; a change that does not is a question for the user, not a quiet
exception.

`CONTRIBUTING.md` holds the full asset policy and the commands to run
before a change; `docs/vicegripz.md` describes how a dump is read.

## What this project is

ViceGripz is a native Linux viewer and editor for an Xbox Series title's
content files, working from a dump the user supplies, without the title
running. It reads the archives, texture databases, shader records, audio
banks, models and the world's placements, and draws them with **our own
renderer (wgpu, WGSL)**: models, assembled vehicles, weapons and characters,
and the world, flown a region at a time. Edits are written as patches
beside the dump, never into it.

## Code shape (MUST)

Enforced by `cargo xtask quality` (run before every commit; the pre-commit
hook runs it):

- **Lines per `.rs` file:** over **1,000** plans a split (a warning: split
  when next working in the file); over **1,500** MUST be split before the
  change lands.
- **Cognitive complexity per function** (SonarSource): over **15** plans a
  simplification; over **25** MUST be simplified.
- **Cyclomatic complexity per function:** keep it low; over **10** warns.
  Where a high score is the honest shape of the code (a flat lookup table, a
  `match` over an opcode or format list) it may stay, with a one-line comment
  saying why.
- Existing offenders are listed in `xtask/quality-baseline.toml` and may
  only shrink.

## Readable and maintainable (MUST)

All Rust and WGSL stays human readable and maintainable: someone new to a
file should be able to follow it without the author.

- **Names say what things are**: types, functions and variables named for
  their meaning in the domain (`vertex_count`, not `s64` or `v3`); no
  register-style or single-letter names outside short closures and loop
  indices. Ported shaders get named inputs and steps, not decompiler names.
- **Every module starts with a `//!` comment** saying what it owns; every
  public item has a `///` comment. Comments explain *why* and the non-obvious
  *what*, not the syntax.
- **Small, single-purpose functions**; prefer early returns and plain
  `match` over deep nesting.
- **Idiomatic Rust, clippy clean** with both feature sets
  (`cargo clippy --workspace --all-targets -- -D warnings`, and again with
  `--no-default-features`): no warnings left behind.
- **No clever indirection**: no macros where a function does, no generated
  Rust committed, no hidden global state; configuration flows through
  explicit parameters or the app's settings.
- **`unsafe` only where the platform requires it**, kept small, each block
  with a `// SAFETY:` comment stating the invariant.
- **Tests beside the code** on synthetic data for logic that can be tested
  without a dump (formats, decoders, scene math, materials); a bug fix adds
  the test that would have caught it. Tests that need a real dump take its
  path from an environment variable, are `#[ignore]`d, and assert on
  properties, never snapshots.
- Machine-generated code (bindings, tables) lives outside hand-written
  modules, is marked as generated, and is never edited by hand.

## Rules (MUST)

- **No game data in the repository:** no game files, extracted or converted
  assets, pictures of the game, decompiled or disassembled shader text,
  extracted tables (the one exception: the BCPack format's constant
  tables, `crates/vg-formats/src/bcpack/bcpack-tables.bin`, by the
  owner's decision), lists of names
  or hashes, or coordinates. Generated output (caches, indexes, exports, screenshots) lives
  outside the tree; `cargo xtask policy` enforces this.
- **Ported shaders:** WGSL ports of the title's shaders may be committed
  (the user's decision), written by hand as readable WGSL with named
  inputs, but no massive generated shader files: commit hand-written or
  hand-tuned sources and families, generate the rest locally.
- **Dependency direction:** the crate graph is a one-way DAG
  (`ARCHITECTURE.md`); no back edges, no convenience re-exports that hide
  one.
- **Licensing:** GPL-3.0-or-later.
- **Commits:** no attribution or co-author trailers. Commit and push only
  when the user asks.
- **Measure, don't guess:** a performance claim needs a measurement that
  beats the run-to-run spread (repeated runs, or per-pass GPU time).

## Working on this machine

- **Never open a window on the user's desktop.** Run the window headless in
  a nested compositor (`kwin_wayland --virtual --no-lockscreen`) for
  self-tests and screenshots. Without `--no-lockscreen` the nested session
  locks with the desktop and the window never draws.
- Heavy jobs (builds, tests, headless window runs, bulk tools) run one at a
  time behind `flock /tmp/claude-1000/victory-heavy.lock`, memory-capped with
  `systemd-run --user --scope -p MemoryMax=8G -p MemorySwapMax=0`; cargo
  at `-j4`.
- Stop processes by PID, never by pattern (`pkill -f`).
- Other sessions (6StarWarrant) share the machine and the lock: wait for
  it, never bypass it.

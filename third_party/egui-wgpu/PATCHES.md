# egui-wgpu 0.38.0, with one local change

This is egui-wgpu 0.38.0 as published on crates.io (MIT OR Apache-2.0;
the licence texts are `LICENSE-MIT.txt` and `LICENSE-APACHE.txt`), used
in place of the published crate through `[patch.crates-io]` in the
workspace's `Cargo.toml`. The workspace leaves this folder out of its
members, and `cargo xtask quality` does not measure it. Only
`src/winit.rs` differs from the published crate.

## The change

Upstream calls `window.pre_present_notify()` before every present. On
Wayland that asks the compositor for a frame callback, and winit holds
back the next redraw until the callback comes. So at most one frame is
in flight, and every frame waits for the compositor's next cycle after
its own work: on KWin at 144 Hz that added about 6.6 ms to every frame
of the viewer's city drive (frames of 13 ms where the work took 6.5).

The change makes that call depend on a setting:
`egui_wgpu::winit::set_compositor_wait_every(n)`. `1`, the default,
calls it on every present as upstream does; `n` calls it on one present
in `n`; `0` never calls it. The viewer sets it each frame
(`apps/vicegripz/src/gui/mod.rs`, `pace_present`): `0` while its window
has focus and `1` while it doesn't. A minimised window loses focus and
gets no frame callbacks, so it stops drawing until it is shown again; a
window that never waits keeps drawing while minimised (about 29 frames a
second on the test machine). `VG_COMPOSITOR_WAIT=1` makes the viewer
wait on every present again. On X11, Windows and macOS the call does
nothing, so neither does the setting.

## Re-applying it on an egui upgrade

1. Copy the new egui-wgpu from the registry
   (`~/.cargo/registry/src/*/egui-wgpu-<version>/`): its `src/`,
   `Cargo.toml` and `README.md`, over this folder's. Keep this file and
   the two licence texts.
2. In `src/winit.rs`, add after the `use` lines the two statics,
   `set_compositor_wait_every` and `compositor_wait_due` (copy them from
   the old `src/winit.rs`), and wrap the `window.pre_present_notify();`
   before the present in `if compositor_wait_due() { ... }`.
3. Change the version in this file's heading, build, and check on
   Wayland that the window reaches the display's rate with focus and
   draws nothing while minimised.

If upstream gains its own way to skip the call, use that and drop this
folder and the `[patch.crates-io]` entry.

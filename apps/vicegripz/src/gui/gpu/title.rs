//! The title-shader reference path: a region drawn offline by **the
//! title's own programs**, decompiled into naga IR by 6StarWarrant's
//! shader lab, read at run time from the lab's snapshot (`VG_TITLE_PACK`,
//! never part of this repository), to compare against the WGSL renderer.
//! It is a reference tool only (`vicegripz title-render`): the window
//! draws everything with the hand-written WGSL families and never goes
//! through this path. A pair of a mesh program and a G-buffer pixel
//! program per material shader, the title's root signature and tables
//! emulated binding by binding, the G-buffer in the title's formats. What
//! is not translated is skipped and counted, never drawn another way.
//!
//! - `pack.rs`, `index.rs`: the lab's IR pack and its record of each
//!   program's bindings;
//! - `catalogue.rs`: a material's pair, or why there is none;
//! - `fallback.rs`: the bounded record of what was not drawn, for the lab;
//! - `programs.rs`: a material shader's G-buffer pair;
//! - `interface.rs`: the packed interpolants split so the pair meets;
//!   `link.rs`: the lab's own pair linker, for packs that name the forms;
//!   `computeform.rs`: a mesh program over its budgets drawn through the
//!   lab's compute form and its pull vertex program (`pullvs.rs`, the
//!   lab's own);
//! - `bindings.rs`, `emulate.rs`, `resources.rs`, `camera.rs`: what each
//!   binding is and is fed; `descriptors.rs`: the console's descriptor
//!   words of what is bound (the lab's contract 9);
//! - `pipeline.rs`, `upload.rs`, `draw.rs`, `device.rs`: the pipelines,
//!   what is uploaded, the draws, the device;
//! - `probe.rs`: a pixel program made to show its inputs;
//! - `command.rs`: `vicegripz title-render`.

mod bindings;
mod blend;
mod camera;
mod capture;
mod capture_run;
mod catalogue;
mod computeform;
mod descriptors;
pub mod command;
pub mod device;
mod draw;
mod emulate;
mod fallback;
mod index;
mod interface;
mod link;
mod linksem;
mod pack;
mod pipeline;
mod probe;
mod pullvs;
mod programs;
mod prune;
mod resources;
mod room;
mod upload;

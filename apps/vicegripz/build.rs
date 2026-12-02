//! Packs the views' WGSL programs (`src/gui/gpu/sources.rs`) as naga IR,
//! parsed and validated here, into the build's output, where the app
//! embeds it: the running viewer makes its shader modules from the IR and
//! never parses WGSL (`src/gui/gpu/program_cache`). A source that does not
//! parse or validate stops the build with naga's message.

use std::path::Path;

#[path = "src/gui/gpu/sources.rs"]
#[cfg(feature = "gui")]
mod sources;

// The pack's format, shared with the app (which reads what this writes).
#[path = "src/gui/gpu/program_cache/ir_pack.rs"]
#[cfg(feature = "gui")]
#[allow(dead_code)]
mod ir_pack;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=src/gui/gpu/sources.rs");
    println!("cargo::rerun-if-changed=src/gui/gpu/program_cache/ir_pack.rs");
    watch_wgsl(Path::new("src/gui/gpu"));
    #[cfg(feature = "gui")]
    write_pack();
}

/// Asks for a new run when any WGSL file under `folder` changes.
fn watch_wgsl(folder: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for path in entries.flatten().map(|entry| entry.path()) {
        if path.is_dir() {
            watch_wgsl(&path);
        } else if path.extension().is_some_and(|extension| extension == "wgsl") {
            println!("cargo::rerun-if-changed={}", path.display());
        }
    }
}

/// Parses and validates every program and writes the pack to
/// `OUT_DIR/programs.irpack`.
#[cfg(feature = "gui")]
fn write_pack() {
    let mut programs = Vec::new();
    for &(name, source) in sources::ALL {
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|error| panic!("program {name}: {}", error.emit_to_string(source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|error| panic!("program {name}: {}", error.emit_to_string(source)));
        let ir = bincode::serialize(&module).unwrap_or_else(|error| panic!("program {name}: the IR not written ({error})"));
        programs.push((ir_pack::source_hash(source), ir));
    }
    let out = std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR");
    let path = Path::new(&out).join("programs.irpack");
    std::fs::write(&path, ir_pack::write(&programs)).unwrap_or_else(|error| panic!("{} not written ({error})", path.display()));
}

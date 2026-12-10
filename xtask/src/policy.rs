//! `cargo xtask policy`: the asset policy of CONTRIBUTING.md, checked on
//! every file of the repository (or every staged file, from the hook).
//!
//! It is an allowlist. A file passes only if it has an allowed type, is
//! small, is text, starts with no known binary signature, holds no long
//! run of hex or base64, and is neither a list of hashes nor a list of
//! names: the shapes game data takes when it is pasted into text.

use std::collections::HashSet;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

/// The largest file allowed.
const MAX_BYTES: usize = 512 * 1024;

/// The longest run of hex or base64 characters allowed.
const MAX_ENCODED_RUN: usize = 512;

/// The most distinct hash-sized hex numbers a file may hold.
const MAX_HASHES: usize = 64;

/// The most lines a file may have that are one asset-like name each:
/// high enough for ordinary code and lists, low enough to catch a pasted
/// dump of names (raised from 100 at the project owner's request, 2026-12-02).
const MAX_NAME_LINES: usize = 2000;

/// File types allowed, by extension.
const ALLOWED_EXTENSIONS: &[&str] = &[
    "rs", "wgsl", "toml", "lock", "md", "txt", "json", "yml", "yaml", "sh",
];

/// Files without an allowed extension that are allowed by name.
const ALLOWED_NAMES: &[&str] = &[
    "LICENSE",
    ".gitignore",
    ".gitattributes",
    ".vicegripz-root",
    "pre-commit",
];

/// The project's own artwork, allowed by exact path: pictures we made,
/// never anything from a game. Each must be a WebP picture within
/// `MAX_BYTES`; nothing else about it is checked.
const OWN_ARTWORK: &[&str] = &["docs/assets/vicegripz-banner.webp"];

/// The fonts the window ships (the project owner's decision,
/// 2026-12-10): Noto Sans and Noto Sans Mono from the Noto project's
/// releases, under the SIL Open Font License 1.1 (`OFL.txt` beside
/// them), subset to Latin and punctuation. Allowed by exact path; each
/// must be a TrueType font within `MAX_BYTES`.
const BUNDLED_FONTS: &[&str] = &[
    "apps/vicegripz/assets/fonts/NotoSans-Regular.ttf",
    "apps/vicegripz/assets/fonts/NotoSans-Medium.ttf",
    "apps/vicegripz/assets/fonts/NotoSansMono-Regular.ttf",
];

/// The one game-format file allowed, by exact path and exact size: the
/// BCPack format's constant tables, which cannot be derived and ship by
/// the project owner's decision (2026-12-01). Nothing else of this kind
/// is accepted.
const FORMAT_TABLES: (&str, usize) = ("crates/vg-formats/src/bcpack/bcpack-tables.bin", 77_982);

/// Leading bytes of formats that are never allowed: the title's
/// containers and common media, archive and executable formats.
const SIGNATURES: &[(&[u8], &str)] = &[
    (b"RPF", "an archive"),
    (b"RDS5", "a texture database"),
    (b"SGD5", "shader records"),
    (b"DXBC", "a shader container"),
    (b"DDS ", "a DDS texture"),
    (b"\x89PNG", "a PNG picture"),
    (b"\xFF\xD8\xFF", "a JPEG picture"),
    (b"GIF8", "a GIF picture"),
    (b"RIFF", "a RIFF file (audio or video)"),
    (b"OggS", "an Ogg stream"),
    (b"fLaC", "a FLAC stream"),
    (b"BIK", "a Bink video"),
    (b"KB2", "a Bink video"),
    (b"glTF", "a glTF model"),
    (b"PK\x03\x04", "a zip archive"),
    (b"\x1F\x8B", "a gzip stream"),
    (b"\x28\xB5\x2F\xFD", "a zstd stream"),
    (b"7z\xBC\xAF", "a 7-zip archive"),
    (b"\x7FELF", "an executable"),
    (b"MZ", "an executable"),
];

/// Checks every tracked file, or with `staged` every file staged for
/// commit as it is staged; fails if any breaks the policy.
pub fn run(root: &Path, staged: bool) -> Result<()> {
    let files = list_files(root, staged)?;
    let mut failures = 0;
    for path in &files {
        let Some(content) = read(root, path, staged)? else {
            continue;
        };
        for problem in check(path, &content) {
            eprintln!("policy: {path}: {problem}");
            failures += 1;
        }
    }
    if failures > 0 {
        bail!("{failures} asset-policy problem(s); see CONTRIBUTING.md");
    }
    println!("policy: {} files checked, all allowed", files.len());
    Ok(())
}

/// The repository's files: tracked ones, or those staged for commit
/// (added, copied, changed or renamed).
pub fn list_files(root: &Path, staged: bool) -> Result<Vec<String>> {
    let args: &[&str] = if staged {
        &["diff", "--cached", "--name-only", "--diff-filter=ACMR", "-z"]
    } else {
        &["ls-files", "-z"]
    };
    let listing = git(root, args)?.context("git could not list the files")?;
    Ok(listing
        .split(|&byte| byte == 0)
        .filter(|name| !name.is_empty())
        .map(|name| String::from_utf8_lossy(name).into_owned())
        .collect())
}

/// A file's bytes, from the index when `staged`; `None` for a tracked
/// file deleted from the working tree.
fn read(root: &Path, path: &str, staged: bool) -> Result<Option<Vec<u8>>> {
    if staged {
        return git(root, &["show", &format!(":{path}")]);
    }
    match std::fs::read(root.join(path)) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("reading {path}")),
    }
}

/// What git printed, or `None` if it failed.
pub fn git(root: &Path, args: &[&str]) -> Result<Option<Vec<u8>>> {
    let output = Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .context("running git")?;
    Ok(output.status.success().then_some(output.stdout))
}

/// Everything wrong with the file at `path` holding `content`; empty if it
/// is allowed.
pub fn check(path: &str, content: &[u8]) -> Vec<String> {
    if OWN_ARTWORK.contains(&path) {
        return check_own_artwork(content);
    }
    if path == FORMAT_TABLES.0 {
        return check_format_tables(content);
    }
    if BUNDLED_FONTS.contains(&path) {
        return check_bundled_font(content);
    }
    let mut problems = Vec::new();
    if !allowed_type(path) {
        problems.push("a file type the policy does not allow".to_owned());
    }
    if content.len() > MAX_BYTES {
        problems.push(format!("larger than {} KiB", MAX_BYTES / 1024));
    }
    if let Some((_, what)) = SIGNATURES.iter().find(|(magic, _)| content.starts_with(magic)) {
        problems.push(format!("starts like {what}"));
    }
    let text = match std::str::from_utf8(content) {
        Ok(text) if !text.contains('\0') => text,
        _ => {
            problems.push("binary data (not UTF-8 text)".to_owned());
            return problems;
        }
    };
    let run = longest_encoded_run(text);
    if run > MAX_ENCODED_RUN {
        problems.push(format!("a run of {run} hex or base64 characters"));
    }
    let hashes = distinct_hashes(text);
    if hashes > MAX_HASHES {
        problems.push(format!("a list of hashes ({hashes} distinct hash-sized numbers)"));
    }
    // Cargo writes the lock file; its one-name lines are the crates the
    // build depends on, not names from a dump (the user's decision,
    // 2026-12-02). Every other check still applies to it.
    let names = if path == "Cargo.lock" { 0 } else { name_lines(text) };
    if names > MAX_NAME_LINES {
        problems.push(format!("a list of names ({names} lines of one name each)"));
    }
    problems
}

/// One of [`OWN_ARTWORK`]: a WebP picture no larger than `MAX_BYTES`.
fn check_own_artwork(content: &[u8]) -> Vec<String> {
    let mut problems = Vec::new();
    let is_webp = content.len() >= 12 && content[..4] == *b"RIFF" && content[8..12] == *b"WEBP";
    if !is_webp {
        problems.push("project artwork must be a WebP picture".to_owned());
    }
    if content.len() > MAX_BYTES {
        problems.push(format!("larger than {} KiB", MAX_BYTES / 1024));
    }
    problems
}

/// One of [`BUNDLED_FONTS`]: a TrueType font (its version tag first) no
/// larger than `MAX_BYTES`.
fn check_bundled_font(content: &[u8]) -> Vec<String> {
    let mut problems = Vec::new();
    if !content.starts_with(&[0x00, 0x01, 0x00, 0x00]) {
        problems.push("a bundled font must be a TrueType font".to_owned());
    }
    if content.len() > MAX_BYTES {
        problems.push(format!("larger than {} KiB", MAX_BYTES / 1024));
    }
    problems
}

/// [`FORMAT_TABLES`]: the BCPack table file, at exactly its size.
fn check_format_tables(content: &[u8]) -> Vec<String> {
    if content.len() == FORMAT_TABLES.1 {
        Vec::new()
    } else {
        vec![format!("the BCPack tables must be exactly {} bytes", FORMAT_TABLES.1)]
    }
}

fn allowed_type(path: &str) -> bool {
    let path = Path::new(path);
    let by_extension = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| ALLOWED_EXTENSIONS.contains(&e));
    let by_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| ALLOWED_NAMES.contains(&n));
    by_extension || by_name
}

/// The longest stretch of characters that could be hex or base64.
fn longest_encoded_run(text: &str) -> usize {
    let encoded = |c: char| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=');
    text.split(|c: char| !encoded(c))
        .map(str::len)
        .max()
        .unwrap_or(0)
}

/// How many distinct numbers of 8 or 16 hex digits (a 32- or 64-bit hash
/// written out) the text holds. A number counts if it has a `0x` prefix or
/// a letter among its digits, so plain decimal numbers do not.
fn distinct_hashes(text: &str) -> usize {
    let mut seen = HashSet::new();
    for word in text.split(|c: char| !c.is_ascii_alphanumeric()) {
        let (digits, prefixed) = match word.strip_prefix("0x").or_else(|| word.strip_prefix("0X")) {
            Some(rest) => (rest, true),
            None => (word, false),
        };
        let sized = matches!(digits.len(), 8 | 16);
        let hex = digits.chars().all(|c| c.is_ascii_hexdigit());
        let lettered = digits.chars().any(|c| c.is_ascii_alphabetic());
        if sized && hex && (prefixed || lettered) {
            seen.insert(digits.to_ascii_lowercase());
        }
    }
    seen.len()
}

/// How many lines are one asset-like name and nothing else: lower-case
/// letters, digits and underscores with at least one underscore, maybe a
/// file extension, maybe quoted and followed by a comma.
fn name_lines(text: &str) -> usize {
    text.lines().filter(|line| is_name_line(line)).count()
}

fn is_name_line(line: &str) -> bool {
    let item = line.trim().trim_end_matches(',').trim_matches(|c| c == '"' || c == '\'');
    let (stem, extension) = item.split_once('.').unwrap_or((item, ""));
    let name_char = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
    let stem_ok = stem.len() >= 3 && stem.contains('_') && stem.chars().all(name_char);
    let extension_ok = extension.chars().all(|c| c.is_ascii_alphanumeric());
    stem_ok && extension_ok && !stem.starts_with('_')
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The repository itself passes, wherever the tests run.
    #[test]
    fn repository_passes_policy() {
        run(&crate::workspace_root(), false).unwrap();
    }

    /// A lock file's dependency lines: more one-name lines than the limit.
    fn many_crate_lines() -> String {
        (0..=MAX_NAME_LINES * 2).map(|n| format!(" \"crate_name_{n}\",\n")).collect()
    }

    #[test]
    fn the_lock_file_skips_only_the_name_list_check() {
        let lines = many_crate_lines();
        assert!(check("Cargo.lock", lines.as_bytes()).is_empty());
        let hex_run = format!("{lines}checksum = \"{}\"\n", "ab".repeat(MAX_ENCODED_RUN));
        assert!(check("Cargo.lock", hex_run.as_bytes()).iter().any(|p| p.contains("hex or base64")));
        let signed = [b"RPF".as_slice(), lines.as_bytes()].concat();
        assert!(check("Cargo.lock", &signed).iter().any(|p| p.contains("starts like")));
    }

    #[test]
    fn other_files_with_a_list_of_names_still_fail() {
        let lines = many_crate_lines();
        for path in ["docs/names.txt", "crates/Cargo.lock.txt", "apps/x/Cargo.toml", "sub/Cargo.lock"] {
            assert!(check(path, lines.as_bytes()).iter().any(|p| p.contains("a list of names")), "{path}");
        }
    }

    #[test]
    fn source_and_documents_pass() {
        assert!(check("crates/x/src/lib.rs", b"//! A module.\npub fn f() {}\n").is_empty());
        assert!(check("docs/notes.md", "# Notes\n\nPlain text, \u{e9}.\n".as_bytes()).is_empty());
        assert!(check(".githooks/pre-commit", b"#!/bin/sh\n").is_empty());
    }

    #[test]
    fn data_files_fail() {
        assert!(!check("x.png", b"\x89PNG\r\n").is_empty());
        assert!(!check("texture.dds", b"DDS ").is_empty());
        assert!(!check("notes.txt", b"RPF8 looks like an archive").is_empty());
        assert!(!check("blob.rs", &[0x66, 0x00, 0x67]).is_empty());
        assert!(!check("big.txt", &vec![b'a'; MAX_BYTES + 1]).is_empty());
    }

    #[test]
    fn only_listed_artwork_may_be_a_picture() {
        let webp = b"RIFF\x10\0\0\0WEBPVP8 ";
        assert!(check("docs/assets/vicegripz-banner.webp", webp).is_empty());
        assert!(!check("docs/assets/other.webp", webp).is_empty());
        assert!(!check("docs/assets/vicegripz-banner.webp", b"\x89PNG\r\n").is_empty());
    }

    #[test]
    fn only_the_listed_fonts_may_be_a_font() {
        let font = b"\x00\x01\x00\x00\x00\x10";
        assert!(check(BUNDLED_FONTS[0], font).is_empty());
        assert!(!check("apps/vicegripz/assets/fonts/Other.ttf", font).is_empty());
        assert!(!check(BUNDLED_FONTS[0], b"\x89PNG\r\n").is_empty());
        assert!(!check(BUNDLED_FONTS[1], &[&font[..], &vec![0; MAX_BYTES]].concat()).is_empty());
    }

    #[test]
    fn only_the_bcpack_tables_may_be_a_format_file() {
        let tables = vec![7u8; FORMAT_TABLES.1];
        assert!(check(FORMAT_TABLES.0, &tables).is_empty());
        assert!(!check(FORMAT_TABLES.0, &tables[1..]).is_empty());
        assert!(!check("crates/vg-formats/src/other-tables.bin", &tables).is_empty());
    }

    #[test]
    fn encoded_data_in_text_fails() {
        let blob = format!("const BLOB: &str = \"{}\";\n", "QUJD".repeat(200));
        assert!(!check("blob.rs", blob.as_bytes()).is_empty());
        let short = format!("const OK: &str = \"{}\";\n", "QUJD".repeat(20));
        assert!(check("ok.rs", short.as_bytes()).is_empty());
    }

    /// `n` made-up hex numbers of `digits` digits, one per line.
    fn made_up_hashes(n: u32, digits: usize) -> String {
        (0..n)
            .map(|i| {
                let value = u64::from(i).wrapping_mul(0x9E37_79B9_7F4A_7C15);
                format!("0x{:0width$x},\n", value >> (64 - 4 * digits), width = digits)
            })
            .collect()
    }

    #[test]
    fn lists_of_hashes_fail() {
        assert!(!check("ids.rs", made_up_hashes(65, 8).as_bytes()).is_empty());
        assert!(!check("ids.rs", made_up_hashes(65, 16).as_bytes()).is_empty());
        assert!(check("ids.rs", made_up_hashes(64, 8).as_bytes()).is_empty());
        let decimal: String = (10_000_000..10_000_100).map(|n| format!("{n}\n")).collect();
        assert!(check("numbers.txt", decimal.as_bytes()).is_empty());
    }

    #[test]
    fn lists_of_names_fail() {
        let over = MAX_NAME_LINES + 1;
        let names: String = (0..over).map(|i| format!("\"prop_thing_{i:04}\",\n")).collect();
        assert!(!check("names.rs", names.as_bytes()).is_empty());
        let files: String = (0..over).map(|i| format!("v_room_{i}.ydr\n")).collect();
        assert!(!check("names.txt", files.as_bytes()).is_empty());
        let few: String = (0..MAX_NAME_LINES).map(|i| format!("prop_thing_{i}\n")).collect();
        assert!(check("names.txt", few.as_bytes()).is_empty());
    }

    #[test]
    fn unknown_types_fail() {
        assert!(!check("model.ydr", b"text").is_empty());
        assert!(!check("README", b"text").is_empty());
    }
}

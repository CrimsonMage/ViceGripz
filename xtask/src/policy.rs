//! Rule #1, statically: the repository only ever contains small text files
//! that we wrote. See the asset policy in CONTRIBUTING.md.
//!
//! This is an allowlist, not a blocklist: a file passes only if its name is
//! on the list, it is not too big, it is text, and it does not smuggle data
//! inside text: long hex/base64 runs, lists of hashes (many distinct
//! hash-sized hex numbers), or lists of names (many lines that are each one
//! asset-like name and nothing else).

use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

const MAX_FILE_SIZE: usize = 512 * 1024;
const MAX_ENCODED_RUN: usize = 512;
/// Distinct hash-sized hex numbers (8 or 16 digits) a file may hold.
const MAX_HASHES: usize = 64;
/// Lines that are one name and nothing else a file may hold.
const MAX_NAME_LINES: usize = 100;

const ALLOWED_EXTENSIONS: &[&str] = &["rs", "toml", "md", "txt", "lock", "yml", "yaml", "json", "sh", "wgsl"];
const ALLOWED_NAMES: &[&str] = &[
    ".gitignore",
    ".gitattributes",
    ".editorconfig",
    ".vicegripz-root",
    "pre-commit",
    "LICENSE",
    "LICENSE-MIT",
    "LICENSE-APACHE",
];

/// Paths explicitly exempted, with a reason. Keep this empty if at all possible.
const EXCEPTIONS: &[(&str, &str)] = &[];

/// Signatures of formats that must never be committed.
const FORBIDDEN_MAGIC: &[(&[u8], &str)] = &[
    (b"MZ", "PE executable"),
    (b"DXBC", "shader container"),
    (b"DDS ", "DDS texture"),
    (b"RIFF", "RIFF (audio/video)"),
    (b"BC\xC0\xDE", "LLVM bitcode"),
    (b"Microsoft C/C++ MSF", "PDB"),
    (b"!<arch>", "library archive"),
    (b"PK\x03\x04", "zip"),
    (b"7z\xBC\xAF", "7-zip"),
    (b"MSCF", "cabinet"),
    (b"\xD0\xCF\x11\xE0", "MSI/OLE"),
];

pub fn run(root: &Path, staged: bool) -> Result<()> {
    let files = list_files(root, staged)?;
    let mut violations = Vec::new();
    for path in &files {
        if EXCEPTIONS.iter().any(|(p, _)| p == path) {
            continue;
        }
        let content = if staged {
            let out = Command::new("git")
                .args(["show", &format!(":{path}")])
                .current_dir(root)
                .output()?;
            if !out.status.success() {
                continue; // deleted in the index
            }
            out.stdout
        } else {
            match std::fs::read(root.join(path)) {
                Ok(c) => c,
                Err(_) => continue,
            }
        };
        for problem in check(path, &content) {
            violations.push(format!("{path}: {problem}"));
        }
    }
    if violations.is_empty() {
        println!("asset policy: {} files ok", files.len());
        return Ok(());
    }
    for v in &violations {
        eprintln!("POLICY: {v}");
    }
    bail!(
        "{} asset-policy violation(s). Nothing from the game may be committed; \
         see the asset policy in CONTRIBUTING.md",
        violations.len()
    )
}

pub(crate) fn list_files(root: &Path, staged: bool) -> Result<Vec<String>> {
    let git = |args: &[&str]| -> Result<Option<Vec<String>>> {
        let out = Command::new("git")
            .args(args)
            .current_dir(root)
            .output()
            .context("running git")?;
        if !out.status.success() {
            return Ok(None);
        }
        Ok(Some(
            out.stdout
                .split(|&b| b == 0)
                .filter(|s| !s.is_empty())
                .map(|s| String::from_utf8_lossy(s).replace('\\', "/"))
                .collect(),
        ))
    };
    if staged {
        return git(&[
            "diff",
            "--cached",
            "--name-only",
            "--diff-filter=ACMR",
            "-z",
        ])?
        .context("--staged needs a git repository");
    }
    if let Some(mut tracked) = git(&[
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
    ])? {
        tracked.sort();
        tracked.dedup();
        return Ok(tracked);
    }
    // Not a git repository: walk everything except build output.
    Ok(walkdir::WalkDir::new(root)
        .into_iter()
        .filter_entry(|e| !matches!(e.file_name().to_str(), Some("target" | ".git")))
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| {
            e.path()
                .strip_prefix(root)
                .ok()
                .map(|p| p.to_string_lossy().replace('\\', "/"))
        })
        .collect())
}

/// All problems with one file. Pure, for testing.
pub fn check(path: &str, content: &[u8]) -> Vec<String> {
    let mut problems = Vec::new();
    let name = path.rsplit('/').next().unwrap_or(path);
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    let allowed = ALLOWED_NAMES.contains(&name)
        || ext
            .as_deref()
            .is_some_and(|e| ALLOWED_EXTENSIONS.contains(&e));
    if !allowed {
        problems.push("file type not on the allowlist".to_owned());
    }
    if content.len() > MAX_FILE_SIZE {
        problems.push(format!(
            "{} bytes exceeds the {MAX_FILE_SIZE}-byte limit",
            content.len()
        ));
    }
    for (magic, what) in FORBIDDEN_MAGIC {
        if content.starts_with(magic) {
            problems.push(format!("looks like a {what}"));
        }
    }
    if content.contains(&0) {
        problems.push("binary content (NUL bytes)".to_owned());
    } else {
        if let Some(run) = longest_encoded_run(content)
            && run > MAX_ENCODED_RUN
        {
            problems.push(format!("{run}-character hex/base64 run (embedded data?)"));
        }
        let text = String::from_utf8_lossy(content);
        let hashes = distinct_hashes(&text);
        if hashes > MAX_HASHES {
            problems.push(format!("{hashes} distinct hash-sized hex numbers (a list of hashes?)"));
        }
        let names = name_lines(&text);
        if names > MAX_NAME_LINES {
            problems.push(format!("{names} lines that are one name each (a list of names?)"));
        }
    }
    problems
}

/// Distinct numbers of 8 or 16 hex digits (with or without `0x`, `_`
/// separators taken out) that hold a digit and a letter: what hashes of
/// names look like, and what code's own constants rarely do.
fn distinct_hashes(text: &str) -> usize {
    let mut seen = std::collections::BTreeSet::new();
    for token in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
        let digits = token.strip_prefix("0x").unwrap_or(token).replace('_', "");
        let hex = digits.bytes().all(|b| b.is_ascii_hexdigit());
        let mixed = digits.bytes().any(|b| b.is_ascii_digit())
            && digits.bytes().any(|b| b.is_ascii_alphabetic());
        if hex && mixed && matches!(digits.len(), 8 | 16) {
            seen.insert(digits.to_ascii_lowercase());
        }
    }
    seen.len()
}

/// Lines that are one asset-like name and nothing else: a word of letters,
/// digits and `_ . / : -` that holds an `_` or a digit, five characters or
/// more (what a dump of names has, one per line).
fn name_lines(text: &str) -> usize {
    text.lines()
        .map(str::trim)
        .filter(|l| {
            l.len() >= 5
                && l.chars().all(|c| c.is_ascii_alphanumeric() || "_./:-".contains(c))
                && l.chars().any(|c| c == '_' || c.is_ascii_digit())
                && l.chars().any(|c| c.is_ascii_alphabetic())
        })
        .count()
}

/// Longest run of characters that could be hex or base64 payload.
fn longest_encoded_run(content: &[u8]) -> Option<usize> {
    let is_payload = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=');
    content.split(|b| !is_payload(b)).map(<[u8]>::len).max()
}

#[cfg(test)]
mod tests {
    use super::check;

    /// Enforces the policy wherever tests run, even in clones without the hook.
    #[test]
    fn repository_passes_policy() {
        super::run(&crate::workspace_root(), false).unwrap();
    }

    #[test]
    fn accepts_source() {
        assert!(check("crates/x/src/lib.rs", b"fn main() {}\n").is_empty());
        assert!(check(".gitignore", b"/target/\n").is_empty());
        assert!(check(".githooks/pre-commit", b"#!/bin/sh\n").is_empty());
    }

    #[test]
    fn rejects_game_like_files() {
        assert!(!check("assets/tex.dds", b"DDS \x7c\0\0\0").is_empty());
        assert!(
            !check("notes.txt", b"MZ\x90\0").is_empty(),
            "magic wins over extension"
        );
        assert!(
            !check("data.bin", b"hello").is_empty(),
            "extension not allowed"
        );
        assert!(
            !check("a.rs", &vec![b'a'; 600 * 1024]).is_empty(),
            "too big"
        );
    }

    #[test]
    fn rejects_data_smuggled_into_text() {
        let blob = format!("const DATA: &str = \"{}\";", "A1".repeat(400));
        assert!(!check("src/blob.rs", blob.as_bytes()).is_empty());
    }

    /// Made-up hashes: a counter run through a mixing step.
    fn made_up_hashes(n: u32, digits: usize) -> Vec<String> {
        (1..=n)
            .map(|i| {
                let h = u64::from(i).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 0xA;
                format!("{h:016x}")[..digits].to_owned()
            })
            .collect()
    }

    #[test]
    fn rejects_lists_of_hashes() {
        let list = made_up_hashes(200, 8).join(",\n");
        assert!(!check("src/known.rs", list.as_bytes()).is_empty());
        let list = made_up_hashes(200, 16)
            .iter()
            .map(|h| format!("    0x{}_{},", &h[..8], &h[8..]))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!check("src/known.rs", list.as_bytes()).is_empty());
        let few = made_up_hashes(20, 8).join(", ");
        assert!(check("src/few.rs", few.as_bytes()).is_empty());
    }

    #[test]
    fn rejects_lists_of_names() {
        let list: String = (0..300).map(|i| format!("prop_made_up_{i:03}\n")).collect();
        assert!(!check("notes/names.txt", list.as_bytes()).is_empty());
        let prose: String = (0..300).map(|i| format!("Line {i} of ordinary text.\n")).collect();
        assert!(check("notes/prose.txt", prose.as_bytes()).is_empty());
    }
}

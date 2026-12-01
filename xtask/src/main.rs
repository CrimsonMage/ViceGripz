//! Repository chores, run as `cargo xtask <task>`: `policy` checks the
//! files against the asset policy, `quality` measures the code's shape,
//! and `install-hooks` makes git run both before every commit. The rules
//! are in CONTRIBUTING.md and AGENTS.md.

mod complexity;
mod policy;
mod quality;

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "xtask", about = "Checks for the ViceGripz repository")]
struct Cli {
    #[command(subcommand)]
    task: Task,
}

#[derive(Subcommand)]
enum Task {
    /// Check the tracked files against the asset policy.
    Policy {
        /// Check the files staged for commit, as staged, instead.
        #[arg(long)]
        staged: bool,
    },
    /// Measure lines per file and the complexity of every function.
    Quality {
        /// Only the files staged for commit, as staged; errors only.
        #[arg(long)]
        staged: bool,
        /// Measure this revision instead of the working tree.
        #[arg(long, value_name = "REV")]
        rev: Option<String>,
        /// Also write the findings as Markdown to this file.
        #[arg(long, value_name = "FILE")]
        report: Option<PathBuf>,
        /// Lower the baseline to what the working tree measures.
        #[arg(long)]
        update_baseline: bool,
    },
    /// Make git run the hooks in `.githooks` (policy and quality) on commit.
    InstallHooks,
}

fn main() -> Result<()> {
    let root = workspace_root();
    match Cli::parse().task {
        Task::Policy { staged } => policy::run(&root, staged),
        Task::Quality {
            staged,
            rev,
            report,
            update_baseline,
        } => {
            let options = quality::Options {
                staged,
                rev,
                report,
                update_baseline,
            };
            quality::run(&root, &options)
        }
        Task::InstallHooks => install_hooks(&root),
    }
}

/// The workspace's top folder: the one this crate's folder is in.
pub fn workspace_root() -> PathBuf {
    let xtask = Path::new(env!("CARGO_MANIFEST_DIR"));
    xtask
        .parent()
        .unwrap_or(xtask)
        .to_path_buf()
}

fn install_hooks(root: &Path) -> Result<()> {
    let status = Command::new("git")
        .args(["config", "core.hooksPath", ".githooks"])
        .current_dir(root)
        .status()
        .context("running git")?;
    if !status.success() {
        bail!("git could not set core.hooksPath");
    }
    println!("installed: commits now run `cargo xtask policy` and `cargo xtask quality`");
    Ok(())
}

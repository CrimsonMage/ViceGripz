//! The dump's folders and files, read as they are opened.

use std::path::{Path, PathBuf};

use eframe::egui;
use vg_content::Kind;

struct Dir {
    path: PathBuf,
    name: String,
    /// Read when the folder is first opened.
    children: Option<Vec<Node>>,
}

enum Node {
    Dir(Dir),
    File {
        path: PathBuf,
        label: String,
        kind: Kind,
    },
}

pub struct Tree {
    root: Dir,
}

pub fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KiB", "MiB", "GiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn name_of(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

fn node(path: PathBuf) -> Option<Node> {
    let meta = std::fs::metadata(&path).ok()?;
    let name = name_of(&path);
    if meta.is_dir() {
        return Some(Node::Dir(Dir {
            path,
            name,
            children: None,
        }));
    }
    let kind = Kind::of_file(&path).unwrap_or(Kind::Other);
    Some(Node::File {
        label: format!("{name}  ({})", size_text(meta.len())),
        path,
        kind,
    })
}

/// Folders first, then files, each by name.
fn read(dir: &Path) -> Vec<Node> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|entries| entries.filter_map(|e| Some(e.ok()?.path())).collect())
        .unwrap_or_default();
    paths.sort();
    let mut nodes: Vec<Node> = paths.into_iter().filter_map(node).collect();
    nodes.sort_by_key(|n| matches!(n, Node::File { .. }));
    nodes
}

impl Dir {
    /// Draws the folder; the file clicked, if any.
    fn show(&mut self, ui: &mut egui::Ui, selected: Option<&Path>, open: bool) -> Option<PathBuf> {
        let mut clicked = None;
        egui::CollapsingHeader::new(&self.name)
            .id_salt(&self.path)
            .default_open(open)
            .show(ui, |ui| {
                let children = self.children.get_or_insert_with(|| read(&self.path));
                for child in children {
                    let hit = match child {
                        Node::Dir(dir) => dir.show(ui, selected, false),
                        Node::File { path, label, kind } => file(ui, path, label, *kind, selected),
                    };
                    clicked = clicked.take().or(hit);
                }
            });
        clicked
    }
}

fn file(
    ui: &mut egui::Ui,
    path: &Path,
    label: &str,
    kind: Kind,
    selected: Option<&Path>,
) -> Option<PathBuf> {
    let text = egui::RichText::new(label);
    let text = if kind == Kind::Other {
        text.weak()
    } else {
        text
    };
    ui.selectable_label(selected == Some(path), text)
        .clicked()
        .then(|| path.to_path_buf())
}

impl Tree {
    pub fn new(root: &Path) -> Tree {
        Tree {
            root: Dir {
                path: root.to_path_buf(),
                name: root.display().to_string(),
                children: None,
            },
        }
    }

    /// Draws the tree; the file clicked, if any.
    pub fn show(&mut self, ui: &mut egui::Ui, selected: Option<&Path>) -> Option<PathBuf> {
        egui::ScrollArea::both()
            .auto_shrink(false)
            .show(ui, |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                self.root.show(ui, selected, true)
            })
            .inner
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_in_binary_units() {
        assert_eq!(size_text(0), "0 B");
        assert_eq!(size_text(1023), "1023 B");
        assert_eq!(size_text(1536), "1.5 KiB");
        assert_eq!(size_text(3 << 30), "3.0 GiB");
        assert_eq!(size_text(5000 << 30), "5000.0 GiB");
    }

    #[test]
    fn folders_come_before_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.ttpf"), b"RDS5....").unwrap();
        std::fs::create_dir(dir.path().join("z")).unwrap();
        std::fs::write(dir.path().join("b.bin"), [0; 3]).unwrap();
        let nodes = read(dir.path());
        assert_eq!(nodes.len(), 3);
        assert!(matches!(&nodes[0], Node::Dir(d) if d.name == "z"));
        assert!(
            matches!(&nodes[1], Node::File { kind: Kind::Textures, label, .. } if label == "a.ttpf  (8 B)")
        );
        assert!(matches!(
            &nodes[2],
            Node::File {
                kind: Kind::Other,
                ..
            }
        ));
        assert!(read(&dir.path().join("missing")).is_empty());
    }
}

//! Marquage multiple de l'arborescence, conservé par chemin.
//!
//! Un `NodeId` change de cible à chaque scan : seul le chemin désigne durablement un élément.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hdg_disk_core::ScanTree;

#[derive(Default)]
pub struct Marks {
    /// Taille allouée par chemin marqué. L'ordre place un répertoire avant son contenu.
    sizes: BTreeMap<PathBuf, u64>,
}

impl Marks {
    pub fn contains(&self, path: &Path) -> bool {
        self.sizes.contains_key(path)
    }

    pub fn is_empty(&self) -> bool {
        self.sizes.is_empty()
    }

    pub fn insert(&mut self, path: PathBuf, allocated_bytes: u64) {
        self.sizes.insert(path, allocated_bytes);
    }

    pub fn remove(&mut self, path: &Path) {
        self.sizes.remove(path);
    }

    /// Retire `path` et tout ce qu'il contenait.
    pub fn remove_tree(&mut self, path: &Path) {
        self.sizes.retain(|marked, _| !marked.starts_with(path));
    }

    pub fn clear(&mut self) {
        self.sizes.clear();
    }

    /// Marques à traiter : celles déjà incluses dans un répertoire marqué sont omises.
    pub fn top_level(&self) -> Vec<(&Path, u64)> {
        let mut kept: Vec<(&Path, u64)> = Vec::new();
        for (path, &size) in &self.sizes {
            if !kept.last().is_some_and(|(dir, _)| path.starts_with(dir)) {
                kept.push((path, size));
            }
        }
        kept
    }

    /// Aligne les marques sur un nouveau scan : tailles à jour, chemins disparus oubliés.
    pub fn sync_with(&mut self, tree: &ScanTree) {
        self.sizes.retain(|path, size| {
            let node = tree.find_path(path).and_then(|id| tree.get(id));
            if let Some(node) = node {
                *size = node.allocated_bytes;
            }
            node.is_some()
        });
    }
}

#[cfg(test)]
mod tests {
    use hdg_disk_core::{ScanOptions, scan};

    use super::*;

    #[test]
    fn nested_marks_are_counted_once() {
        let mut marks = Marks::default();
        for (path, size) in [("/a/b", 1), ("/a", 10), ("/a-b", 5), ("/a/b/c", 1)] {
            marks.insert(path.into(), size);
        }
        let kept = marks.top_level();
        assert_eq!(kept.len(), 2);
        assert_eq!(kept.iter().map(|(_, size)| size).sum::<u64>(), 15);

        marks.remove_tree(Path::new("/a"));
        assert_eq!(marks.top_level(), [(Path::new("/a-b"), 5)]);
    }

    #[test]
    fn marks_follow_paths_across_scans() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for name in ["gone", "kept"] {
            std::fs::write(root.join(name), b"x").unwrap();
        }
        let mut marks = Marks::default();
        marks.insert(root.join("gone"), 1);
        marks.insert(root.join("kept"), 1);

        std::fs::remove_file(root.join("gone")).unwrap();
        std::fs::write(root.join("another"), b"x").unwrap();
        let tree = scan(&ScanOptions::new(root.to_path_buf()), None).unwrap();
        marks.sync_with(&tree);

        assert!(marks.contains(&root.join("kept")));
        assert!(!marks.contains(&root.join("gone")));
        assert_eq!(marks.top_level().len(), 1);
    }
}

use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MarkdownFile {
    pub(crate) path: PathBuf,
    pub(crate) label: String,
    search_key: String,
}

#[derive(Default)]
struct Folder {
    children: Vec<PathBuf>,
    files: Vec<usize>,
}

pub(crate) enum Entry {
    Folder(PathBuf),
    File(usize),
}

/// Keep the search index flat. The tree references the same files by index.
#[derive(Default)]
pub(crate) struct FileTree {
    folders: HashMap<PathBuf, Folder>,
    expanded: HashSet<PathBuf>,
    pub rows: Vec<(usize, Entry)>,
}

impl FileTree {
    pub fn new(root: &Path, entries: &[MarkdownFile]) -> Self {
        let mut tree = Self::default();
        tree.folders.insert(root.to_owned(), Folder::default());
        for (i, entry) in entries.iter().enumerate() {
            let Some(parent) = entry.path.parent() else {
                continue;
            };
            tree.include_folder(parent);
            tree.folders.get_mut(parent).unwrap().files.push(i);
        }
        for folder in tree.folders.values_mut() {
            folder
                .children
                .sort_by_cached_key(|path| folder_label(path).to_lowercase());
        }
        tree.rebuild(root);
        tree
    }

    fn include_folder(&mut self, path: &Path) {
        if self.folders.contains_key(path) {
            return;
        }
        if let Some(parent) = path.parent() {
            self.include_folder(parent);
            self.folders
                .get_mut(parent)
                .unwrap()
                .children
                .push(path.to_owned());
        }
        self.folders.insert(path.to_owned(), Folder::default());
    }

    pub fn retain_expansion(&mut self, root: &Path, old: &mut Self) {
        self.expanded = std::mem::take(&mut old.expanded);
        self.expanded.retain(|path| self.folders.contains_key(path));
        if !self.expanded.is_empty() {
            self.rebuild(root);
        }
    }

    pub fn is_open(&self, path: &Path) -> bool {
        self.expanded.contains(path)
    }

    pub fn toggle(&mut self, root: &Path, path: PathBuf) {
        if !self.expanded.remove(&path) {
            self.expanded.insert(path);
        }
        self.rebuild(root);
    }

    pub fn reveal(&mut self, root: &Path, path: &Path, index: usize) -> Option<usize> {
        let mut changed = false;
        for parent in path.ancestors().skip(1).take_while(|p| *p != root) {
            if !self.is_open(parent) {
                self.expanded.insert(parent.to_owned());
                changed = true;
            }
        }
        if changed {
            self.rebuild(root);
        }
        self.rows
            .iter()
            .position(|(_, entry)| matches!(entry, Entry::File(i) if *i == index))
    }

    fn rebuild(&mut self, root: &Path) {
        fn append(tree: &FileTree, path: &Path, depth: usize, rows: &mut Vec<(usize, Entry)>) {
            let Some(folder) = tree.folders.get(path) else {
                return;
            };
            for child in &folder.children {
                rows.push((depth, Entry::Folder(child.clone())));
                if tree.expanded.contains(child) {
                    append(tree, child, depth + 1, rows);
                }
            }
            rows.extend(folder.files.iter().map(|i| (depth, Entry::File(*i))));
        }
        let mut rows = std::mem::take(&mut self.rows);
        rows.clear();
        append(self, root, 0, &mut rows);
        self.rows = rows;
    }
}

pub(crate) fn markdown_files_in(root: &Path) -> io::Result<Vec<MarkdownFile>> {
    let mut files = Vec::new();

    collect_markdown_files(root, root, &mut files)?;
    files.sort_unstable_by(|left, right| {
        left.search_key
            .cmp(&right.search_key)
            .then_with(|| left.label.cmp(&right.label))
    });

    Ok(files)
}

/// Prefer filename matches, then include matches in the relative path.
pub(crate) fn matching_files(files: &[MarkdownFile], query: &str) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    let mut names = Vec::new();
    let mut paths = Vec::new();
    for (index, file) in files.iter().enumerate() {
        let name = file.search_key.rsplit('/').next().unwrap();
        if name.contains(&query) {
            names.push(index);
        } else if file.search_key.contains(&query) {
            paths.push(index);
        }
    }
    names.extend(paths);
    names
}

pub(crate) fn folder_label(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
        .unwrap_or_else(|| path.display().to_string())
}

fn collect_markdown_files(
    root: &Path,
    directory: &Path,
    files: &mut Vec<MarkdownFile>,
) -> io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let Ok(entry) = entry else { continue };
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            // Prune descendants only, so the user can still open a skipped folder directly.
            if matches!(
                entry.file_name().to_str(),
                Some(
                    ".git"
                        | ".hg"
                        | ".svn"
                        | "target"
                        | "node_modules"
                        | ".venv"
                        | ".build"
                        | ".next"
                )
            ) {
                continue;
            }
            // An inaccessible or removed child should not hide its siblings.
            let _ = collect_markdown_files(root, &entry.path(), files);
        } else if file_type.is_file() && is_markdown_file(Path::new(&entry.file_name())) {
            let path = entry.path();
            let label = relative_label(root, &path);
            files.push(MarkdownFile {
                search_key: label.to_lowercase(),
                label,
                path,
            });
        }
    }

    Ok(())
}

pub(crate) fn is_markdown_file(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
}

fn relative_label(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn folder_label_prefers_last_path_component() {
        assert_eq!(folder_label(Path::new("/tmp/notes")), "notes");
        assert_eq!(folder_label(Path::new("/")), "/");
    }

    #[test]
    fn markdown_files_include_nested_md_files_only() {
        let temp = unique_test_dir();
        let root = temp.as_path();
        let nested = root.join("nested");

        fs::create_dir(&nested).unwrap();
        fs::write(root.join("b.txt"), "ignored").unwrap();
        fs::write(root.join("c.MD"), "C").unwrap();
        fs::write(nested.join("a.md"), "A").unwrap();

        let files = markdown_files_in(root).unwrap();
        let labels = files.into_iter().map(|file| file.label).collect::<Vec<_>>();

        assert_eq!(labels, vec!["c.MD", "nested/a.md"]);
        fs::remove_dir_all(temp).unwrap();
    }

    #[test]
    fn skips_build_and_dependency_subtrees_but_allows_explicit_roots() {
        let root = unique_test_dir();
        for name in [
            "target",
            ".git",
            ".build",
            "node_modules",
            "notes",
            ".notes",
        ] {
            let path = root.join(name);
            fs::create_dir(&path).unwrap();
            fs::write(path.join("readme.md"), "").unwrap();
        }
        fs::write(root.join("Notes.md"), "").unwrap();
        let files = markdown_files_in(&root).unwrap();
        assert_eq!(files.len(), 3);
        assert_eq!(markdown_files_in(&root.join("target")).unwrap().len(), 1);
        let matches = matching_files(&files, " NOTes ");
        assert_eq!(matches.len(), 3);
        assert_eq!(files[matches[0]].label, "Notes.md");
        assert_eq!(matching_files(&files, "readme").len(), 2);
        assert!(matching_files(&files, "absent").is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn markdown_file_detection_requires_md_extension() {
        assert!(is_markdown_file(Path::new("note.md")));
        assert!(is_markdown_file(Path::new("note.MD")));
        assert!(!is_markdown_file(Path::new("note.markdown")));
        assert!(!is_markdown_file(Path::new("note.txt")));
        assert!(!is_markdown_file(Path::new("note")));
    }

    fn unique_test_dir() -> PathBuf {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "hanji-file-browser-test-{}-{now}",
            std::process::id()
        ));

        fs::create_dir(&path).unwrap();
        path
    }
}

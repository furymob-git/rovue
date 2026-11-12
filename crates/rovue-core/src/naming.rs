//! Storage names for instance directories.
//!
//! A Roblox instance name and a filesystem directory name are not the same
//! thing: Studio accepts duplicate sibling names and characters such as `/` or
//! `:` that Windows, macOS and Linux reject in a path segment. The directory is
//! therefore a unique storage key, while `meta.yaml` keeps the real name in an
//! optional `Name` field whenever the two differ.

use crate::yaml::MetaFile;
use crate::Result;
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

/// Make one instance name safe as a single path segment.
///
/// The result is not guaranteed to be unique; callers that write beside
/// existing siblings must use [`unique_storage_name`]. `fallback` is the class
/// name used when the original name is empty after trimming.
pub fn sanitize_storage_name(raw_name: &str, fallback: &str) -> String {
    let mut name = sanitize_segment(raw_name);
    if name.is_empty() {
        name = sanitize_segment(fallback);
    }
    if name.is_empty() {
        name = "Instance".to_string();
    }
    name
}

/// Choose a provisional directory name that is not in `used`, folding case
/// because default Windows and macOS filesystems compare path segments
/// case-insensitively.
///
/// A duplicate becomes `Foo-2`, `Foo-3`, ... This is used while creating a
/// new instance. [`normalize_siblings`] then gives a complete duplicate group
/// its symmetric `Foo-1`, `Foo-2` names, so callers that can normalize must
/// do so before reporting the final path.
pub fn unique_storage_name(raw_name: &str, fallback: &str, used: &mut HashSet<String>) -> String {
    let base = sanitize_storage_name(raw_name, fallback);
    let mut name = base.clone();
    let mut suffix = 2;
    while !used.insert(name.to_lowercase()) {
        name = format!("{base}-{suffix}");
        suffix += 1;
    }
    name
}

/// One directory moved by [`normalize_siblings`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryRename {
    pub from: PathBuf,
    pub to: PathBuf,
}

/// Give every duplicate sibling a numbered directory and a `Name` override.
///
/// A parent with two instances named `Tower` becomes `Tower-1` and
/// `Tower-2`, both containing `Name: Tower`. A single sibling is kept at its
/// natural storage name (`Tower`) and its redundant alias/number is removed.
/// A name that is merely unsafe on disk (`A/B` in `A_B`) keeps its `Name`.
///
/// Only immediate child directories are considered. Files and directories with
/// unreadable metadata are reserved so a rename can never overwrite them.
pub fn normalize_siblings(parent: &Path) -> Result<Vec<DirectoryRename>> {
    if !parent.is_dir() {
        return Ok(Vec::new());
    }

    let mut entries = Vec::new();
    let mut occupied = HashSet::new();
    for entry in fs::read_dir(parent)? {
        let entry = entry?;
        let path = entry.path();
        let current = entry.file_name().to_string_lossy().into_owned();
        let key = current.to_lowercase();
        if !entry.file_type()?.is_dir() {
            occupied.insert(key);
            continue;
        }

        let meta_path = path.join("meta.yaml");
        let (meta, editable, crlf) = if meta_path.exists() {
            match fs::read_to_string(&meta_path) {
                Ok(content) => match MetaFile::parse(&content) {
                    Ok(meta) => (Some(meta), true, content.contains("\r\n")),
                    // Never rewrite a file we cannot understand.
                    Err(_) => (None, false, false),
                },
                Err(_) => (None, false, false),
            }
        } else {
            (None, true, false)
        };
        let logical = meta
            .as_ref()
            .and_then(|meta| meta.name.clone())
            .unwrap_or_else(|| current.clone());
        let class_name = meta
            .as_ref()
            .map(|meta| meta.class_name.clone())
            .unwrap_or_else(|| "Folder".to_string());
        entries.push(SiblingEntry {
            path,
            current,
            logical,
            class_name,
            meta,
            editable,
            crlf,
            target: String::new(),
        });
    }

    // Filesystem enumeration order is unspecified. Sorting keeps which member
    // gets `-1` and which gets `-2` deterministic across runs.
    entries.sort_by_key(|entry| entry.current.to_lowercase());

    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (index, entry) in entries.iter().enumerate() {
        groups.entry(entry.logical.clone()).or_default().push(index);
    }

    // Reserve fixed names first: a sibling whose folder already spells its
    // natural name, or a directory we must not touch. Duplicate aliases then
    // avoid those names instead of forcing an unrelated instance to move.
    let mut numbered_groups = Vec::new();
    for (logical, indexes) in groups {
        if indexes.len() >= 2 {
            numbered_groups.push((logical, indexes));
            continue;
        }

        let index = indexes[0];
        let entry = &mut entries[index];
        if !entry.editable {
            entry.target = entry.current.clone();
            occupied.insert(entry.target.to_lowercase());
            continue;
        }

        let base = sanitize_storage_name(&entry.logical, &entry.class_name);
        if entry.current == base {
            if occupied.insert(base.to_lowercase()) {
                entry.target = base;
            } else {
                entry.target = allocate_alias(&base, &mut occupied);
            }
        } else if is_numbered_alias(&entry.current, &base) {
            // A lone alias returns to the natural name. Older projects used
            // `Tower (2)` for this; both shapes are recognised. If something
            // else owns the natural name, keep the existing alias instead of
            // churning the path for no reason.
            if occupied.insert(base.to_lowercase()) {
                entry.target = base;
            } else {
                entry.target = entry.current.clone();
                occupied.insert(entry.target.to_lowercase());
            }
        } else {
            // A manually chosen storage folder is not ours to rename.
            entry.target = entry.current.clone();
            occupied.insert(entry.target.to_lowercase());
        }
    }

    for (logical, indexes) in numbered_groups {
        let base = sanitize_storage_name(&logical, &entries[indexes[0]].class_name);
        for index in indexes {
            entries[index].target = allocate_alias(&base, &mut occupied);
        }
    }

    let mut renames = Vec::new();
    let mut moving = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        if entry.current == entry.target {
            continue;
        }
        let from = entry.path.clone();
        let temp = temporary_name(parent, &mut occupied);
        fs::rename(&from, &temp)?;
        moving.push((index, from, temp));
    }
    for (index, from, temp) in moving {
        let to = parent.join(&entries[index].target);
        fs::rename(&temp, &to)?;
        entries[index].path = to.clone();
        renames.push(DirectoryRename { from, to });
    }

    for entry in &mut entries {
        if !entry.editable {
            continue;
        }
        let desired = name_override(&entry.logical, &entry.target);
        if entry.meta.is_none() && desired.is_none() {
            continue;
        }
        let mut meta = entry
            .meta
            .take()
            .unwrap_or_else(|| MetaFile::new(entry.class_name.clone()));
        if meta.name != desired {
            meta.name = desired;
            meta.save_atomic_with_eol(&entry.path.join("meta.yaml"), entry.crlf)?;
        }
    }

    Ok(renames)
}

/// Normalize every directory below `root`, deepest first so a parent rename
/// cannot invalidate a child path that still has to be scanned.
pub fn normalize_tree(root: &Path) -> Result<Vec<DirectoryRename>> {
    if !root.is_dir() {
        return Ok(Vec::new());
    }
    let mut directories = Vec::new();
    collect_directories(root, &mut directories);
    directories.sort_by_key(|path| Reverse(path.components().count()));

    let mut renames = Vec::new();
    for directory in directories {
        renames.extend(normalize_siblings(&directory)?);
    }
    Ok(renames)
}

/// Apply a whole-tree normalization's renames to a path recorded before it.
/// Deeper renames are applied first so an ancestor rename cannot hide them.
pub fn apply_directory_renames(path: &Path, renames: &[DirectoryRename]) -> PathBuf {
    let mut ordered: Vec<&DirectoryRename> = renames.iter().collect();
    ordered.sort_by_key(|rename| Reverse(rename.from.components().count()));

    let mut result = path.to_path_buf();
    for rename in ordered {
        if result == rename.from {
            result = rename.to.clone();
        } else if let Ok(rest) = result.strip_prefix(&rename.from) {
            result = rename.to.join(rest);
        }
    }
    result
}

struct SiblingEntry {
    path: PathBuf,
    current: String,
    logical: String,
    class_name: String,
    meta: Option<MetaFile>,
    editable: bool,
    crlf: bool,
    target: String,
}

fn allocate_alias(base: &str, occupied: &mut HashSet<String>) -> String {
    let mut suffix = 1;
    loop {
        let candidate = format!("{base}-{suffix}");
        suffix += 1;
        if occupied.insert(candidate.to_lowercase()) {
            return candidate;
        }
    }
}

/// `Foo-2` is the current alias shape; `Foo (2)` is what older projects used.
/// Both are recognised so an existing duplicate group migrates to dashes on
/// the next normalisation instead of being mistaken for a manual folder name.
fn is_numbered_alias(current: &str, base: &str) -> bool {
    let Some(rest) = current.strip_prefix(base) else {
        return false;
    };
    let number = rest.strip_prefix('-').or_else(|| {
        rest.strip_prefix(" (")
            .and_then(|value| value.strip_suffix(')'))
    });
    let Some(number) = number else {
        return false;
    };
    number
        .parse::<u32>()
        .map(|value| value >= 1)
        .unwrap_or(false)
}

fn temporary_name(parent: &Path, occupied: &mut HashSet<String>) -> PathBuf {
    let mut counter = 0;
    loop {
        let name = format!(".rovue-rename-{}-{counter}", std::process::id());
        counter += 1;
        if occupied.insert(name.clone()) && !parent.join(&name).exists() {
            return parent.join(name);
        }
    }
}

fn collect_directories(directory: &Path, result: &mut Vec<PathBuf>) {
    result.push(directory.to_path_buf());
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
            collect_directories(&entry.path(), result);
        }
    }
}

/// The names already present in a directory, folded like a case-insensitive
/// filesystem. Files count too: a file named `Foo` blocks a directory `Foo`.
pub fn directory_entries(directory: &Path) -> HashSet<String> {
    fs::read_dir(directory)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.file_name().to_string_lossy().to_lowercase())
                .collect()
        })
        .unwrap_or_default()
}

/// The `Name` override to write for `actual_name` stored in `directory_name`.
/// `None` means the directory already spells the Roblox name.
pub fn name_override(actual_name: &str, directory_name: &str) -> Option<String> {
    if actual_name.is_empty() || actual_name == directory_name {
        None
    } else {
        Some(actual_name.to_string())
    }
}

fn sanitize_segment(name: &str) -> String {
    let mut result = String::with_capacity(name.len());
    for character in name.chars() {
        if character.is_control() || r#"<>:"/\|?*"#.contains(character) {
            result.push('_');
        } else {
            result.push(character);
        }
    }
    let result = result.trim().trim_end_matches(['.', ' ']).to_string();
    if result.is_empty() || result == "." || result == ".." {
        return String::new();
    }

    // Windows reserves these device names with any extension. The trailing
    // underscore keeps the directory usable without touching the Roblox name.
    let upper = result.to_ascii_uppercase();
    let stem = upper.split('.').next().unwrap_or(upper.as_str());
    if matches!(
        stem,
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    ) {
        return format!("{result}_");
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsafe_characters_are_replaced_but_duplicates_get_a_readable_alias() {
        assert_eq!(sanitize_storage_name("A/B", "Part"), "A_B");
        assert_eq!(sanitize_storage_name("CON", "Part"), "CON_");

        let mut used = HashSet::new();
        assert_eq!(unique_storage_name("Twin", "Part", &mut used), "Twin");
        assert_eq!(unique_storage_name("Twin", "Part", &mut used), "Twin-2");
        assert_eq!(unique_storage_name("twin", "Part", &mut used), "twin-3");
    }

    #[test]
    fn duplicate_siblings_get_numbers_and_names_on_both_sides() {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path();
        fs::create_dir_all(parent.join("Tower")).unwrap();
        fs::write(parent.join("Tower/meta.yaml"), "ClassName: Folder\n").unwrap();
        fs::create_dir_all(parent.join("Tower-2")).unwrap();
        fs::write(
            parent.join("Tower-2/meta.yaml"),
            "ClassName: Folder\nName: Tower\n",
        )
        .unwrap();

        let renames = normalize_siblings(parent).unwrap();
        assert_eq!(renames.len(), 1, "only the bare folder moves: {renames:?}");
        for name in ["Tower-1", "Tower-2"] {
            let meta = fs::read_to_string(parent.join(name).join("meta.yaml")).unwrap();
            assert!(meta.contains("Name: Tower"), "{name} meta was:\n{meta}");
        }

        fs::remove_dir_all(parent.join("Tower-1")).unwrap();
        normalize_siblings(parent).unwrap();
        assert!(parent.join("Tower").is_dir());
        assert!(!parent.join("Tower-2").exists());
        let meta = fs::read_to_string(parent.join("Tower/meta.yaml")).unwrap();
        assert!(
            !meta.lines().any(|line| line.starts_with("Name:")),
            "a lone sibling needs no alias:\n{meta}"
        );
    }

    #[test]
    fn parenthesised_aliases_from_older_projects_migrate_to_dashes() {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path();
        fs::create_dir_all(parent.join("Tower")).unwrap();
        fs::write(parent.join("Tower/meta.yaml"), "ClassName: Folder\n").unwrap();
        fs::create_dir_all(parent.join("Tower (2)")).unwrap();
        fs::write(
            parent.join("Tower (2)/meta.yaml"),
            "ClassName: Folder\nName: Tower\n",
        )
        .unwrap();

        normalize_siblings(parent).unwrap();

        for name in ["Tower-1", "Tower-2"] {
            let meta = fs::read_to_string(parent.join(name).join("meta.yaml")).unwrap();
            assert!(meta.contains("Name: Tower"), "{name} meta was:\n{meta}");
        }
        assert!(!parent.join("Tower (2)").exists());

        // A lone legacy alias still collapses to the natural name, so an
        // interrupted migration does not leave a parenthesised folder behind.
        fs::remove_dir_all(parent.join("Tower-1")).unwrap();
        fs::remove_dir_all(parent.join("Tower-2")).unwrap();
        fs::create_dir_all(parent.join("Solo (2)")).unwrap();
        fs::write(
            parent.join("Solo (2)/meta.yaml"),
            "ClassName: Folder\nName: Solo\n",
        )
        .unwrap();
        normalize_siblings(parent).unwrap();
        assert!(parent.join("Solo").is_dir());
        assert!(!parent.join("Solo (2)").exists());
    }

    #[test]
    fn an_unsafe_name_keeps_its_override_without_duplication() {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir_all(temp.path().join("A_B")).unwrap();
        fs::write(
            temp.path().join("A_B/meta.yaml"),
            "ClassName: Part\nName: A/B\n",
        )
        .unwrap();

        normalize_siblings(temp.path()).unwrap();

        let meta = fs::read_to_string(temp.path().join("A_B/meta.yaml")).unwrap();
        assert!(meta.contains("Name: A/B"), "{meta}");
    }

    #[test]
    fn a_real_dash_name_is_not_treated_as_a_duplicate_alias() {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path();
        fs::create_dir_all(parent.join("Solo-2")).unwrap();
        fs::write(
            parent.join("Solo-2/meta.yaml"),
            "ClassName: Folder\nName: Solo-2\n",
        )
        .unwrap();

        normalize_siblings(parent).unwrap();

        // `Solo-2` is this instance's real name, not an alias for `Solo`.
        assert!(parent.join("Solo-2").is_dir());
        assert!(!parent.join("Solo").exists());
    }

    #[test]
    fn an_override_is_only_needed_when_the_directory_disagrees() {
        assert_eq!(name_override("Twin", "Twin"), None);
        assert_eq!(name_override("A/B", "A_B"), Some("A/B".to_string()));
        assert_eq!(name_override("Twin", "Twin-2"), Some("Twin".to_string()));
    }
}

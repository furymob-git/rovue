//! Removing properties that only restate Roblox's engine default.
//!
//! A `meta.yaml` describes what an instance *is*. A property whose value is
//! exactly what a fresh instance already holds says nothing, and leaving it in
//! the file makes every diff louder than the change it carries. The write path
//! already drops such values when Studio sends them back; this module applies
//! the same rule to the file on disk, for the editor-save hook and for the
//! startup check of `serve`/`push`/`pull`.
//!
//! The oracle is the captured default from the engine ([`crate::defaults`]),
//! never the bundled reflection table: a stale table that disagreed with Studio
//! would silently delete a real value. No trusted capture therefore means no
//! removal at all.

use crate::config::RovueConfig;
use crate::defaults::{self, DefaultRegistry};
use crate::reflection::ReflectionEngine;
use crate::yaml::MetaFile;
use crate::Result;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

/// Directories that never hold project content. Only relevant when a caller
/// asks for a whole project root instead of the configured source roots.
const SKIPPED_DIRECTORIES: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    ".vscode",
    "node_modules",
    "target",
    "dist",
];

/// One property removed from one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovedDefault {
    pub file: PathBuf,
    pub class_name: String,
    pub property: String,
}

/// What one cleanup pass did (or, with `dry_run`, would do).
#[derive(Debug, Clone, Default)]
pub struct CleanupReport {
    /// False when no trusted capture exists. Nothing was compared, so nothing
    /// was removed; callers should say so instead of implying the project is
    /// clean.
    pub capture_available: bool,
    pub scanned_files: usize,
    pub changed_files: Vec<PathBuf>,
    pub removed: Vec<RemovedDefault>,
    /// Files that could not be read or written. A single malformed instance
    /// must not abort the rest of the pass.
    pub warnings: Vec<String>,
}

impl CleanupReport {
    pub fn removed_count(&self) -> usize {
        self.removed.len()
    }

    pub fn is_clean(&self) -> bool {
        self.removed.is_empty()
    }

    fn merge(&mut self, other: CleanupReport) {
        self.capture_available |= other.capture_available;
        self.scanned_files += other.scanned_files;
        self.changed_files.extend(other.changed_files);
        self.removed.extend(other.removed);
        self.warnings.extend(other.warnings);
    }
}

/// Strip default-valued properties below `target`.
///
/// A file path cleans exactly that file; a directory is walked recursively. An
/// unreadable *single* file is an error the caller asked for; inside a walk it
/// becomes a warning so one broken instance cannot hide the rest.
pub fn strip_defaults(target: &Path, dry_run: bool) -> Result<CleanupReport> {
    strip_defaults_with_capture(target, dry_run, defaults::trusted())
}

/// Strip default-valued properties under the configured source roots of a
/// project.
///
/// Walking the `tree:` sources instead of the project directory keeps `.git`,
/// generated output and unrelated folders out of the pass, and it matches what
/// the sync itself considers project content.
pub fn strip_defaults_in_project(
    project_dir: &Path,
    config: &RovueConfig,
    dry_run: bool,
) -> Result<CleanupReport> {
    strip_project_with_capture(project_dir, config, dry_run, defaults::trusted())
}

fn strip_project_with_capture(
    project_dir: &Path,
    config: &RovueConfig,
    dry_run: bool,
    capture: Option<&DefaultRegistry>,
) -> Result<CleanupReport> {
    let mut report = CleanupReport {
        capture_available: capture.is_some(),
        ..CleanupReport::default()
    };
    if capture.is_none() {
        return Ok(report);
    }

    let mut seen = BTreeSet::new();
    for rule in config.effective_tree_rules() {
        let directory = project_dir.join(&rule.src);
        if !directory.is_dir() {
            continue;
        }
        for path in meta_files_under(&directory) {
            if !seen.insert(path.clone()) {
                continue;
            }
            let mut file_report = match clean_file(&path, dry_run, capture) {
                Ok(report) => report,
                Err(error) => {
                    report.warnings.push(format!("{}: {error}", path.display()));
                    continue;
                }
            };
            report.scanned_files += file_report.scanned_files;
            report.changed_files.append(&mut file_report.changed_files);
            report.removed.append(&mut file_report.removed);
        }
    }

    Ok(report)
}

fn strip_defaults_with_capture(
    target: &Path,
    dry_run: bool,
    capture: Option<&DefaultRegistry>,
) -> Result<CleanupReport> {
    let mut report = CleanupReport {
        capture_available: capture.is_some(),
        ..CleanupReport::default()
    };
    if capture.is_none() {
        return Ok(report);
    }

    if target.is_file() {
        report.merge(clean_file(target, dry_run, capture)?);
        return Ok(report);
    }

    if !target.exists() {
        return Err(crate::RovueError::Generic(format!(
            "{} does not exist",
            target.display()
        )));
    }

    for path in meta_files_under(target) {
        match clean_file(&path, dry_run, capture) {
            Ok(file_report) => report.merge(file_report),
            Err(error) => report.warnings.push(format!("{}: {error}", path.display())),
        }
    }

    Ok(report)
}

fn meta_files_under(directory: &Path) -> Vec<PathBuf> {
    WalkDir::new(directory)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            if entry.depth() == 0 || !entry.file_type().is_dir() {
                return true;
            }
            let name = entry.file_name().to_string_lossy();
            !SKIPPED_DIRECTORIES.contains(&name.as_ref())
        })
        .filter_map(std::result::Result::ok)
        .filter(|entry| entry.file_type().is_file() && entry.file_name() == "meta.yaml")
        .map(walkdir::DirEntry::into_path)
        .collect()
}

/// Removes the default-valued properties of one `meta.yaml`.
///
/// The file is rewritten atomically and only when something was actually
/// removed, with the line ending it already used, so a pass over a clean tree
/// touches no timestamp at all.
fn clean_file(
    path: &Path,
    dry_run: bool,
    capture: Option<&DefaultRegistry>,
) -> Result<CleanupReport> {
    let Some(capture) = capture else {
        return Ok(CleanupReport::default());
    };

    let mut report = CleanupReport {
        capture_available: true,
        scanned_files: 1,
        ..CleanupReport::default()
    };

    let mut meta = MetaFile::load_from_file(path)?;
    let class_name = meta.class_name.clone();
    let property_names: Vec<String> = meta.properties.keys().cloned().collect();

    for property in property_names {
        if ReflectionEngine::never_treated_as_default(&property)
            || ReflectionEngine::is_protected_property(&class_name, &property)
            || !ReflectionEngine::is_writable_property(&class_name, &property)
            || ReflectionEngine::is_derived_alias_property(&class_name, &property)
        {
            continue;
        }

        let Some(value) = meta.properties.get(&property) else {
            continue;
        };
        if !ReflectionEngine::is_captured_default_yaml_in(
            &class_name,
            &property,
            value,
            Some(capture),
        ) {
            continue;
        }

        meta.properties.remove(&property);
        report.removed.push(RemovedDefault {
            file: path.to_path_buf(),
            class_name: class_name.clone(),
            property,
        });
    }

    if report.removed.is_empty() {
        return Ok(report);
    }

    report.changed_files.push(path.to_path_buf());
    if !dry_run {
        let uses_crlf = std::fs::read_to_string(path).is_ok_and(|text| text.contains("\r\n"));
        meta.save_atomic_with_eol(path, uses_crlf)?;
    }

    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    fn capture() -> DefaultRegistry {
        let mut capture = DefaultRegistry::with_origin(None, None);
        capture.insert("Part", "Anchored", json!(false));
        capture.insert("Part", "Size", json!("4, 1, 2"));
        capture.insert("Part", "Material", json!("Plastic"));
        capture
    }

    fn write_meta(dir: &Path, name: &str, body: &str) -> PathBuf {
        let instance = dir.join(name);
        fs::create_dir_all(&instance).expect("create instance");
        let path = instance.join("meta.yaml");
        fs::write(&path, body).expect("write meta");
        path
    }

    #[test]
    fn only_default_valued_properties_are_removed() {
        let temp = tempfile::tempdir().expect("tempdir");
        let path = write_meta(
            temp.path(),
            "Wall",
            "ClassName: Part\nProperties:\n  Anchored: false\n  Material: Plastic\n  Size: \"8, 1, 4\"\n",
        );

        let report = strip_defaults_with_capture(temp.path(), false, Some(&capture()))
            .expect("cleanup runs");

        assert_eq!(report.scanned_files, 1);
        assert_eq!(report.removed_count(), 2, "{:?}", report.removed);
        let text = fs::read_to_string(&path).expect("read meta");
        assert!(!text.contains("Anchored"), "{text}");
        assert!(!text.contains("Material"), "{text}");
        assert!(
            text.contains("Size: 8, 1, 4"),
            "a real value must survive:\n{text}"
        );
    }

    #[test]
    fn a_clean_tree_is_not_rewritten() {
        let temp = tempfile::tempdir().expect("tempdir");
        let body = "ClassName: Part\nProperties:\n  Size: \"8, 1, 4\"\n";
        let path = write_meta(temp.path(), "Wall", body);

        let report =
            strip_defaults_with_capture(&path, false, Some(&capture())).expect("cleanup runs");

        assert!(report.is_clean());
        assert!(report.changed_files.is_empty());
        assert_eq!(fs::read_to_string(&path).expect("read"), body);
    }

    #[test]
    fn a_dry_run_reports_without_writing() {
        let temp = tempfile::tempdir().expect("tempdir");
        let body = "ClassName: Part\nProperties:\n  Anchored: false\n";
        let path = write_meta(temp.path(), "Wall", body);

        let report =
            strip_defaults_with_capture(temp.path(), true, Some(&capture())).expect("cleanup runs");

        assert_eq!(report.removed_count(), 1);
        assert_eq!(report.changed_files.len(), 1);
        assert_eq!(fs::read_to_string(&path).expect("read"), body);
    }

    #[test]
    fn no_capture_removes_nothing() {
        let temp = tempfile::tempdir().expect("tempdir");
        let body = "ClassName: Part\nProperties:\n  Anchored: false\n";
        let path = write_meta(temp.path(), "Wall", body);

        let report = strip_defaults_with_capture(temp.path(), false, None).expect("cleanup runs");

        assert!(!report.capture_available);
        assert!(report.is_clean());
        assert_eq!(fs::read_to_string(&path).expect("read"), body);
    }

    #[test]
    fn structural_properties_stay_and_archivable_true_is_a_builtin_default() {
        let temp = tempfile::tempdir().expect("tempdir");
        // `Archivable` is deliberately missing from the capture: the built-in
        // default has to remove it anyway, while a chosen `false` stays.
        let path = write_meta(
            temp.path(),
            "Wall",
            "ClassName: Part\nProperties:\n  Archivable: true\n  Source: \"\"\n",
        );
        let chosen = write_meta(
            temp.path(),
            "Chosen",
            "ClassName: Part\nProperties:\n  Archivable: false\n",
        );

        let mut capture = capture();
        capture.insert("Part", "Source", json!(""));

        let report =
            strip_defaults_with_capture(temp.path(), false, Some(&capture)).expect("cleanup runs");

        assert_eq!(
            report
                .removed
                .iter()
                .map(|entry| entry.property.as_str())
                .collect::<Vec<_>>(),
            vec!["Archivable"],
            "{:?}",
            report.removed
        );
        let text = fs::read_to_string(&path).expect("read");
        assert!(!text.contains("Archivable"), "{text}");
        assert!(
            text.contains("Source"),
            "a structural property must never be removed:\n{text}"
        );
        assert!(
            fs::read_to_string(&chosen)
                .expect("read")
                .contains("Archivable: false"),
            "a chosen value must survive"
        );
    }

    #[test]
    fn project_sources_are_the_only_places_visited() {
        let temp = tempfile::tempdir().expect("tempdir");
        let src = temp.path().join("src");
        fs::create_dir_all(&src).expect("src");
        write_meta(
            &src,
            "Wall",
            "ClassName: Part\nProperties:\n  Anchored: false\n",
        );
        // A file outside the configured `src` is not project content.
        write_meta(
            temp.path(),
            "Outside",
            "ClassName: Part\nProperties:\n  Anchored: false\n",
        );

        let config: RovueConfig =
            serde_yaml::from_str("root: src\ntree:\n  - src: src\n    target: game.Workspace\n")
                .expect("config");

        let report = strip_project_with_capture(temp.path(), &config, false, Some(&capture()))
            .expect("cleanup runs");

        assert_eq!(report.removed_count(), 1, "{:?}", report.removed);
        assert!(
            fs::read_to_string(temp.path().join("Outside/meta.yaml"))
                .expect("outside meta")
                .contains("Anchored"),
            "outside content stays where it is"
        );
        assert!(
            !fs::read_to_string(src.join("Wall/meta.yaml"))
                .expect("inside meta")
                .contains("Anchored"),
            "configured source content is cleaned"
        );
    }
}

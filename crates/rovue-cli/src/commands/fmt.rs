use anyhow::Result;
use colored::Colorize;
use rovue_core::diagnostics::resolve_project_dir;
use rovue_core::yaml::MetaFile;
use serde_json::json;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

/// Rewrites the pre-1.0 keys of `rovue.yaml` without touching anything else.
///
/// Line based on purpose: a config is a file people comment, and a serde
/// round-trip would silently delete every comment in it.
fn migrated_config(text: &str) -> (String, Vec<String>) {
    let mut changes: Vec<String> = Vec::new();
    let mut lines: Vec<String> = Vec::new();

    for line in text.lines() {
        let is_top_level = !line.starts_with([' ', '\t']) && !line.trim_start().starts_with('#');
        if is_top_level {
            if line.starts_with("schemaVersion:") {
                // Rovue stopped writing the key: a config should describe the
                // project, not carry bookkeeping. Removing it here keeps the
                // migration path the same as a fresh `rovue init`.
                changes.push("removed schemaVersion (no longer written)".to_string());
                continue;
            } else if let Some(rest) = line.strip_prefix("sync:") {
                changes.push("sync: -> tree:".to_string());
                lines.push(format!("tree:{rest}"));
                continue;
            } else if let Some(rest) = line.strip_prefix("sync_mode:") {
                changes.push("sync_mode: -> mode:".to_string());
                lines.push(format!("mode:{rest}"));
                continue;
            }
        }
        lines.push(line.to_string());
    }

    let mut migrated = lines.join("\n");
    migrated.push('\n');
    (migrated, changes)
}

fn migrate_config(project_dir: &Path, check: bool) -> Result<(bool, Vec<String>)> {
    let config_path = project_dir.join("rovue.yaml");
    let Ok(current) = std::fs::read_to_string(&config_path) else {
        return Ok((false, Vec::new()));
    };

    let (migrated, changes) = migrated_config(&current);
    if changes.is_empty() || migrated == current {
        return Ok((false, Vec::new()));
    }

    if !check {
        std::fs::write(&config_path, &migrated)?;
    }
    Ok((true, changes))
}

pub fn execute(path: Option<PathBuf>, check: bool, migrate: bool, json_mode: bool) -> Result<()> {
    let target_dir = path.unwrap_or_else(|| PathBuf::from("."));
    let mut formatted_count = 0;
    let mut misformatted_files = Vec::new();

    for entry in WalkDir::new(&target_dir).into_iter().filter_map(|e| e.ok()) {
        if entry.file_name() == "meta.yaml" {
            let p = entry.path();
            if let Ok(meta) = MetaFile::load_from_file(p) {
                let current_content = std::fs::read_to_string(p)?;
                // Write back the line ending the file already had, otherwise a
                // CRLF checkout can never pass --check.
                let uses_crlf = current_content.contains("\r\n");
                let formatted_content = meta.to_string_with_eol(uses_crlf)?;

                if current_content != formatted_content {
                    if check {
                        misformatted_files.push(p.display().to_string());
                    } else {
                        meta.save_atomic_with_eol(p, uses_crlf)?;
                        formatted_count += 1;
                    }
                }
            }
        }
    }

    // Only an explicit --migrate (or --check, which reports it) touches the
    // project config: rewriting it behind the user's back is not formatting.
    let mut config_changes: Vec<String> = Vec::new();
    let mut config_path_reported: Option<String> = None;
    if migrate || check {
        // Reporting only: --check must never rewrite, and neither must a bare
        // --migrate run that the user did not ask to apply.
        let dry_run = !migrate || check;
        if let Ok(project_dir) = resolve_project_dir(Some(target_dir.clone())) {
            let (changed, changes) = migrate_config(&project_dir, dry_run)?;
            if changed {
                config_path_reported = Some(
                    project_dir
                        .join("rovue.yaml")
                        .display()
                        .to_string()
                        .replace('\\', "/")
                        .trim_start_matches("./")
                        .to_string(),
                );
                config_changes = changes;
            }
        }
    }

    // --check with problems is a CI failure: report honestly and exit non-zero.
    // Mirrors commands::check exit mechanism (std::process::exit) for --ci.
    let check_failed = check && (!misformatted_files.is_empty() || !config_changes.is_empty());
    let status = if check_failed {
        "check_failed"
    } else {
        "success"
    };

    if json_mode {
        println!(
            "{}",
            json!({
                "status": status,
                "formattedCount": formatted_count,
                "misformattedFiles": misformatted_files,
                "configPath": config_path_reported,
                "configChanges": config_changes,
            })
        );
    } else if check {
        if misformatted_files.is_empty() && config_changes.is_empty() {
            println!(
                "{} All meta.yaml files are properly formatted.",
                "✓".green().bold()
            );
        } else {
            if !misformatted_files.is_empty() {
                eprintln!("{} The following files are misformatted:", "✖".red().bold());
                for f in &misformatted_files {
                    eprintln!("  - {f}");
                }
            }
            if !config_changes.is_empty() {
                eprintln!(
                    "{} rovue.yaml needs migration (run without --check to apply):",
                    "▲".yellow().bold()
                );
                for change in &config_changes {
                    eprintln!("  - {change}");
                }
            }
        }
    } else {
        println!(
            "{} Formatted {} meta.yaml files",
            "✓".green().bold(),
            formatted_count
        );
        if !config_changes.is_empty() {
            println!(
                "{} Migrated {}: {}",
                "✓".green().bold(),
                config_path_reported.as_deref().unwrap_or("rovue.yaml"),
                config_changes.join(", ")
            );
        }
    }

    if check_failed {
        std::process::exit(1);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migration_renames_legacy_keys_and_keeps_comments() {
        let source = "# our project\nname: Game\nsync:\n  - src: src\n    target: game.Workspace.Rovue\nsync_mode: bidirectional\n";
        let (migrated, changes) = migrated_config(source);

        assert_eq!(changes.len(), 2, "changes: {changes:?}");
        assert!(migrated.starts_with("# our project\n"));
        assert!(migrated.contains("\ntree:\n"));
        assert!(migrated.contains("mode: bidirectional"));
        assert!(!migrated.contains("\nsync:"));
        assert!(!migrated.contains("sync_mode:"));
        assert!(!migrated.contains("schemaVersion"));
    }

    #[test]
    fn migration_removes_a_schema_version_and_keeps_the_rest() {
        let source =
            "schemaVersion: 1\nname: Game\ntree:\n  - src: src\n    target: game.Workspace.Rovue\n";
        let (migrated, changes) = migrated_config(source);

        assert_eq!(changes.len(), 1, "changes: {changes:?}");
        assert!(
            changes[0].contains("schemaVersion"),
            "the report names what was removed: {changes:?}"
        );
        assert!(!migrated.contains("schemaVersion"));
        assert!(migrated.starts_with("name: Game\n"));
        assert!(migrated.contains("    target: game.Workspace.Rovue"));
    }

    #[test]
    fn migration_is_a_no_op_on_a_current_config() {
        let source = "name: Game\ntree:\n  - src: src\n    target: game.Workspace.Rovue\n";
        let (migrated, changes) = migrated_config(source);
        assert!(changes.is_empty(), "changes: {changes:?}");
        assert_eq!(migrated, source);
    }

    #[test]
    fn migration_does_not_touch_nested_keys_that_begin_like_a_legacy_one() {
        let source =
            "name: Game\ntree:\n  - src: src\n    target: game.Workspace.Rovue\n    sync: nope\n";
        let (_, changes) = migrated_config(source);
        assert!(changes.is_empty(), "changes: {changes:?}");
    }
}

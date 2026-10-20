// Phase 0 subset: read-only checks; see docs/plan-sync-schema-and-dx.md.
//
// Only a slim, read-only environment/project health report is implemented here.
// The full `rovue doctor` (including fix/write actions) and `rovue diff`/`undo`
// / `explain` verbs are deliberately deferred (see the "Deliberately not shipped
// yet" section of docs/plan-sync-schema-and-dx.md). Nothing below writes.

use anyhow::Result;
use colored::Colorize;
use rovue_core::diagnostics::{check_project, resolve_project_dir};
use rovue_core::protocol::CURRENT_PROTOCOL_VERSION;
use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};

const DEFAULT_PORT: u16 = 7683;

pub fn execute(path: Option<PathBuf>, _json_mode: bool) -> Result<()> {
    let mut errors: usize = 0;
    let mut warnings: usize = 0;

    // (a) + (c): project resolution from the current working directory (and an
    // explicit path, if given).
    let project_dir = match resolve_project_dir(path.clone()) {
        Ok(dir) => {
            println!(
                "{} Project directory resolved: {}",
                "✓".green().bold(),
                dir.display()
            );
            Some(dir)
        }
        Err(err) => {
            errors += 1;
            println!("{} Project directory resolution: {}", "✖".red().bold(), err);
            None
        }
    };

    // (a): config diagnostics summary (full validation lives in `rovue check`).
    if let Some(dir) = project_dir.as_ref() {
        match check_project(dir) {
            Ok(report) => {
                let e = report.error_count();
                let w = report.warning_count();
                if e > 0 {
                    errors += 1;
                    println!(
                        "{} Configuration (rovue check): {} error(s), {} warning(s)",
                        "✖".red().bold(),
                        e,
                        w
                    );
                } else if w > 0 {
                    warnings += 1;
                    println!(
                        "{} Configuration (rovue check): no errors, {} warning(s)",
                        "▲".yellow().bold(),
                        w
                    );
                } else {
                    println!(
                        "{} Configuration (rovue check): no problems",
                        "✓".green().bold()
                    );
                }
            }
            Err(err) => {
                errors += 1;
                println!("{} Configuration (rovue check): {}", "✖".red().bold(), err);
            }
        }
    } else {
        println!(
            "{} Configuration (rovue check): skipped (no project directory)",
            "·".dimmed()
        );
    }

    // (b): sync/watch roots exist and are directories.
    if let Some(dir) = project_dir.as_ref() {
        match rovue_core::config::RovueConfig::load_from_dir(dir) {
            Ok(config) => {
                let mut roots: Vec<PathBuf> = Vec::new();
                roots.push(config.root.clone());
                for rule in config.effective_tree_rules() {
                    roots.push(rule.src.clone());
                }
                // De-duplicate while preserving order.
                let mut unique: Vec<PathBuf> = Vec::new();
                for root in roots {
                    if !unique.iter().any(|existing| existing == &root) {
                        unique.push(root);
                    }
                }

                let mut missing: usize = 0;
                let mut not_dir: usize = 0;
                for root in &unique {
                    let full = dir.join(root);
                    if !full.exists() {
                        missing += 1;
                    } else if !full.is_dir() {
                        not_dir += 1;
                    }
                }

                if not_dir > 0 {
                    errors += 1;
                    println!(
                        "{} Sync/watch roots: {} present as files (not directories)",
                        "✖".red().bold(),
                        not_dir
                    );
                } else if missing > 0 {
                    warnings += 1;
                    println!(
                        "{} Sync/watch roots: {}/{} missing ({})",
                        "▲".yellow().bold(),
                        missing,
                        unique.len(),
                        unique
                            .iter()
                            .filter(|root| !dir.join(root).exists())
                            .map(|root| root.display().to_string())
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                } else if unique.is_empty() {
                    println!("{} Sync/watch roots: none configured", "✓".green().bold());
                } else {
                    println!(
                        "{} Sync/watch roots: all {} present",
                        "✓".green().bold(),
                        unique.len()
                    );
                }
            }
            Err(_) => {
                println!(
                    "{} Sync/watch roots: skipped (config did not load)",
                    "·".dimmed()
                );
            }
        }
    } else {
        println!(
            "{} Sync/watch roots: skipped (no project directory)",
            "·".dimmed()
        );
    }

    // (d): server port availability for the configured port (or default 7683).
    let port = project_dir
        .as_ref()
        .and_then(|dir| rovue_core::config::RovueConfig::load_from_dir(dir).ok())
        .map(|config| config.port)
        .unwrap_or(DEFAULT_PORT);

    match TcpListener::bind(("127.0.0.1", port)) {
        Ok(listener) => {
            drop(listener);
            println!("{} Server port {}: available", "✓".green().bold(), port);
        }
        Err(err) => {
            errors += 1;
            println!("{} Server port {}: {}", "✖".red().bold(), port, err);
        }
    }

    // (e): CLI <-> plugin protocol compatibility, but only if a protocol/version
    // constant actually exists on both sides.
    let plugin_constant_path = find_plugin_protocol_constant(project_dir.as_ref());
    if let Some(path) = plugin_constant_path {
        match read_plugin_protocol_version(&path) {
            Some(plugin_version) => {
                if plugin_version == CURRENT_PROTOCOL_VERSION {
                    println!(
                        "{} Plugin protocol compatibility: {} (core) == {} (plugin)",
                        "✓".green().bold(),
                        CURRENT_PROTOCOL_VERSION,
                        plugin_version
                    );
                } else {
                    errors += 1;
                    println!(
                        "{} Plugin protocol compatibility: core {} != plugin {}",
                        "✖".red().bold(),
                        CURRENT_PROTOCOL_VERSION,
                        plugin_version
                    );
                }
            }
            None => {
                warnings += 1;
                println!(
                    "{} Plugin protocol compatibility: could not parse version in {}",
                    "▲".yellow().bold(),
                    path.display()
                );
            }
        }
    } else {
        println!(
            "{} Plugin protocol compatibility: skipped (no protocol/version constant found)",
            "·".dimmed()
        );
    }

    println!();
    if errors > 0 {
        println!("{} {} error(s) found.", "✖".red().bold(), errors);
        std::process::exit(1);
    } else if warnings > 0 {
        println!(
            "{} All checks passed ({} warning(s)).",
            "✓".green().bold(),
            warnings
        );
    } else {
        println!("{} All checks passed.", "✓".green().bold());
    }

    Ok(())
}

fn find_plugin_protocol_constant(project_dir: Option<&PathBuf>) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(dir) = project_dir {
        candidates.push(dir.join("src/Network/init.luau"));
        // If the project lives inside a repo, look for a sibling plugin tree.
        if let Some(parent) = dir.parent() {
            candidates.push(parent.join("plugin/src/Network/init.luau"));
            candidates.push(parent.join("src/Network/init.luau"));
        }
    }
    candidates.push(PathBuf::from("plugin/src/Network/init.luau"));
    candidates.push(PathBuf::from("src/Network/init.luau"));

    for candidate in candidates {
        if candidate.is_file() {
            // Confirm it actually declares the constant before claiming support.
            if let Ok(text) = fs::read_to_string(&candidate) {
                if text.contains("PROTOCOL_VERSION") {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn read_plugin_protocol_version(path: &Path) -> Option<u16> {
    let text = fs::read_to_string(path).ok()?;
    // Match `Network.PROTOCOL_VERSION = 1` or `PROTOCOL_VERSION = 1`.
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.contains("PROTOCOL_VERSION") && trimmed.contains('=') {
            let after_eq = trimmed.split('=').nth(1)?;
            let digits: String = after_eq.chars().filter(|c| c.is_ascii_digit()).collect();
            if !digits.is_empty() {
                return digits.parse::<u16>().ok();
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_plugin_version_parses_assignment() {
        let temp = std::env::temp_dir().join(format!("rovue-doctor-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&temp);
        std::fs::create_dir_all(&temp).unwrap();
        let file = temp.join("init.luau");
        std::fs::write(&file, "Network.PROTOCOL_VERSION = 7\n").unwrap();
        assert_eq!(read_plugin_protocol_version(&file), Some(7));
        let _ = std::fs::remove_dir_all(&temp);
    }
}

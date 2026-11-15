use anyhow::Result;
use colored::Colorize;
use rovue_core::yaml::MetaFile;
use serde_json::json;
use std::path::PathBuf;
use walkdir::WalkDir;

pub fn execute(path: Option<PathBuf>, check: bool, json_mode: bool) -> Result<()> {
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

    // --check with problems is a CI failure: report honestly and exit non-zero.
    // Mirrors commands::check exit mechanism (std::process::exit) for --ci.
    let check_failed = check && !misformatted_files.is_empty();

    if json_mode {
        println!(
            "{}",
            json!({
                "status": if check_failed { "check_failed" } else { "success" },
                "formattedCount": formatted_count,
                "misformattedFiles": misformatted_files,
            })
        );
    } else if check {
        if misformatted_files.is_empty() {
            println!(
                "{} All meta.yaml files are properly formatted.",
                "✓".green().bold()
            );
        } else {
            eprintln!("{} The following files are misformatted:", "✖".red().bold());
            for f in &misformatted_files {
                eprintln!("  - {f}");
            }
        }
    } else {
        println!(
            "{} Formatted {} meta.yaml files",
            "✓".green().bold(),
            formatted_count
        );
    }

    if check_failed {
        std::process::exit(1);
    }

    Ok(())
}

use anyhow::Result;
use colored::Colorize;
use rovue_core::import::{import_rojo, RojoImportOptions};
use std::path::PathBuf;

pub fn execute_rojo(
    project: Option<PathBuf>,
    output: PathBuf,
    dry_run: bool,
    allow_lossy: bool,
    json_mode: bool,
) -> Result<()> {
    let project_path = project.unwrap_or_else(|| PathBuf::from("default.project.json"));
    let project_path = if project_path.is_dir() {
        project_path.join("default.project.json")
    } else {
        project_path
    };

    let report = import_rojo(&RojoImportOptions {
        project_path,
        output_dir: output,
        dry_run,
        allow_lossy,
    })?;

    if json_mode {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        let action = if report.dry_run {
            "Planned"
        } else {
            "Imported"
        };
        println!(
            "{} {} {} instance(s), {} script(s), {} file(s)",
            if report.dry_run {
                "ℹ".cyan().bold()
            } else {
                "✓".green().bold()
            },
            action,
            report.converted_instances,
            report.converted_scripts,
            report.converted_files
        );
        println!("  Output: {}", report.output.display());

        if !report.unsupported_files.is_empty() {
            let mode = if report.lossy {
                "copied with --allow-lossy"
            } else {
                "not converted"
            };
            println!(
                "  {} unsupported file(s) {}:",
                report.unsupported_files.len(),
                mode.yellow()
            );
            for issue in &report.unsupported_files {
                println!("    - {}: {}", issue.path.display(), issue.reason);
            }
        }

        for warning in &report.warnings {
            println!(
                "  {} {}: {}",
                "warning".yellow().bold(),
                warning.path.display(),
                warning.reason
            );
        }

        if report.dry_run {
            println!("  No files were written.");
        } else {
            println!(
                "  Report: {}",
                report.output.join(".rovue-import-report.json").display()
            );
        }
    }

    Ok(())
}

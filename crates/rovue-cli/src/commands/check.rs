use anyhow::Result;
use colored::Colorize;
use rovue_core::diagnostics::{check_project, resolve_project_dir, Severity};
use std::path::PathBuf;

pub fn execute(path: Option<PathBuf>, strict: bool, ci: bool, json_mode: bool) -> Result<()> {
    let project_dir = resolve_project_dir(path)?;
    let report = check_project(&project_dir)?;
    let valid = report.is_valid(strict);

    // The exit code is the contract for CI; everything else is for humans and
    // for the editor. A plain run never fails so that `--json` consumers can
    // read an invalid report without special-casing the process status.
    if json_mode {
        println!("{}", report.to_json(strict));
    } else {
        for diagnostic in &report.diagnostics {
            let badge = match diagnostic.severity {
                Severity::Error => "✖".red().bold().to_string(),
                Severity::Warning => "▲".yellow().bold().to_string(),
                Severity::Info => "·".dimmed().to_string(),
            };
            println!(
                "{} {} {} {}",
                badge,
                diagnostic.code.bold(),
                diagnostic.message,
                format!("({})", diagnostic.path).dimmed()
            );
        }

        let errors = report.error_count();
        let warnings = report.warning_count();
        if valid {
            println!(
                "{} {}",
                "✓".green().bold(),
                if warnings == 0 {
                    "No problems found.".to_string()
                } else {
                    format!("No errors ({warnings} warning(s)).")
                }
            );
        } else {
            println!(
                "{} {} error(s), {} warning(s) in {}",
                "✖".red().bold(),
                errors,
                warnings,
                project_dir.display()
            );
        }

        if !strict && errors == 0 && warnings > 0 {
            println!(
                "{}",
                "Run with --strict to treat warnings as errors.".dimmed()
            );
        }
    }

    if ci && !valid {
        std::process::exit(1);
    }

    Ok(())
}

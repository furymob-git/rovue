//! `rovue-dev` — a dev-only validation harness for the protected-properties
//! list. See `docs/defaults-validation.md`.

use anyhow::Result;
use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(
    name = "rovue-dev",
    author = "furymob-git",
    version,
    about = "Dev-only validation harness for Rovue's protected-properties list",
    long_about = "Reproduces rbx_reflector's defaults-place procedure against our capture \
                  (defaults.json): generate an empty place with one instance per creatable \
                  class, let Studio resave it, then diff the result to find properties Studio \
                  always writes and we would omit."
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Write an empty place with one instance per creatable class.
    GenPlace {
        #[arg(
            long,
            value_name = "PATH",
            default_value = "target/defaults-harness/defaults-place.rbxlx",
            help = "Where to write the place"
        )]
        out: PathBuf,
    },

    /// Compare a Studio-resaved place against a captured defaults.json.
    Diff {
        #[arg(
            long,
            value_name = "PLACE",
            help = "The place Studio resaved (open the generated place, Ctrl+S as a new file)"
        )]
        saved: PathBuf,

        #[arg(
            long,
            value_name = "JSON",
            help = "Capture to compare against (default: nearest defaults.json)"
        )]
        capture: Option<PathBuf>,

        #[arg(
            long,
            value_name = "DIR",
            default_value = "target/defaults-harness",
            help = "Directory for the Markdown and JSON reports"
        )]
        out_dir: PathBuf,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Commands::GenPlace { out } => {
            let report = rovue_dev::gen_place::generate(&out)?;
            println!(
                "wrote {} ({} items from {} creatable classes)",
                report.out.display(),
                report.item_count,
                report.class_count
            );
            if !report.skipped.is_empty() {
                println!(
                    "skipped studio-hostile classes: {}",
                    report.skipped.join(", ")
                );
            }
            println!("hosted (nested, not at root): {}", report.hosted.join(", "));
            println!();
            println!("Next: open the place in Studio, let it load, save as a NEW file");
            println!("(Ctrl+S -> Save As), close Studio, then:");
            println!("  rovue-dev diff --saved <that file>");
        }
        Commands::Diff {
            saved,
            capture,
            out_dir,
        } => {
            let options = rovue_dev::diff::DiffOptions {
                saved,
                capture,
                capture_search_start: std::env::current_dir()?,
                out_dir,
            };
            let report = rovue_dev::diff::run(&options)?;

            println!("saved place:  {}", report.saved);
            println!(
                "capture:      {}",
                report.capture.as_deref().unwrap_or("not found")
            );
            println!("classes:      {}", report.classes_instantiated);
            println!("properties:   {}", report.properties_seen);
            println!("divergences:  {}", report.divergences.len());
            println!("db conflicts: {}", report.db_capture_conflicts.len());
            println!(
                "not created:  {} of {}",
                report.classes_not_instantiated.len(),
                report.requested_classes
            );
            println!("uncomparable: {}", report.uncomparable_values.len());
            println!("report:       {}", options.out_dir.display());
        }
    }
    Ok(())
}

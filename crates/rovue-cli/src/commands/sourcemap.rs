use anyhow::{bail, Result};
use colored::Colorize;
use notify::{Config, RecommendedWatcher, RecursiveMode, Watcher};
use rovue_core::config::RovueConfig;
use rovue_core::sourcemap::SourcemapGenerator;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub fn execute(
    output: PathBuf,
    path: Option<PathBuf>,
    watch: bool,
    pretty: bool,
    non_strict: bool,
    json_mode: bool,
) -> Result<()> {
    if non_strict {
        bail!("--non-strict is not implemented yet; remove the flag to generate a sourcemap");
    }

    let current_dir = std::env::current_dir()?;
    let root_src = path.unwrap_or_else(|| current_dir.join("src"));

    let (config, project_dir) = match RovueConfig::load_from_dir(&current_dir)
        .or_else(|_| RovueConfig::load_from_dir(&root_src))
    {
        Ok(config) => (config, current_dir.clone()),
        Err(_) => (RovueConfig::default_project(None), current_dir.clone()),
    };

    // A project with no `name:` is named after its folder.
    let project_name = config.project_name(&project_dir);

    generate_and_write(&root_src, &output, &project_name, pretty, json_mode)?;

    if watch {
        if !json_mode {
            println!(
                "{} Watching {} for changes…",
                "⟳".cyan().bold(),
                root_src.display().to_string().dimmed()
            );
        }

        let (tx, rx) = mpsc::channel();

        let mut watcher = RecommendedWatcher::new(tx, Config::default())?;
        watcher.watch(&root_src, RecursiveMode::Recursive)?;

        let debounce = Duration::from_millis(100);
        let mut last_regen = Instant::now();

        loop {
            match rx.recv() {
                Ok(_event) => {
                    // Drain any queued events within the debounce window
                    while rx.try_recv().is_ok() {}

                    if last_regen.elapsed() < debounce {
                        continue;
                    }
                    last_regen = Instant::now();

                    match generate_and_write(&root_src, &output, &project_name, pretty, json_mode) {
                        Ok(_) => {}
                        Err(e) => {
                            if !json_mode {
                                eprintln!(
                                    "{} Sourcemap regeneration failed: {}",
                                    "✗".red().bold(),
                                    e
                                );
                            }
                        }
                    }
                }
                Err(e) => {
                    if !json_mode {
                        eprintln!("{} Watch error: {}", "✗".red().bold(), e);
                    }
                    break;
                }
            }
        }
    }

    Ok(())
}

fn generate_and_write(
    root_src: &Path,
    output: &Path,
    project_name: &str,
    pretty: bool,
    json_mode: bool,
) -> Result<()> {
    let map_tree = SourcemapGenerator::generate(root_src, project_name)?;
    SourcemapGenerator::write_to_file(&map_tree, output, pretty)?;

    if json_mode {
        println!(
            "{}",
            json!({
                "status": "success",
                "output": output.display().to_string(),
                "pretty": pretty
            })
        );
    } else {
        println!(
            "{} Generated sourcemap at {} {}",
            "✓".green().bold(),
            output.display().to_string().bold(),
            if pretty { "[Pretty]" } else { "[Minified]" }.dimmed()
        );
    }

    Ok(())
}

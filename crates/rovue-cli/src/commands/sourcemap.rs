use anyhow::Result;
use colored::Colorize;
use rovue_core::config::RovueConfig;
use rovue_core::sourcemap::SourcemapGenerator;
use serde_json::json;
use std::path::PathBuf;

pub fn execute(
    output: PathBuf,
    watch: bool,
    _non_strict: bool,
    json_mode: bool,
) -> Result<()> {
    let current_dir = std::env::current_dir()?;
    let config = RovueConfig::load_from_dir(&current_dir)
        .unwrap_or_else(|_| RovueConfig::default_project("MyProject"));

    let root_src = current_dir.join("src");
    let map_tree = SourcemapGenerator::generate(&root_src, &config.name)?;
    SourcemapGenerator::write_to_file(&map_tree, &output)?;

    if json_mode {
        println!(
            "{}",
            json!({
                "status": "success",
                "output": output.display().to_string(),
                "watching": watch
            })
        );
    } else {
        println!(
            "{} Generated sourcemap at {}",
            "✓".green().bold(),
            output.display().to_string().bold()
        );
    }

    Ok(())
}

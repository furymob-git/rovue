use anyhow::Result;
use colored::Colorize;
use rovue_core::builder::ProjectBuilder;
use serde_json::json;
use std::path::PathBuf;

pub fn execute(
    output: Option<PathBuf>,
    path: PathBuf,
    target: Option<String>,
    minify: bool,
    json_mode: bool,
) -> Result<()> {
    let output_file = output.unwrap_or_else(|| PathBuf::from("place.rbxl"));
    let is_place = match target.as_deref() {
        Some("model") => false,
        _ => output_file.extension().and_then(|s| s.to_str()) != Some("rbxm"),
    };

    ProjectBuilder::build(&path, &output_file, is_place)?;

    if json_mode {
        println!(
            "{}",
            json!({
                "status": "success",
                "output": output_file.display().to_string(),
                "target": if is_place { "place" } else { "model" },
                "minified": minify
            })
        );
    } else {
        println!(
            "{} Successfully built {} ({}) from {}",
            "✓".green().bold(),
            output_file.display().to_string().bold(),
            if is_place { "Place" } else { "Model" },
            path.display()
        );
    }

    Ok(())
}

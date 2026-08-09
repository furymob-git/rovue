use anyhow::Result;
use colored::Colorize;
use rovue_core::yaml::MetaFile;
use serde_json::json;
use std::fs;
use std::path::PathBuf;

pub fn execute(
    class_name: String,
    name: Option<String>,
    path: PathBuf,
    template: Option<String>,
    props: Vec<String>,
    json_mode: bool,
) -> Result<()> {
    let instance_name = name.unwrap_or_else(|| class_name.clone());
    let target_dir = path.join(&instance_name);

    fs::create_dir_all(&target_dir)?;

    let meta_path = target_dir.join("meta.yaml");
    let mut meta = MetaFile::new(&class_name);

    for p in props {
        if let Some((k, v)) = p.split_once('=') {
            let yaml_val = serde_yaml::from_str(v).unwrap_or(serde_yaml::Value::String(v.to_string()));
            meta.properties.insert(k.trim().to_string(), yaml_val);
        }
    }

    meta.save_atomic(&meta_path)?;

    let is_executable = matches!(
        class_name.as_str(),
        "Script" | "LocalScript" | "ModuleScript"
    );

    if is_executable {
        let init_path = target_dir.join("init.luau");
        if !init_path.exists() {
            let code_template = match (class_name.as_str(), template.as_deref()) {
                ("ModuleScript", _) => "local Module = {}\n\nreturn Module\n",
                ("LocalScript", _) => "-- Client LocalScript\n",
                _ => "-- Server Script\n",
            };
            fs::write(init_path, code_template)?;
        }
    }

    if json_mode {
        println!(
            "{}",
            json!({
                "status": "success",
                "className": class_name,
                "name": instance_name,
                "path": target_dir.display().to_string()
            })
        );
    } else {
        println!(
            "{} Created instance [{}] {} at {}",
            "✓".green().bold(),
            class_name.cyan(),
            instance_name.bold(),
            target_dir.display()
        );
    }

    Ok(())
}

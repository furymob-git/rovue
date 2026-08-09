use anyhow::Result;
use colored::Colorize;
use rovue_core::yaml::MetaFile;
use serde_json::json;
use std::fs;
use std::path::PathBuf;

pub fn execute(
    mut path: PathBuf,
    file: Option<PathBuf>,
    raw: bool,
    props: Vec<(String, String)>,
    json_mode: bool,
) -> Result<()> {
    if !path.exists() {
        fs::create_dir_all(&path)?;
    }

    let meta_path = path.join("meta.yaml");
    let mut meta = if meta_path.exists() {
        MetaFile::load_from_file(&meta_path)?
    } else {
        MetaFile::new("Folder")
    };

    if let Some(file_path) = file {
        let content = fs::read_to_string(&file_path)?;
        let external_meta = MetaFile::parse(&content)?;
        for (k, v) in external_meta.properties {
            meta.properties.insert(k, v);
        }
    }

    for (k, v) in props {
        if k.eq_ignore_ascii_case("Name") {
            let new_name = v.trim();
            if !new_name.is_empty() {
                let parent_dir = path.parent().unwrap_or_else(|| std::path::Path::new(".")).to_path_buf();
                let new_path = parent_dir.join(new_name);
                if new_path != path {
                    fs::rename(&path, &new_path)?;
                    path = new_path;
                }
            }
            continue;
        }

        if k.eq_ignore_ascii_case("Parent") {
            let target_parent = PathBuf::from(v.trim());
            if !target_parent.exists() {
                fs::create_dir_all(&target_parent)?;
            }
            let dir_name = path.file_name().unwrap_or_default().to_os_string();
            let new_path = target_parent.join(dir_name);
            if new_path != path {
                fs::rename(&path, &new_path)?;
                path = new_path;
            }
            continue;
        }

        if k.eq_ignore_ascii_case("Source") {
            let init_path = path.join("init.luau");
            fs::write(init_path, v)?;
            continue;
        }

        let val = if raw {
            serde_yaml::Value::String(v)
        } else {
            serde_yaml::from_str(&v).unwrap_or(serde_yaml::Value::String(v))
        };
        meta.properties.insert(k, val);
    }

    let meta_path = path.join("meta.yaml");
    meta.save_atomic(&meta_path)?;

    if json_mode {
        println!(
            "{}",
            json!({
                "status": "success",
                "path": path.display().to_string(),
                "properties": meta.properties
            })
        );
    } else {
        println!(
            "{} Updated instance at {}",
            "✓".green().bold(),
            path.display().to_string().bold()
        );
    }

    Ok(())
}

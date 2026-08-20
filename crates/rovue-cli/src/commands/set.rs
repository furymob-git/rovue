use anyhow::Result;
use colored::Colorize;
use rovue_core::reflection::ReflectionEngine;
use rovue_core::types::RobloxTypeParser;
use rovue_core::yaml::MetaFile;
use serde_json::json;
use std::fs;
use std::path::PathBuf;

pub fn execute(
    mut path: PathBuf,
    file: Option<PathBuf>,
    force: bool,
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
            ReflectionEngine::upsert_property(
                &meta.class_name,
                &mut meta.properties,
                &k,
                v,
                force,
            )?;
        }
    }

    for (k, v) in props {
        if k.eq_ignore_ascii_case("ClassName") {
            let raw_class = v.trim();
            if !raw_class.is_empty() {
                let canonical_class =
                    ReflectionEngine::validate_and_canonicalize_class_name(raw_class, force)?;
                meta.class_name = canonical_class.clone();
                ReflectionEngine::purge_invalid_properties(&canonical_class, &mut meta.properties);
            }
            continue;
        }

        if k.eq_ignore_ascii_case("Name") {
            let new_name = v.trim();
            if !new_name.is_empty() {
                let parent_dir = path
                    .parent()
                    .unwrap_or_else(|| std::path::Path::new("."))
                    .to_path_buf();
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

        if k.eq_ignore_ascii_case("Tags") {
            let tags: Vec<String> = if v.trim().is_empty() || v.trim() == "[]" {
                Vec::new()
            } else if let Ok(parsed_tags) = serde_json::from_str::<Vec<String>>(&v) {
                parsed_tags
            } else {
                v.split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            };
            meta.tags = if tags.is_empty() { None } else { Some(tags) };
            continue;
        }

        if k.eq_ignore_ascii_case("Attributes") {
            let attrs: Option<std::collections::BTreeMap<String, serde_yaml::Value>> =
                if v.trim().is_empty() || v.trim() == "{}" {
                    None
                } else if let Ok(parsed_attrs) = serde_json::from_str::<
                    std::collections::BTreeMap<String, serde_yaml::Value>,
                >(&v)
                {
                    if parsed_attrs.is_empty() {
                        None
                    } else {
                        Some(parsed_attrs)
                    }
                } else {
                    None
                };
            meta.attributes = attrs;
            continue;
        }

        if let Some((_, attr_name)) = k.split_once(':') {
            if k.starts_with("attr:") || k.starts_with("Attribute:") {
                let mut current_attrs = meta.attributes.unwrap_or_default();
                if v.is_empty() && raw {
                    current_attrs.remove(attr_name);
                } else {
                    let parsed_val =
                        serde_yaml::from_str(&v).unwrap_or(serde_yaml::Value::String(v));
                    current_attrs.insert(attr_name.to_string(), parsed_val);
                }
                meta.attributes = if current_attrs.is_empty() {
                    None
                } else {
                    Some(current_attrs)
                };
                continue;
            }
        }

        let canonical_key =
            ReflectionEngine::validate_and_canonicalize_property(&meta.class_name, &k, force)?;

        let val = if raw {
            serde_yaml::Value::String(v)
        } else if let Some(expected_type) =
            ReflectionEngine::get_property_type(&meta.class_name, &canonical_key)
        {
            RobloxTypeParser::parse_value(&expected_type, &v)?
        } else {
            serde_yaml::from_str(&v).unwrap_or(serde_yaml::Value::String(v))
        };
        ReflectionEngine::upsert_property(
            &meta.class_name,
            &mut meta.properties,
            &canonical_key,
            val,
            true,
        )?;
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

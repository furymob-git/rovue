use anyhow::Result;
use colored::Colorize;
use rovue_core::naming::{
    apply_directory_renames, directory_entries, name_override, normalize_siblings,
    unique_storage_name,
};
use rovue_core::reflection::ReflectionEngine;
use rovue_core::types::RobloxTypeParser;
use rovue_core::yaml::MetaFile;
use serde_json::json;
use std::fs;
use std::path::PathBuf;

pub fn execute(
    raw_class_name: String,
    path_arg: Option<PathBuf>,
    template: Option<String>,
    force: bool,
    props: Vec<(String, String)>,
    json_mode: bool,
) -> Result<()> {
    let class_name =
        ReflectionEngine::validate_and_canonicalize_class_name(&raw_class_name, force)?;
    let mut instance_name: Option<String> = None;
    let mut parent_path = PathBuf::from("src");
    let mut source_content: Option<String> = None;
    let mut extra_properties = Vec::new();

    if let Some(ref p) = path_arg {
        parent_path = p.clone();
    }

    for (k, v) in props {
        if k.eq_ignore_ascii_case("Name") {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                instance_name = Some(trimmed.to_string());
            }
            continue;
        }

        if k.eq_ignore_ascii_case("Parent") {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                parent_path = PathBuf::from(trimmed);
            }
            continue;
        }

        if k.eq_ignore_ascii_case("Source") {
            source_content = Some(v);
            continue;
        }

        extra_properties.push((k, v));
    }

    if instance_name.is_none() {
        if let Some(ref p) = path_arg {
            if p != &PathBuf::from("src") && p.file_name().is_some() {
                if let Some(name_str) = p.file_name() {
                    let name_s = name_str.to_string_lossy().to_string();
                    if let Some(parent) = p.parent() {
                        if !parent.as_os_str().is_empty() {
                            parent_path = parent.to_path_buf();
                            instance_name = Some(name_s);
                        }
                    }
                }
            }
        }
    }

    let final_name = instance_name.unwrap_or_else(|| class_name.clone());

    // Resolve every property before touching the disk: a rejected value must
    // not leave an empty instance directory behind.
    let mut properties: std::collections::BTreeMap<String, serde_yaml::Value> =
        std::collections::BTreeMap::new();
    for (k, v) in extra_properties {
        let canonical_key =
            ReflectionEngine::validate_and_canonicalize_property(&class_name, &k, false)?;
        // The same contract as `rovue set`: a family the build cannot export
        // never enters meta.yaml, so an instance cannot be created holding a
        // value that disappears on the next build.
        if let Some(reason) = ReflectionEngine::storage_refusal(&class_name, &canonical_key) {
            anyhow::bail!("{}.{} {}", class_name, canonical_key, reason);
        }
        let yaml_val = if let Some(expected_type) =
            ReflectionEngine::get_property_type(&class_name, &canonical_key)
        {
            RobloxTypeParser::parse_value(&expected_type, &v)?
        } else {
            serde_yaml::from_str(&v).unwrap_or(serde_yaml::Value::String(v))
        };
        // Sharing `upsert_property` with `rovue set` keeps the canonical rules
        // identical: `--BrickColor` writes `Color` on a BasePart, and a
        // shadowed alias never lands in the file.
        ReflectionEngine::upsert_property(
            &class_name,
            &mut properties,
            &canonical_key,
            yaml_val,
            false,
        )?;
    }

    // Two Roblox siblings may share a name, but one directory cannot. The
    // directory gets a unique alias; meta.yaml keeps the actual name.
    let mut used = directory_entries(&parent_path);
    let directory_name = unique_storage_name(&final_name, &class_name, &mut used);
    let target_dir = parent_path.join(&directory_name);

    fs::create_dir_all(&target_dir)?;

    let meta_path = target_dir.join("meta.yaml");
    let mut meta = MetaFile::new(&class_name);
    meta.name = name_override(&final_name, &directory_name);
    meta.properties = properties;

    meta.save_atomic(&meta_path)?;

    let is_executable = matches!(
        class_name.as_str(),
        "Script" | "LocalScript" | "ModuleScript"
    );

    if is_executable || source_content.is_some() {
        let init_path = target_dir.join("init.luau");
        if let Some(src) = source_content {
            fs::write(init_path, src)?;
        } else if !init_path.exists() {
            let code_template = match (class_name.as_str(), template.as_deref()) {
                ("ModuleScript", _) => "local Module = {}\n\nreturn Module\n",
                ("LocalScript", _) => "-- Client LocalScript\n",
                _ => "-- Server Script\n",
            };
            fs::write(init_path, code_template)?;
        }
    }

    // A second `Foo` turns the first storage folder into `Foo (1)` too; a
    // removed duplicate later returns the survivor to `Foo`.
    let renames = normalize_siblings(&parent_path)?;
    let target_dir = apply_directory_renames(&target_dir, &renames);

    if json_mode {
        println!(
            "{}",
            json!({
                "status": "success",
                "className": class_name,
                "name": final_name,
                "path": target_dir.display().to_string()
            })
        );
    } else {
        println!(
            "{} Created instance [{}] {} at {}",
            "✓".green().bold(),
            class_name.cyan(),
            final_name.bold(),
            target_dir.display()
        );
    }

    Ok(())
}

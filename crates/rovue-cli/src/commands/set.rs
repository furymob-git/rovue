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
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

#[allow(clippy::too_many_arguments)]
pub fn execute(
    mut path: PathBuf,
    file: Option<PathBuf>,
    force: bool,
    raw: bool,
    props: Vec<(String, String)>,
    attributes: Vec<(String, String)>,
    tags: Vec<String>,
    json_mode: bool,
) -> Result<()> {
    if !path.exists() {
        fs::create_dir_all(&path)?;
    }

    let mut normalization_roots: Vec<PathBuf> = Vec::new();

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
                let current_dir_name = path
                    .file_name()
                    .map(|value| value.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let current_name = meta
                    .name
                    .clone()
                    .unwrap_or_else(|| current_dir_name.clone());
                if new_name != current_name {
                    let parent_dir = path
                        .parent()
                        .unwrap_or_else(|| std::path::Path::new("."))
                        .to_path_buf();
                    let mut used = directory_entries(&parent_dir);
                    // The current folder is being renamed, not duplicated: its
                    // own entry must not force an unnecessary `(2)` suffix.
                    used.remove(&current_dir_name.to_lowercase());
                    let class_name = meta.class_name.clone();
                    let directory_name = unique_storage_name(new_name, &class_name, &mut used);
                    let new_path = parent_dir.join(&directory_name);
                    if new_path != path {
                        fs::rename(&path, &new_path)?;
                        path = new_path;
                    }
                    meta.name = name_override(new_name, &directory_name);
                }
            }
            continue;
        }

        if k.eq_ignore_ascii_case("Parent") {
            let target_parent = PathBuf::from(v.trim());
            if !target_parent.exists() {
                fs::create_dir_all(&target_parent)?;
            }
            if let Some(old_parent) = non_empty_parent(&path) {
                normalization_roots.push(old_parent);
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
            let parsed_tags: Vec<String> = if v.trim().is_empty() || v.trim() == "[]" {
                Vec::new()
            } else if let Ok(parsed) = serde_json::from_str::<Vec<String>>(&v) {
                parsed
            } else {
                v.split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            };
            meta.tags = if parsed_tags.is_empty() {
                None
            } else {
                Some(parsed_tags)
            };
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

        let canonical_key =
            ReflectionEngine::validate_and_canonicalize_property(&meta.class_name, &k, force)?;

        // A value Rovue cannot write back is not a project value. Refusing it
        // here is clearer than accepting it into `meta.yaml` and silently
        // dropping it during the next build.
        if rovue_core::studio_catalog::is_denied(&meta.class_name, &canonical_key) {
            anyhow::bail!(
                "{} is removed from Studio's Properties panel and cannot be set",
                format!("{}.{}", meta.class_name, canonical_key).yellow()
            );
        }
        if let Some(row) = rovue_core::studio_catalog::StudioCatalog::active()
            .row(&meta.class_name, &canonical_key)
        {
            let kind = row.kind();
            if !kind.round_trippable() {
                anyhow::bail!(
                    "{} is a {} property, which Rovue cannot store in a project file",
                    format!("{}.{}", meta.class_name, canonical_key).yellow(),
                    kind.type_name()
                );
            }
        }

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

    if !attributes.is_empty() {
        let mut current_attrs = meta.attributes.unwrap_or_default();
        for (attr_name, attr_val) in attributes {
            let parsed_val = if raw {
                serde_yaml::Value::String(attr_val)
            } else {
                serde_yaml::from_str(&attr_val).unwrap_or(serde_yaml::Value::String(attr_val))
            };
            current_attrs.insert(attr_name, parsed_val);
        }
        meta.attributes = if current_attrs.is_empty() {
            None
        } else {
            Some(current_attrs)
        };
    }

    if !tags.is_empty() {
        let mut current_tags = meta.tags.unwrap_or_default();
        for tag in tags {
            if !tag.is_empty() && !current_tags.contains(&tag) {
                current_tags.push(tag);
            }
        }
        meta.tags = if current_tags.is_empty() {
            None
        } else {
            Some(current_tags)
        };
    }

    let meta_path = path.join("meta.yaml");
    meta.save_atomic(&meta_path)?;

    if let Some(parent) = non_empty_parent(&path) {
        normalization_roots.push(parent);
    }
    let mut renames = Vec::new();
    let mut seen = HashSet::new();
    for parent in normalization_roots {
        if seen.insert(parent.clone()) {
            renames.extend(normalize_siblings(&parent)?);
        }
    }
    path = apply_directory_renames(&path, &renames);

    if json_mode {
        println!(
            "{}",
            json!({
                "status": "success",
                "path": path.display().to_string(),
                "properties": meta.properties,
                "attributes": meta.attributes,
                "tags": meta.tags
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

fn non_empty_parent(path: &Path) -> Option<PathBuf> {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(Path::to_path_buf)
}

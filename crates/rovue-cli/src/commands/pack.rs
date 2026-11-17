use anyhow::{bail, Result};
use colored::Colorize;
use rovue_core::builder::ProjectBuilder;
use rovue_core::config::{ModelFormat, RovueConfig};
use rovue_core::diagnostics::resolve_project_dir;
use rovue_core::model_file::{self, PackedModel};
use std::fs;
use std::path::{Path, PathBuf};

/// `rovue pack <instance>`: turn an instance directory into `pack.rbxm`.
///
/// The folder becomes atomic. Its `meta.yaml`, `init.*` and child directories
/// move into the file, so the folder holds exactly one instance from now on.
pub fn execute(
    path: PathBuf,
    format: Option<String>,
    depth: Option<u32>,
    json_mode: bool,
) -> Result<()> {
    let project_dir = resolve_project_dir(None)?;
    let config = RovueConfig::load_from_dir(&project_dir)?;
    let target = if path.is_absolute() {
        path
    } else {
        project_dir.join(path)
    };

    if !target.is_dir() {
        bail!("'{}' is not an instance directory", target.display());
    }

    let existing = model_file::find_in_dir(&target);
    let format = match format {
        Some(value) => parse_format(&value)?,
        None => match &existing {
            Some((_, format)) => *format,
            None => config
                .policy_for_disk_path(&relative_to(&project_dir, &target))
                .models
                .map(|models| models.format)
                .unwrap_or_default(),
        },
    };
    let file = target.join(format!("{}.{}", model_file::MODEL_STEM, format.extension()));

    if let Some((old_file, old_format)) = existing {
        // The pack is already the instance. Anything else beside it would be
        // silently discarded by `remove_unpacked_entries` below, so refuse
        // instead of deleting content that may be newer than the file.
        ensure_only_pack_entries(&target)?;
        let mut packed = PackedModel::read(&target, old_file.clone(), old_format)?;
        if let Some(depth) = depth {
            model_file::prune_depth(&mut packed.dom, packed.root_ref, depth);
        }
        let root_name = folder_name(&target);
        if let Some(root) = packed.dom.get_by_ref_mut(packed.root_ref) {
            root.name = root_name;
        }
        let roots = packed.dom.root().children().to_vec();
        model_file::write_dom(&mut packed.dom, &roots, &file)?;
        if old_file != file {
            fs::remove_file(&old_file)?;
        }
    } else {
        ProjectBuilder::pack_instance(
            &target,
            &file,
            &config,
            &project_dir,
            depth,
            format == ModelFormat::Rbxmx,
        )?;
        remove_unpacked_entries(&target, &file)?;
    }

    if json_mode {
        println!(
            "{}",
            serde_json::json!({
                "status": "success",
                "instance": target.display().to_string(),
                "file": file.display().to_string(),
                "format": format.extension(),
            })
        );
    } else {
        println!(
            "{} Packed {} into {}",
            "✓".green().bold(),
            target.display(),
            file.display().to_string().bold()
        );
    }
    Ok(())
}

fn parse_format(value: &str) -> Result<ModelFormat> {
    match value
        .trim()
        .trim_start_matches('.')
        .to_ascii_lowercase()
        .as_str()
    {
        "rbxm" => Ok(ModelFormat::Rbxm),
        "rbxmx" => Ok(ModelFormat::Rbxmx),
        other => bail!("unknown model format '{other}' (expected rbxm or rbxmx)"),
    }
}

/// A folder that already holds a pack may hold nothing else.
///
/// `pack` cannot tell whether a stray `meta.yaml` is newer than the file, and
/// deleting it would lose that edit. Refusing keeps the decision with the user.
fn ensure_only_pack_entries(dir: &Path) -> Result<()> {
    let extras: Vec<String> = fs::read_dir(dir)?
        .flatten()
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            !name.starts_with('.') && !model_file::is_packed_file(&entry.path())
        })
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .collect();
    if !extras.is_empty() {
        bail!(
            "'{}' already holds a packed model, plus {}. A packed folder contains only pack.rbxm or pack.rbxmx; remove the extra entries (rovue check reports them) or unpack first.",
            dir.display(),
            extras.join(", ")
        );
    }
    Ok(())
}

fn relative_to(project_dir: &Path, target: &Path) -> String {
    let relative = target.strip_prefix(project_dir).unwrap_or(target);
    rovue_core::config::normalize_config_path(&relative.display().to_string())
}

fn folder_name(dir: &Path) -> String {
    dir.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| model_file::MODEL_STEM.to_string())
}

/// After packing, the folder must describe exactly one instance.
fn remove_unpacked_entries(dir: &Path, keep: &Path) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path == keep {
            continue;
        }
        if path.is_dir() {
            fs::remove_dir_all(&path)?;
        } else {
            fs::remove_file(&path)?;
        }
    }
    Ok(())
}

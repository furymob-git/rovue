use anyhow::{bail, Result};
use colored::Colorize;
use rovue_core::config::RovueConfig;
use rovue_core::diagnostics::resolve_project_dir;
use rovue_core::model_file::{self, PackedModel};
use rovue_core::model_import::InstanceWriter;
use std::fs;
use std::path::PathBuf;

/// `rovue unpack <instance>`: expand `pack.rbxm` back into a normal instance
/// directory (`meta.yaml`, `init.*`, child folders), then remove the file.
pub fn execute(path: PathBuf, json_mode: bool) -> Result<()> {
    let project_dir = resolve_project_dir(None)?;
    let _config = RovueConfig::load_from_dir(&project_dir)?;
    let target = if path.is_absolute() {
        path
    } else {
        project_dir.join(path)
    };

    let Some((file, format)) = model_file::find_in_dir(&target) else {
        bail!(
            "'{}' holds no pack.rbxm or pack.rbxmx to unpack",
            target.display()
        );
    };

    // `InstanceWriter` allocates a numbered sibling when a name is already on
    // disk, so stray content turns one instance into `Grip-1`/`Grip-2` instead
    // of the model being written where it belongs.
    let extras: Vec<String> = fs::read_dir(&target)?
        .flatten()
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            !name.starts_with('.') && !model_file::is_packed_file(&entry.path())
        })
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .collect();
    if !extras.is_empty() {
        bail!(
            "'{}' holds {} beside the pack file; a packed folder contains only pack.rbxm or pack.rbxmx. Remove them first (rovue check reports them).",
            target.display(),
            extras.join(", ")
        );
    }

    let competing = model_file::competing_files(&target);
    if competing.len() > 1 {
        bail!(
            "'{}' holds {}; keep one pack file, or the result depends on which is read first.",
            target.display(),
            competing
                .iter()
                .filter_map(|path| path.file_name())
                .map(|name| name.to_string_lossy().to_string())
                .collect::<Vec<_>>()
                .join(" and ")
        );
    }

    let packed = PackedModel::read(&target, file.clone(), format)?;

    let mut writer = InstanceWriter::new(&packed.dom, &project_dir);
    writer.plan_mount(packed.root_ref, &target);
    writer.plan_children(packed.root_ref, &target)?;
    let report = writer.commit()?;

    fs::remove_file(&file)?;

    if json_mode {
        println!(
            "{}",
            serde_json::json!({
                "status": "success",
                "instance": target.display().to_string(),
                "instances": report.instances,
                "scripts": report.scripts,
                "warnings": report.warnings,
            })
        );
    } else {
        println!(
            "{} Unpacked {} instance(s) from {}",
            "✓".green().bold(),
            report.instances,
            file.display().to_string().bold()
        );
        for warning in &report.warnings {
            println!(
                "  {} {}: {}",
                "▲".yellow().bold(),
                warning.path.display(),
                warning.reason
            );
        }
    }
    Ok(())
}

use anyhow::{bail, Result};
use colored::Colorize;
use rovue_core::builder::ProjectBuilder;
use rovue_core::config::RovueConfig;
use serde_json::json;
use std::path::{Path, PathBuf};

/// The model name Studio shows in the Plugins tab.
const PLUGIN_NAME: &str = "Rovue";
const PLUGIN_FILE: &str = "Rovue.rbxm";

pub fn install(
    source: Option<PathBuf>,
    plugins_dir: Option<PathBuf>,
    force: bool,
    json_mode: bool,
) -> Result<()> {
    let plugins_dir = plugins_dir.unwrap_or_else(default_plugins_dir);
    if !plugins_dir.is_dir() {
        std::fs::create_dir_all(&plugins_dir)?;
    }

    let target = plugins_dir.join(PLUGIN_FILE);
    if target.exists() && !force {
        bail!(
            "{} already exists; pass --force to replace it",
            target.display()
        );
    }

    let source = source.unwrap_or_else(default_plugin_source);
    let built = build_plugin(&source, &target)?;

    if json_mode {
        println!(
            "{}",
            json!({
                "status": "success",
                "source": source.display().to_string(),
                "output": built.display().to_string(),
                "pluginsDir": plugins_dir.display().to_string(),
            })
        );
    } else {
        println!(
            "{} Installed {} into {}",
            "✓".green().bold(),
            PLUGIN_NAME.bold(),
            plugins_dir.display().to_string().dimmed()
        );
        println!(
            "{} Reopen Studio (or reload the plugin) to pick up the new build.",
            "→".cyan().bold()
        );
    }

    Ok(())
}

pub fn uninstall(plugins_dir: Option<PathBuf>, json_mode: bool) -> Result<()> {
    let plugins_dir = plugins_dir.unwrap_or_else(default_plugins_dir);
    let target = plugins_dir.join(PLUGIN_FILE);

    if !target.exists() {
        if !json_mode {
            println!(
                "{} No plugin at {}",
                "→".cyan().bold(),
                target.display().to_string().dimmed()
            );
        }
        return Ok(());
    }

    std::fs::remove_file(&target)?;
    if json_mode {
        println!(
            "{}",
            json!({ "status": "success", "removed": target.display().to_string() })
        );
    } else {
        println!(
            "{} Removed {}",
            "✓".green().bold(),
            target.display().to_string().bold()
        );
    }
    Ok(())
}

pub fn print_path(plugins_dir: Option<PathBuf>, json_mode: bool) -> Result<()> {
    let plugins_dir = plugins_dir.unwrap_or_else(default_plugins_dir);
    if json_mode {
        println!(
            "{}",
            json!({
                "pluginsDir": plugins_dir.display().to_string(),
                "plugin": plugins_dir.join(PLUGIN_FILE).display().to_string(),
            })
        );
    } else {
        println!("{}", plugins_dir.display());
    }
    Ok(())
}

/// Build the plugin model, preferring the tree-aware builder when the source
/// directory sits inside a Rovue project.
fn build_plugin(source: &Path, output: &Path) -> Result<PathBuf> {
    if !source.is_dir() {
        bail!(
            "plugin source '{}' does not exist; pass --source <dir>",
            source.display()
        );
    }

    let (config, project_dir) = resolve_config(source);

    match config.as_ref().filter(|config| config.has_explicit_tree()) {
        Some(config) => ProjectBuilder::build_with_config(
            config,
            &project_dir,
            output,
            false,
            false,
            Some(PLUGIN_NAME),
        )?,
        None => {
            ProjectBuilder::build_with_root_name(source, output, false, false, Some(PLUGIN_NAME))?
        }
    }

    Ok(output.to_path_buf())
}

/// Same lookup `rovue build` uses: the project that owns the source directory.
fn resolve_config(path: &Path) -> (Option<RovueConfig>, PathBuf) {
    if let Ok(config) = RovueConfig::load_from_dir(Path::new(".")) {
        return (Some(config), PathBuf::from("."));
    }
    if let Ok(config) = RovueConfig::load_from_dir(path) {
        return (Some(config), path.to_path_buf());
    }
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        if let Ok(config) = RovueConfig::load_from_dir(parent) {
            return (Some(config), parent.to_path_buf());
        }
    }
    (None, PathBuf::from("."))
}

/// `plugin/` next to the working directory when it exists, so running
/// `rovue plugin install` inside the Rovue repository just works.
fn default_plugin_source() -> PathBuf {
    let local = PathBuf::from("plugin");
    if local.join("src").is_dir() {
        return local;
    }
    PathBuf::from("plugin/src")
}

/// Roblox Studio's local Plugins folder, per platform.
fn default_plugins_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(local_app_data).join("Roblox").join("Plugins");
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home)
                .join("Documents")
                .join("Roblox")
                .join("Plugins");
        }
    }

    // Linux has no official Studio build; this is where the Wine prefix and
    // community launchers put it.
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("roblox")
            .join("Plugins");
    }

    PathBuf::from("Plugins")
}

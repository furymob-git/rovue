use anyhow::{anyhow, Result};
use colored::Colorize;
use rovue_core::defaults::{self, DefaultRegistry};
use rovue_core::reflection::ReflectionEngine;
use serde_json::json;
use std::path::{Path, PathBuf};

/// Reports the capture Rovue is currently reading, or installs one.
///
/// The interesting number is not how many classes were captured but how many
/// properties still have no authoritative default: those are the ones every sync
/// has to carry, and the ones the plugin fills in the next time Studio runs.
pub fn execute(import: Option<PathBuf>, json_mode: bool) -> Result<()> {
    if let Some(source) = import {
        return install(&source, json_mode);
    }

    let mut classes = ReflectionEngine::get_creatable_classes()?;
    classes.sort();
    classes.dedup();

    let registry = defaults::active();
    let mut report = match registry {
        Some(registry) => defaults::coverage(registry, &classes),
        None => json!({
            "studioVersion": serde_json::Value::Null,
            "source": serde_json::Value::Null,
            "classes": 0,
            "properties": 0,
            "requestedClasses": classes.len(),
            "capturedClasses": 0,
        }),
    };
    report["path"] = defaults::active_path()
        .map(|path| json!(path.display().to_string()))
        .unwrap_or(serde_json::Value::Null);

    if json_mode {
        println!("{}", json!({ "defaults": report }));
        return Ok(());
    }

    if registry.is_none() {
        println!(
            "{} No capture yet: Rovue reads the reflection database and treats every property it \
             does not describe as unknown (never as a guessed value).",
            "·".yellow().bold()
        );
        println!(
            "  Roblox publishes no property default, so a real engine is the only source. \
             Rovue asks for one automatically: start `rovue serve`, open the Rovue plugin in \
             Studio once, and the capture is stored once for the whole machine in {}.",
            defaults::store_dir()
                .map(|directory| directory.display().to_string())
                .unwrap_or_else(|| "$ROVUE_DEFAULTS_DIR".to_string())
        );
        println!(
            "  From then on every run - including runs with Studio closed - uses real defaults \
             for the {} classes the database calls creatable.",
            classes.len()
        );
        println!(
            "  A capture can also be shared: `rovue defaults --import <file>` (or $ROVUE_DEFAULTS)."
        );
        return Ok(());
    }

    println!(
        "{} Capture: {}",
        "✓".green().bold(),
        report["source"].as_str().unwrap_or("unknown")
    );
    println!(
        "  Engine: {}",
        report["studioVersion"].as_str().unwrap_or("unknown")
    );
    println!(
        "  Location: {}",
        report["path"].as_str().unwrap_or("unknown")
    );
    println!("  Properties: {}", report["properties"].to_string().bold());
    let captured = report["capturedClasses"].as_u64().unwrap_or(0);
    let requested = report["requestedClasses"].as_u64().unwrap_or(0);
    println!(
        "  Classes: {} of {} the reflection database calls creatable ({})",
        captured,
        requested,
        if captured >= requested {
            "nothing left to capture"
        } else {
            "the rest stays unknown until the plugin reports it"
        }
    );
    Ok(())
}

fn install(source: &Path, json_mode: bool) -> Result<()> {
    if !source.is_file() {
        return Err(anyhow!("{} is not a file", source.display()));
    }

    let registry = DefaultRegistry::load(source)?;
    if registry.is_empty() {
        return Err(anyhow!(
            "{} contains no captured property; an empty capture is not a source of truth",
            source.display()
        ));
    }

    // Install into the machine store: the same engine answers the same way for
    // every project, so a capture is not a project artifact. One file, replaced
    // by the newest capture.
    let Some(target) = defaults::capture_path() else {
        return Err(anyhow!(
            "no cache directory is available to store the capture; set ROVUE_DEFAULTS to a file path"
        ));
    };
    registry.save(&target)?;

    if json_mode {
        println!(
            "{}",
            json!({
                "status": "success",
                "path": target.display().to_string(),
                "classes": registry.class_count(),
                "properties": registry.property_count(),
                "studioVersion": registry.studio_version(),
            })
        );
    } else {
        println!(
            "{} Captured {} propert{} on {} class{} written to {}",
            "✓".green().bold(),
            registry.property_count(),
            if registry.property_count() == 1 {
                "y"
            } else {
                "ies"
            },
            registry.class_count(),
            if registry.class_count() == 1 {
                ""
            } else {
                "es"
            },
            target.display().to_string().bold()
        );
        println!(
            "  Engine: {}",
            registry.studio_version().unwrap_or("unknown")
        );
    }

    Ok(())
}

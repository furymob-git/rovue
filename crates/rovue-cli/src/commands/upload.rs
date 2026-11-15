use anyhow::{bail, Context, Result};
use colored::Colorize;
use rovue_core::config::RovueConfig;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::Duration;

const OPEN_CLOUD_ENDPOINT: &str = "https://apis.roblox.com/universes/v1";
const API_KEY_ENV: &str = "ROVUE_API_KEY";

/// Upload a built place to Roblox with the Open Cloud API.
///
/// This is the step that made `rojo upload` worth having: the place file is
/// built locally and published without opening Studio.
pub fn execute(
    file: Option<PathBuf>,
    place_id: Option<u64>,
    api_key: Option<String>,
    json_mode: bool,
) -> Result<()> {
    let current_dir = std::env::current_dir()?;
    let (config, project_dir) = resolve_project(&current_dir);

    let place_id = place_id
        .or((config.place_id != 0).then_some(config.place_id))
        .context("no place id: pass --place <id> or set `place_id:` in rovue.yaml")?;

    let api_key = match resolve_api_key(api_key) {
        Some(key) => key,
        None => bail!(
            "no Open Cloud API key: pass --api-key, set {}, or write {}",
            API_KEY_ENV,
            credentials_path()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "~/.rovue/credentials.json".to_string())
        ),
    };

    let file = match file {
        Some(file) => resolve_path(&current_dir, &file),
        None => find_built_place(&project_dir, &config).context(
            "no place file: build one with `rovue build --target place` or pass --file <path>",
        )?,
    };

    if !file.is_file() {
        bail!("place file '{}' does not exist", file.display());
    }

    let contents =
        std::fs::read(&file).with_context(|| format!("could not read '{}'", file.display()))?;
    if contents.is_empty() {
        bail!("place file '{}' is empty", file.display());
    }

    let file_name = file
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "place.rbxl".to_string());

    if !json_mode {
        println!(
            "{} Uploading {} ({}) to place {}…",
            "↑".cyan().bold(),
            file.display().to_string().dimmed(),
            human_size(contents.len()),
            place_id.to_string().bold()
        );
    }

    let response = send(&api_key, place_id, &file_name, &contents)?;
    let version = response
        .get("versionNumber")
        .and_then(serde_json::Value::as_u64);

    if json_mode {
        println!(
            "{}",
            json!({
                "status": "success",
                "placeId": place_id,
                "file": file.display().to_string(),
                "bytes": contents.len(),
                "versionNumber": version,
            })
        );
    } else {
        match version {
            Some(version) => println!(
                "{} Uploaded place {} as version {}",
                "✓".green().bold(),
                place_id.to_string().bold(),
                version.to_string().bold()
            ),
            None => println!(
                "{} Uploaded place {}",
                "✓".green().bold(),
                place_id.to_string().bold()
            ),
        }
    }

    Ok(())
}

fn send(
    api_key: &str,
    place_id: u64,
    file_name: &str,
    contents: &[u8],
) -> Result<serde_json::Value> {
    let boundary = format!("rovue-{}", uuid::Uuid::new_v4());
    let mut body = Vec::with_capacity(contents.len() + 512);

    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        format!("Content-Disposition: form-data; name=\"file\"; filename=\"{file_name}\"\r\n")
            .as_bytes(),
    );
    body.extend_from_slice(b"Content-Type: application/octet-stream\r\n\r\n");
    body.extend_from_slice(contents);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    let url = format!("{OPEN_CLOUD_ENDPOINT}/places/{place_id}/versions");
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(180))
        .build();

    let result = agent
        .request("PATCH", &url)
        .set("x-api-key", api_key)
        .set(
            "Content-Type",
            &format!("multipart/form-data; boundary={boundary}"),
        )
        .send_bytes(&body);

    match result {
        Ok(response) => {
            let text = response.into_string().unwrap_or_default();
            Ok(serde_json::from_str(&text).unwrap_or(serde_json::Value::Null))
        }
        Err(ureq::Error::Status(code, response)) => {
            let status = response.status_text().to_string();
            let body = response.into_string().unwrap_or_default();
            let hint = match code {
                401 | 403 => "the API key is invalid or lacks the place:write scope",
                404 => "the place does not exist or the key cannot see it",
                413 => "the place file exceeds Roblox's upload limit",
                429 => "rate limited; retry in a moment",
                _ => "unexpected response from Open Cloud",
            };
            bail!(
                "upload failed with HTTP {} {} ({}): {}",
                code,
                status,
                hint,
                body.trim()
            )
        }
        Err(error) => Err(anyhow::anyhow!("upload failed: {error}")),
    }
}

fn resolve_api_key(explicit: Option<String>) -> Option<String> {
    if let Some(key) = explicit.filter(|key| !key.trim().is_empty()) {
        return Some(key);
    }
    if let Ok(key) = std::env::var(API_KEY_ENV) {
        if !key.trim().is_empty() {
            return Some(key);
        }
    }
    let path = credentials_path()?;
    let contents = std::fs::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&contents).ok()?;
    value
        .get("apiKey")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
}

fn credentials_path() -> Option<PathBuf> {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)?;
    Some(home.join(".rovue").join("credentials.json"))
}

fn resolve_project(current_dir: &Path) -> (RovueConfig, PathBuf) {
    if let Ok(dir) = rovue_core::diagnostics::resolve_project_dir(None) {
        if let Ok(config) = RovueConfig::load_from_dir(&dir) {
            return (config, dir);
        }
    }
    (
        RovueConfig::default_project(None),
        current_dir.to_path_buf(),
    )
}

/// Look for the place a `rovue build` would have produced for this project.
fn find_built_place(project_dir: &Path, config: &RovueConfig) -> Option<PathBuf> {
    let name = config.project_name(project_dir);
    [
        project_dir.join("build").join(format!("{name}.rbxl")),
        project_dir.join(format!("{name}.rbxl")),
    ]
    .into_iter()
    .find(|path| path.is_file())
}

fn resolve_path(current_dir: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        current_dir.join(path)
    }
}

fn human_size(bytes: usize) -> String {
    const UNITS: [&str; 4] = ["B", "KiB", "MiB", "GiB"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit + 1 < UNITS.len() {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{size:.1} {}", UNITS[unit])
    }
}

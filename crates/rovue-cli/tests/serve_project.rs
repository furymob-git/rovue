use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use tempfile::TempDir;

/// macOS resolves `/var/...` to `/private/var/...`: the temp directory keeps
/// its short spelling while the CLI reports the canonical one, so a raw string
/// comparison fails only on that platform.
fn canonical(path: &Path) -> PathBuf {
    let mut existing = path.to_path_buf();
    let mut suffix: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if let Ok(resolved) = std::fs::canonicalize(&existing) {
            let mut result = resolved;
            for part in suffix.iter().rev() {
                result.push(part);
            }
            return result;
        }
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                suffix.push(name.to_os_string());
                existing = parent.to_path_buf();
            }
            _ => return path.to_path_buf(),
        }
    }
}

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_rovue")
}

fn read_first_json_line(child: &mut std::process::Child) -> Value {
    let stdout = child.stdout.take().expect("stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    reader.read_line(&mut line).expect("read line");
    serde_json::from_str(&line).expect("valid json")
}

#[test]
fn project_flag_resolves_watch_dir_to_project_root() {
    let tmp = TempDir::new().unwrap();
    let project = tmp.path().join("plugin");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("rovue.yaml"), "root: src/custom\n").unwrap();

    let mut child = Command::new(bin())
        .current_dir(tmp.path())
        .args(["--json", "serve", "--project", "plugin"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let v = read_first_json_line(&mut child);
    assert_eq!(v["configFound"], true);
    assert_eq!(
        canonical(Path::new(v["watchDir"].as_str().unwrap())),
        canonical(&project.join("src/custom"))
    );

    let _ = child.kill();
    let _ = child.wait();
}

#[test]
fn project_flag_missing_file_fails_naming_dir() {
    let tmp = TempDir::new().unwrap();
    let project = tmp.path().join("nope");
    std::fs::create_dir_all(&project).unwrap();

    let output = Command::new(bin())
        .current_dir(tmp.path())
        .args(["serve", "--project", "nope"])
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("nope"),
        "stderr should name directory: {stderr}"
    );
}

#[test]
fn default_fallback_watch_dir_is_src() {
    let tmp = TempDir::new().unwrap();

    let mut child = Command::new(bin())
        .current_dir(tmp.path())
        .args(["--json", "serve"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let v = read_first_json_line(&mut child);
    assert_eq!(v["configFound"], false);
    assert_eq!(
        canonical(Path::new(v["watchDir"].as_str().unwrap())),
        canonical(&tmp.path().join("src"))
    );

    let _ = child.kill();
    let _ = child.wait();
}

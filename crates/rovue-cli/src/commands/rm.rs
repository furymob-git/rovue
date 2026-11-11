use anyhow::Result;
use colored::Colorize;
use rovue_core::naming::normalize_siblings;
use serde_json::json;
use std::fs;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};

/// Pure safety classifier used by [`execute`] and by unit tests.
///
/// `target` is refused when it is the discovered project root or any ancestor
/// of that root. The caller supplies `project_root` so the rule can be tested
/// without touching the process environment.
pub fn is_dangerous_target(target: &Path, project_root: Option<&Path>) -> bool {
    let Some(root) = project_root else {
        return false;
    };
    let target = target.to_path_buf();
    let root = root.to_path_buf();
    if target == root {
        return true;
    }
    // target is an ancestor of the project root
    root.starts_with(&target) && target != root
}

/// Find the project root (nearest ancestor of the current directory containing
/// `rovue.yaml`, including the current directory itself).
fn discover_project_root() -> Option<PathBuf> {
    let cwd = std::env::current_dir().ok()?;
    let abs = std::fs::canonicalize(&cwd).unwrap_or(cwd);
    let mut current: Option<&Path> = Some(&abs);
    while let Some(directory) = current {
        if directory.join("rovue.yaml").exists() {
            return Some(directory.to_path_buf());
        }
        current = directory.parent();
    }
    None
}

pub fn execute(path: PathBuf, force: bool, dry_run: bool, json_mode: bool) -> Result<()> {
    if !path.exists() {
        return Err(anyhow::anyhow!("Target path does not exist"));
    }

    let target = path.canonicalize().unwrap_or_else(|_| path.clone());

    // Safety: never delete the project root or any of its ancestors.
    if is_dangerous_target(&target, discover_project_root().as_deref()) {
        return Err(anyhow::anyhow!(
            "Refusing to delete dangerous target: {}",
            target.display()
        ));
    }

    if dry_run {
        if json_mode {
            println!(
                "{}",
                json!({ "status": "dry_run", "wouldRemove": path.display().to_string() })
            );
        } else {
            println!(
                "{} [Dry Run] Would remove {}",
                // keep marker
                "~".yellow().bold(),
                path.display()
            );
        }
        return Ok(());
    }

    if !force {
        if io::stdin().is_terminal() {
            print!("Delete {}? [y/N] ", path.display());
            let _ = io::stdout().flush();
            let mut answer = String::new();
            io::stdin().read_line(&mut answer)?;
            let normalized = answer.trim().to_ascii_lowercase();
            if normalized != "y" && normalized != "yes" {
                return Err(anyhow::anyhow!("Deletion aborted"));
            }
        } else {
            return Err(anyhow::anyhow!(
                "Refusing to delete without --force in non-interactive mode; pass --force"
            ));
        }
    }

    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(Path::to_path_buf);

    if path.is_dir() {
        fs::remove_dir_all(&path)?;
    } else {
        fs::remove_file(&path)?;
    }

    // Removing one of two `Foo` siblings leaves the other alone: its number and
    // `Name` override disappear, so it becomes `Foo` again.
    if let Some(parent) = parent {
        normalize_siblings(&parent)?;
    }

    if json_mode {
        println!(
            "{}",
            json!({ "status": "success", "removed": path.display().to_string() })
        );
    } else {
        println!(
            "{} Removed instance at {}",
            "+".green().bold(),
            path.display()
        );
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn dangerous_refuses_project_root() {
        let root = Path::new("/tmp/project");
        assert!(is_dangerous_target(root, Some(root)));
    }

    #[test]
    fn dangerous_refuses_ancestor() {
        let root = Path::new("/tmp/project");
        assert!(is_dangerous_target(Path::new("/tmp"), Some(root)));
        assert!(is_dangerous_target(Path::new("/"), Some(root)));
    }

    #[test]
    fn safe_allows_descendant_or_unrelated() {
        let root = Path::new("/tmp/project");
        assert!(!is_dangerous_target(
            Path::new("/tmp/project/src"),
            Some(root)
        ));
        assert!(!is_dangerous_target(Path::new("/other"), Some(root)));
        assert!(!is_dangerous_target(root, None));
    }
}

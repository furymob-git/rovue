use anyhow::{bail, Result};
use colored::Colorize;
use rovue_core::builder::ProjectBuilder;
use rovue_core::config::RovueConfig;
use serde_json::json;
use std::path::{Path, PathBuf};

fn clean_project_name(candidate: Option<&str>, project_dir: &Path) -> String {
    let trimmed = candidate
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "." && *s != "..");

    if let Some(name) = trimmed {
        let path_candidate = Path::new(name);
        if let Some(file_name) = path_candidate
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty() && *s != "." && *s != "..")
        {
            return file_name.to_string();
        }
        return name.to_string();
    }

    let current_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let resolved_dir =
        std::fs::canonicalize(project_dir).unwrap_or_else(|_| current_dir.join(project_dir));

    resolved_dir
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty() && *s != "." && *s != "..")
        .map(|s| s.to_string())
        .unwrap_or_else(|| "Project".to_string())
}

fn model_root_name(config: Option<&RovueConfig>, project_dir: &Path) -> Option<String> {
    let config = config?;

    let rules = config.effective_tree_rules();
    if rules.len() == 1 {
        let rule = &rules[0];
        if let Some(name) = rule
            .name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty() && *name != "." && *name != "..")
        {
            return Some(clean_project_name(Some(name), project_dir));
        }

        if let Some(name) = rule.target.trim().rsplit(['.', '/']).find(|part| {
            !part.is_empty() && !part.eq_ignore_ascii_case("game") && *part != "." && *part != ".."
        }) {
            return Some(name.to_string());
        }
    }

    if rules.len() > 1 {
        return Some(clean_project_name(config.name.as_deref(), project_dir));
    }

    if rules.len() == 1 {
        return Some(clean_project_name(config.name.as_deref(), project_dir));
    }

    Some(clean_project_name(None, project_dir))
}

/// Resolve the project config for a build, and the directory it lives in.
///
/// The source folder usually lives inside the project, so the project file is
/// one directory above it: a build of `plugin/src` has to see `plugin/rovue.yaml`,
/// or the model is named after the folder instead of after the project.
///
/// A named path outranks the working directory, so `rovue build other-project`
/// from inside this one builds the project that was asked for rather than the
/// one the shell happens to be in.
fn resolve_config(path: &Path) -> (Option<RovueConfig>, PathBuf) {
    if let Ok(cfg) = RovueConfig::load_from_dir(path) {
        return (Some(cfg), path.to_path_buf());
    }
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        if let Ok(cfg) = RovueConfig::load_from_dir(parent) {
            return (Some(cfg), parent.to_path_buf());
        }
    }
    if let Ok(cfg) = RovueConfig::load_from_dir(Path::new(".")) {
        return (Some(cfg), PathBuf::from("."));
    }
    (None, PathBuf::from("."))
}

/// Work out what the positional `[FILE]` argument means.
///
/// `rovue build <dir>` is the natural way to build a project that is not the
/// working directory, so an existing directory is the source. Anything else
/// keeps the historical meaning: the output file.
pub fn resolve_build_args(
    file: Option<PathBuf>,
    output: Option<PathBuf>,
    path: Option<PathBuf>,
) -> (Option<PathBuf>, PathBuf) {
    let mut output = output;
    let mut input = path;
    match file {
        Some(candidate) if input.is_none() && candidate.is_dir() => input = Some(candidate),
        Some(candidate) => output = output.or(Some(candidate)),
        None => {}
    }
    (output, input.unwrap_or_else(|| PathBuf::from("src")))
}

pub fn execute(
    output: Option<PathBuf>,
    path: PathBuf,
    target: Option<String>,
    use_xml: bool,
    watch: bool,
    json_mode: bool,
) -> Result<()> {
    if !watch {
        return build_once(output, path, target, use_xml, json_mode);
    }

    // --watch: initial build, then rebuild on every change under `path`.
    if let Err(err) = build_once(
        output.clone(),
        path.clone(),
        target.clone(),
        use_xml,
        json_mode,
    ) {
        eprintln!("{} {}", "✖".red().bold(), err);
    }

    use notify::{Config, Event, RecommendedWatcher, RecursiveMode, Watcher};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    let (tx, rx) = mpsc::channel::<notify::Result<Event>>();
    let mut watcher: RecommendedWatcher = RecommendedWatcher::new(
        move |res| {
            let _ = tx.send(res);
        },
        Config::default(),
    )?;

    watcher.watch(&path, RecursiveMode::Recursive)?;
    println!(
        "{} Watching {} for changes (Ctrl-C to stop)",
        "i".dimmed(),
        path.display()
    );

    loop {
        // Wait for the first event of a burst.
        match rx.recv() {
            Ok(Ok(_)) => {}
            Ok(Err(err)) => {
                eprintln!("{} watch error: {}", "✖".red().bold(), err);
                continue;
            }
            Err(_) => break,
        }

        // Burst debounce: collapse events within ~300ms.
        let deadline = Instant::now() + Duration::from_millis(300);
        while Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(remaining) {
                Ok(Ok(_)) => {}
                Ok(Err(err)) => eprintln!("{} watch error: {}", "✖".red().bold(), err),
                Err(_) => break,
            }
        }

        println!("{} Change detected, rebuilding...", "i".dimmed());
        if let Err(err) = build_once(
            output.clone(),
            path.clone(),
            target.clone(),
            use_xml,
            json_mode,
        ) {
            eprintln!("{} {}", "✖".red().bold(), err);
            eprintln!("{}", "Keeping watch active.".dimmed());
        } else {
            println!("{}", "Rebuild complete.".green().bold());
        }
    }

    Ok(())
}

pub fn build_once(
    output: Option<PathBuf>,
    path: PathBuf,
    target: Option<String>,
    use_xml: bool,
    json_mode: bool,
) -> Result<()> {
    let mut explicit_target_kind: Option<String> = None;

    if let Some(ref t_str) = target {
        let lower = t_str.to_lowercase();
        if lower == "model" || lower == "place" {
            explicit_target_kind = Some(lower);
        } else if lower.ends_with(".rbxm") || lower.ends_with(".rbxmx") {
            explicit_target_kind = Some("model".to_string());
        } else if lower.ends_with(".rbxl") || lower.ends_with(".rbxlx") {
            explicit_target_kind = Some("place".to_string());
        } else {
            bail!(
                "Invalid target '{}'. Valid targets are 'place' or 'model'",
                t_str
            );
        }
    }

    let (config_opt, project_dir) = resolve_config(&path);

    let mut inferred_kind: Option<&str> = None;
    let mut project_name: Option<String> = None;

    if let Some(ref cfg) = config_opt {
        project_name = Some(clean_project_name(cfg.name.as_deref(), &project_dir));
        for rule in cfg.effective_tree_rules() {
            let t = rule.target.trim();
            if t.starts_with("game.Workspace")
                || t.starts_with("game.ReplicatedStorage")
                || t.starts_with("Workspace.")
                || t.starts_with("ReplicatedStorage.")
            {
                inferred_kind = Some("model");
                if project_name.is_none() {
                    let parts: Vec<&str> = t.split('.').collect();
                    if let Some(&last_part) = parts.last() {
                        if !last_part.is_empty() && last_part != "." && last_part != ".." {
                            project_name = Some(last_part.to_string());
                        }
                    }
                }
                break;
            }
        }
    }

    let is_place = if let Some(ref k) = explicit_target_kind {
        k != "model"
    } else if let Some(ref out) = output {
        let ext = out.extension().and_then(|s| s.to_str()).unwrap_or("");
        !ext.eq_ignore_ascii_case("rbxm") && !ext.eq_ignore_ascii_case("rbxmx")
    } else if let Some(k) = inferred_kind {
        k != "model"
    } else {
        true
    };

    let default_name = project_name.unwrap_or_else(|| clean_project_name(None, &project_dir));

    let format_xml = use_xml
        || output
            .as_ref()
            .and_then(|p| p.extension())
            .is_some_and(|e| e.eq_ignore_ascii_case("rbxlx") || e.eq_ignore_ascii_case("rbxmx"));

    let ext = if format_xml {
        if is_place {
            "rbxlx"
        } else {
            "rbxmx"
        }
    } else {
        if is_place {
            "rbxl"
        } else {
            "rbxm"
        }
    };

    let output_file = output.unwrap_or_else(|| PathBuf::from(format!("{}.{}", default_name, ext)));
    let root_name = if is_place {
        None
    } else {
        model_root_name(config_opt.as_ref(), &path)
    };

    // A project that spells out `tree:` expects its rules to decide where
    // instances land, exactly like `rovue serve`. Projects without rules keep
    // the pre-v1 directory convention.
    match config_opt
        .as_ref()
        .filter(|config| config.has_explicit_tree())
    {
        Some(config) => ProjectBuilder::build_with_config(
            config,
            &project_dir,
            &output_file,
            is_place,
            format_xml,
            root_name.as_deref(),
        )?,
        None => ProjectBuilder::build_with_root_name(
            &path,
            &output_file,
            is_place,
            format_xml,
            root_name.as_deref(),
        )?,
    }

    let format_str = if format_xml { "XML" } else { "Binary" };

    if json_mode {
        println!(
            "{}",
            json!({
                "status": "success",
                "output": output_file.display().to_string(),
                "target": if is_place { "place" } else { "model" },
                "format": format_str
            })
        );
    } else {
        println!(
            "{} Successfully built {} ({} {}) from {}",
            "✓".green().bold(),
            output_file.display().to_string().bold(),
            if is_place { "Place" } else { "Model" },
            format!("[{}]", format_str).dimmed(),
            path.display()
        );
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rovue_core::config::TreeRule;

    #[test]
    fn model_root_uses_single_sync_display_name() {
        let mut config = RovueConfig::default_project(Some("Project"));
        config.tree = Some(vec![TreeRule {
            name: Some("Shared".to_string()),
            ..TreeRule::mapped("src", "game.ReplicatedStorage.Shared")
        }]);

        assert_eq!(
            model_root_name(Some(&config), Path::new("src")),
            Some("Shared".to_string())
        );
    }

    #[test]
    fn model_root_uses_project_name_for_multiple_syncs() {
        let mut config = RovueConfig::default_project(Some("MyGame"));
        config.tree = Some(vec![
            TreeRule {
                name: Some("Shared".to_string()),
                ..TreeRule::mapped("src/Shared", "game.ReplicatedStorage.Shared")
            },
            TreeRule {
                name: Some("Server".to_string()),
                ..TreeRule::mapped("src/Server", "game.ServerScriptService")
            },
        ]);

        assert_eq!(
            model_root_name(Some(&config), Path::new("src")),
            Some("MyGame".to_string())
        );
    }

    #[test]
    fn model_root_derives_single_sync_target_when_display_name_is_missing() {
        let mut config = RovueConfig::default_project(Some("Project"));
        config.tree = Some(vec![TreeRule::mapped(
            "src",
            "game.ReplicatedStorage.Shared",
        )]);

        assert_eq!(
            model_root_name(Some(&config), Path::new("src")),
            Some("Shared".to_string())
        );
    }

    #[test]
    fn test_clean_project_name_never_produces_dots() {
        let temp = std::env::temp_dir().join(format!("rovue-build-test-{}", std::process::id()));
        let game_dir = temp.join("awesome-game");
        let _ = std::fs::create_dir_all(&game_dir);

        // name: "." should resolve to the folder name "awesome-game", not "."
        assert_eq!(clean_project_name(Some("."), &game_dir), "awesome-game");

        // name: "./awesome-game/" should resolve to "awesome-game"
        assert_eq!(
            clean_project_name(Some("./awesome-game/"), &game_dir),
            "awesome-game"
        );

        // name: None should resolve to "awesome-game"
        assert_eq!(clean_project_name(None, &game_dir), "awesome-game");

        let _ = std::fs::remove_dir_all(&temp);
    }

    #[test]
    fn resolve_config_finds_config_in_parent_of_source_folder() {
        let temp = tempfile::tempdir().expect("temp dir");
        let src = temp.path().join("src");
        std::fs::create_dir_all(&src).expect("src dir");

        let yaml =
            "name: Parent\nroot: src\ntree:\n  - src: src\n    target: game.Workspace.Rovue\n";
        std::fs::write(temp.path().join("rovue.yaml"), yaml).expect("config written");

        let (config_opt, dir) = resolve_config(&src);
        assert!(config_opt.is_some(), "expected config from parent");
        assert_eq!(
            dir,
            temp.path().to_path_buf(),
            "returned dir should be parent"
        );
        let _ = temp.close();
    }

    #[test]
    fn resolve_config_prefers_config_in_source_folder_over_parent() {
        let temp = tempfile::tempdir().expect("temp dir");
        let src = temp.path().join("src");
        std::fs::create_dir_all(&src).expect("src dir");

        let parent_yaml =
            "name: Parent\nroot: src\ntree:\n  - src: src\n    target: game.Workspace.Parent\n";
        let src_yaml =
            "name: Child\nroot: src\ntree:\n  - src: src\n    target: game.Workspace.Child\n";
        std::fs::write(temp.path().join("rovue.yaml"), parent_yaml).expect("parent config");
        std::fs::write(src.join("rovue.yaml"), src_yaml).expect("src config");

        let (config_opt, dir) = resolve_config(&src);
        assert!(config_opt.is_some(), "expected config");
        assert_eq!(dir, src, "returned dir should be source folder");
        assert_eq!(config_opt.unwrap().name.as_deref(), Some("Child"));
        let _ = temp.close();
    }

    #[test]
    fn resolve_config_returns_none_when_no_config_anywhere() {
        let temp = tempfile::tempdir().expect("temp dir");
        let src = temp.path().join("src");
        std::fs::create_dir_all(&src).expect("src dir");

        let (config_opt, _) = resolve_config(&src);
        assert!(config_opt.is_none(), "expected no config");
        let _ = temp.close();
    }

    #[test]
    fn an_explicit_project_directory_builds_the_project_not_a_folder_named_src() {
        let temp = tempfile::tempdir().expect("temp dir");
        let project = temp.path().join("MyPlugin");
        let src = project.join("src");
        std::fs::create_dir_all(src.join("Thing")).expect("src dir");
        std::fs::create_dir_all(src.join("Other")).expect("src dir");
        std::fs::write(
            project.join("rovue.yaml"),
            "name: MyPlugin\nroot: src\ntree:\n  - src: src\n    target: game.Workspace.MyPlugin\n",
        )
        .expect("config written");
        std::fs::write(src.join("Thing").join("meta.yaml"), "ClassName: Folder\n")
            .expect("instance written");
        std::fs::write(src.join("Other").join("meta.yaml"), "ClassName: Folder\n")
            .expect("instance written");

        let out = temp.path().join("MyPlugin.rbxm");
        build_once(
            Some(out.clone()),
            project.clone(),
            Some("model".to_string()),
            false,
            true,
        )
        .expect("build");

        let dom = rovue_core::model_file::read_dom(&out).expect("read the model back");
        let names: Vec<String> = dom.descendants().map(|inst| inst.name.clone()).collect();
        assert!(
            names.iter().any(|name| name == "MyPlugin"),
            "the project should be the root: {names:?}"
        );
        assert!(
            !names.iter().any(|name| name == "src"),
            "the source folder name leaked into the model: {names:?}"
        );
        let _ = temp.close();
    }

    #[test]
    fn a_directory_positional_is_the_source_and_a_file_is_the_output() {
        let temp = tempfile::tempdir().expect("temp dir");
        let directory = temp.path().join("plugin");
        std::fs::create_dir_all(&directory).expect("plugin dir");

        let (output, input) = resolve_build_args(Some(directory.clone()), None, None);
        assert_eq!(input, directory, "an existing directory is the source");
        assert_eq!(output, None, "and leaves the output name to the project");

        let file = temp.path().join("out.rbxm");
        std::fs::write(&file, []).expect("output file");
        let (output, input) = resolve_build_args(Some(file.clone()), None, None);
        assert_eq!(input, PathBuf::from("src"), "a file is still the output");
        assert_eq!(output, Some(file));

        // An explicit -o always wins, and -p always names the source.
        let (output, input) = resolve_build_args(
            Some(directory.clone()),
            Some(PathBuf::from("named.rbxm")),
            None,
        );
        assert_eq!(
            output,
            Some(PathBuf::from("named.rbxm")),
            "-o names the output"
        );
        assert_eq!(input, directory, "the directory is still the source");

        let (output, input) = resolve_build_args(
            Some(PathBuf::from("out.rbxm")),
            None,
            Some(directory.clone()),
        );
        assert_eq!(input, directory, "-p is the source");
        assert_eq!(output, Some(PathBuf::from("out.rbxm")));
        let _ = temp.close();
    }
}

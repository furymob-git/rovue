use crate::config::{normalize_roblox_path, RovueConfig, TreeRule};
use crate::model_import::{read_dom, InstanceWriter, ModelImportWarning};
use crate::{Result, RovueError};
use rbx_dom_weak::{types::Ref, WeakDom};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct SyncbackOptions {
    /// The place file to read: `.rbxl` or `.rbxlx`.
    pub source: PathBuf,
    /// Directory holding `rovue.yaml`.
    pub project_dir: PathBuf,
    /// Replace what is already on disk. Without it, `syncback` refuses to touch
    /// a non-empty target directory.
    pub force: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SyncbackRuleReport {
    pub target: String,
    /// Project-relative directory the rule wrote to.
    pub path: String,
    pub instances: usize,
    pub scripts: usize,
    /// Set when the place has nothing at `target`; the rule was left alone.
    pub skipped: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SyncbackReport {
    pub status: String,
    pub source: PathBuf,
    pub project: PathBuf,
    pub force: bool,
    pub rules: Vec<SyncbackRuleReport>,
    pub instances: usize,
    pub scripts: usize,
    pub warnings: Vec<ModelImportWarning>,
}

/// Write a `.rbxl`/`.rbxlx` place into the project's `tree:` layout.
///
/// This is the inverse of `rovue serve` and the Rovue equivalent of
/// `rojo syncback`: take a place that exists (built by Studio, or by
/// `rovue build`, or pulled from another machine) and turn it back into
/// `meta.yaml` + `init.luau` directories.
///
/// It is destructive by nature, so it refuses to overwrite anything unless
/// `force` is set. Without `force` the check happens *before* a single file is
/// written, so a failed guard leaves the project untouched.
pub fn syncback(options: &SyncbackOptions) -> Result<SyncbackReport> {
    let project_dir = canonical_dir(&options.project_dir)?;
    let source = canonical_place(&options.source)?;
    let config = RovueConfig::load_from_dir(&project_dir)?;

    let dom = read_dom(&source)?;
    if !dom.root().class.eq_ignore_ascii_case("DataModel") {
        return Err(RovueError::Generic(format!(
            "'{}' is a {} file, not a place; use `rovue import model` for models",
            source.display(),
            dom.root().class
        )));
    }

    let rules: Vec<TreeRule> = config
        .effective_tree_rules()
        .into_iter()
        .filter(|rule| !rule.ignore.is_excluded())
        .collect();

    let targets: Vec<PathBuf> = rules
        .iter()
        .map(|rule| rule_directory(&project_dir, rule))
        .collect::<Result<_>>()?;

    // The guard runs first: a refusal must not have deleted anything yet.
    if !options.force {
        let occupied: Vec<&PathBuf> = targets.iter().filter(|dir| has_entries(dir)).collect();
        if !occupied.is_empty() {
            let list = occupied
                .iter()
                .map(|dir| format!("  {}", dir.display()))
                .collect::<Vec<_>>()
                .join("\n");
            return Err(RovueError::Generic(format!(
                "syncback would overwrite existing project files:\n{list}\n\
                 Re-run with --force to replace them"
            )));
        }
    } else {
        for dir in &targets {
            if has_entries(dir) {
                fs::remove_dir_all(dir)?;
            }
        }
    }

    let mut report = SyncbackReport {
        status: "success".to_string(),
        source,
        project: project_dir.clone(),
        force: options.force,
        rules: Vec::new(),
        instances: 0,
        scripts: 0,
        warnings: Vec::new(),
    };

    for (rule, dir) in rules.iter().zip(targets.iter()) {
        let mut writer = InstanceWriter::new(&dom, &project_dir);
        let segments = target_segments(&rule.target);

        let missing = if segments.is_empty() {
            // `target: game` mirrors the DataModel: every service becomes a
            // child directory of the rule's source.
            writer.plan_children(dom.root_ref(), dir)?;
            None
        } else {
            match find_target(&dom, &segments) {
                Some(referent) => {
                    writer.plan_mount(referent, dir);
                    writer.plan_children(referent, dir)?;
                    None
                }
                None => Some(format!("'{}' is not in the place", rule.target)),
            }
        };

        if missing.is_none() {
            fs::create_dir_all(dir)?;
        }
        let written = writer.commit()?;

        report.instances += written.instances;
        report.scripts += written.scripts;
        report.warnings.extend(written.warnings);
        report.rules.push(SyncbackRuleReport {
            target: rule.target.clone(),
            path: relative_path_string(dir, &project_dir),
            instances: written.instances,
            scripts: written.scripts,
            skipped: missing,
        });
    }

    Ok(report)
}

fn target_segments(target: &str) -> Vec<String> {
    let normalized = normalize_roblox_path(target);
    if normalized.is_empty()
        || normalized.eq_ignore_ascii_case("game")
        || normalized.eq_ignore_ascii_case("DataModel")
    {
        return Vec::new();
    }
    normalized
        .split('/')
        .filter(|segment| !segment.is_empty())
        .map(str::to_string)
        .collect()
}

/// Walk `segments` from the DataModel root.
///
/// Names are matched case-insensitively, like the filesystem the project lives
/// on: `game.workspace` in a hand-written config still finds `Workspace`.
fn find_target(dom: &WeakDom, segments: &[String]) -> Option<Ref> {
    let mut current = dom.root_ref();
    for segment in segments {
        let instance = dom.get_by_ref(current)?;
        current = *instance.children().iter().find(|&&child| {
            dom.get_by_ref(child)
                .is_some_and(|child| child.name.eq_ignore_ascii_case(segment))
        })?;
    }
    Some(current)
}

fn rule_directory(project_dir: &Path, rule: &TreeRule) -> Result<PathBuf> {
    let dir = if rule.src.is_absolute() {
        rule.src.clone()
    } else {
        project_dir.join(&rule.src)
    };

    // `--force` deletes this directory, so a rule that resolves to the project
    // itself (or above it) must never reach the deletion path.
    if project_dir.starts_with(&dir) {
        return Err(RovueError::Generic(format!(
            "tree rule '{}' -> '{}' maps the project directory itself; refusing to sync into it",
            rule.src.display(),
            rule.target
        )));
    }
    Ok(dir)
}

fn has_entries(dir: &Path) -> bool {
    fs::read_dir(dir)
        .map(|mut entries| entries.next().is_some())
        .unwrap_or(false)
}

fn canonical_dir(path: &Path) -> Result<PathBuf> {
    let canonical = fs::canonicalize(path).map_err(|error| {
        RovueError::Generic(format!("Cannot read project '{}': {error}", path.display()))
    })?;
    if !canonical.is_dir() {
        return Err(RovueError::Generic(format!(
            "Project path '{}' is not a directory",
            canonical.display()
        )));
    }
    Ok(canonical)
}

fn canonical_place(path: &Path) -> Result<PathBuf> {
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if extension != "rbxl" && extension != "rbxlx" {
        return Err(RovueError::Generic(format!(
            "'{}' is not a place file; expected .rbxl or .rbxlx",
            path.display()
        )));
    }

    let canonical = fs::canonicalize(path).map_err(|error| {
        RovueError::Generic(format!("Cannot read place '{}': {error}", path.display()))
    })?;
    if !canonical.is_file() {
        return Err(RovueError::Generic(format!(
            "Place path '{}' is not a file",
            canonical.display()
        )));
    }
    Ok(canonical)
}

fn relative_path_string(path: &Path, base_dir: &Path) -> String {
    let relative: PathBuf = path
        .strip_prefix(base_dir)
        .map(Path::to_path_buf)
        .unwrap_or_else(|_| path.to_path_buf());
    relative
        .components()
        .map(|component| component.as_os_str().to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbx_dom_weak::{InstanceBuilder, WeakDom};
    use std::fs;
    use tempfile::tempdir;

    fn place_with_storage(file: &Path) {
        let mut dom = WeakDom::new(InstanceBuilder::new("DataModel"));
        let storage = dom.insert(
            dom.root_ref(),
            InstanceBuilder::new("ReplicatedStorage").with_name("ReplicatedStorage"),
        );
        dom.insert(storage, InstanceBuilder::new("Folder").with_name("Shared"));
        let script = dom.insert(
            storage,
            InstanceBuilder::new("ModuleScript").with_name("Util"),
        );
        dom.get_by_ref_mut(script)
            .expect("script")
            .properties
            .insert(
                "Source".into(),
                rbx_dom_weak::types::Variant::String("return {}\n".to_string()),
            );

        let mut bytes = Vec::new();
        let roots = dom.root().children().to_vec();
        rbx_binary::to_writer(&mut bytes, &dom, &roots).expect("place encodes");
        fs::write(file, bytes).expect("place writes");
    }

    fn project(config: &str) -> (tempfile::TempDir, PathBuf) {
        let temp = tempdir().unwrap();
        fs::write(temp.path().join("rovue.yaml"), config).unwrap();
        let dir = temp.path().to_path_buf();
        (temp, dir)
    }

    #[test]
    fn a_tree_rule_scans_the_matching_subtree_into_its_source() {
        let (temp, project_dir) =
            project("name: Demo\ntree:\n  - src: src\n    target: game.ReplicatedStorage\n");
        let place = temp.path().join("place.rbxl");
        place_with_storage(&place);

        let report = syncback(&SyncbackOptions {
            source: place,
            project_dir: project_dir.clone(),
            force: false,
        })
        .expect("syncback");

        assert_eq!(report.instances, 3, "the mount plus two children");
        assert_eq!(report.scripts, 1);

        // `src` is ReplicatedStorage itself, exactly like `serve` sends it.
        let meta = fs::read_to_string(project_dir.join("src/meta.yaml")).unwrap();
        assert!(meta.contains("ClassName: ReplicatedStorage"));
        assert!(project_dir.join("src/Shared/meta.yaml").is_file());
        assert_eq!(
            fs::read_to_string(project_dir.join("src/Util/init.luau")).unwrap(),
            "return {}\n"
        );
        assert!(fs::read_to_string(project_dir.join("src/Util/meta.yaml"))
            .unwrap()
            .contains("ClassName: ModuleScript"));
    }

    #[test]
    fn an_existing_project_is_never_overwritten_without_force() {
        let (temp, project_dir) =
            project("name: Demo\ntree:\n  - src: src\n    target: game.ReplicatedStorage\n");
        fs::create_dir_all(project_dir.join("src")).unwrap();
        fs::write(project_dir.join("src/keep.txt"), "mine").unwrap();
        let place = temp.path().join("place.rbxl");
        place_with_storage(&place);

        let error = syncback(&SyncbackOptions {
            source: place.clone(),
            project_dir: project_dir.clone(),
            force: false,
        })
        .expect_err("refuses to overwrite");
        assert!(error.to_string().contains("--force"));
        assert!(project_dir.join("src/keep.txt").is_file());

        syncback(&SyncbackOptions {
            source: place,
            project_dir: project_dir.clone(),
            force: true,
        })
        .expect("force replaces the directory");
        assert!(!project_dir.join("src/keep.txt").exists());
        assert!(project_dir.join("src/Util/init.luau").is_file());
    }

    #[test]
    fn a_target_missing_from_the_place_is_reported_and_skipped() {
        let (temp, project_dir) =
            project("name: Demo\ntree:\n  - src: empty\n    target: game.ServerStorage\n");
        let place = temp.path().join("place.rbxl");
        place_with_storage(&place);

        let report = syncback(&SyncbackOptions {
            source: place,
            project_dir: project_dir.clone(),
            force: false,
        })
        .expect("syncback");

        assert_eq!(report.rules.len(), 1);
        assert!(report.rules[0].skipped.is_some());
        assert!(!project_dir.join("empty").exists());
    }

    #[test]
    fn a_target_of_game_mirrors_every_service() {
        let (temp, project_dir) = project("name: Demo\ntree:\n  - src: src\n    target: game\n");
        let place = temp.path().join("place.rbxl");
        place_with_storage(&place);

        syncback(&SyncbackOptions {
            source: place,
            project_dir: project_dir.clone(),
            force: false,
        })
        .expect("syncback");

        let service = project_dir.join("src/ReplicatedStorage");
        assert!(fs::read_to_string(service.join("meta.yaml"))
            .unwrap()
            .contains("ClassName: ReplicatedStorage"));
        assert!(service.join("Util/init.luau").is_file());
    }

    #[test]
    fn a_rule_that_maps_the_project_itself_is_refused() {
        let (temp, project_dir) = project("name: Demo\ntree:\n  - src: .\n    target: game\n");
        let place = temp.path().join("place.rbxl");
        place_with_storage(&place);

        let error = syncback(&SyncbackOptions {
            source: place,
            project_dir,
            force: true,
        })
        .expect_err("refuses the project root");
        assert!(error.to_string().contains("refusing"));
    }

    #[test]
    fn a_model_extension_is_refused_with_a_pointer_to_import_model() {
        let (temp, project_dir) =
            project("name: Demo\ntree:\n  - src: src\n    target: game.ReplicatedStorage\n");
        let model = temp.path().join("thing.rbxm");
        fs::write(&model, b"not a model").unwrap();

        let error = syncback(&SyncbackOptions {
            source: model,
            project_dir,
            force: false,
        })
        .expect_err("refuses a model");
        assert!(error.to_string().contains(".rbxl"));
    }
}

use crate::config::{normalize_roblox_path, RovueConfig};
use crate::yaml::MetaFile;
use crate::Result;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// luau-lsp only injects `game.*` and the service types when the sourcemap root
/// declares itself as a `DataModel` (`handleSourcemapUpdate` in
/// `RobloxSourcemap.cpp`). Emitting `Folder` silently loses every DataModel
/// lookup, so this is not configurable.
pub const DATA_MODEL_CLASS_NAME: &str = "DataModel";

/// Rojo names the root after the project, luau-lsp's own plugin uses `game`.
/// `game` is the safer choice: it matches the `script.Parent.Parent` chains the
/// LSP resolves and reads naturally in `--explain` output.
pub const DATA_MODEL_NAME: &str = "game";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourcemapNode {
    pub name: String,
    pub class_name: String,
    #[serde(rename = "filePaths", skip_serializing_if = "Vec::is_empty")]
    pub file_paths: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<SourcemapNode>,
}

impl SourcemapNode {
    pub fn data_model() -> Self {
        Self {
            name: DATA_MODEL_NAME.to_string(),
            class_name: DATA_MODEL_CLASS_NAME.to_string(),
            file_paths: Vec::new(),
            children: Vec::new(),
        }
    }

    pub fn folder(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            class_name: "Folder".to_string(),
            file_paths: Vec::new(),
            children: Vec::new(),
        }
    }

    pub fn find_child(&self, name: &str) -> Option<&SourcemapNode> {
        self.children.iter().find(|child| child.name == name)
    }

    /// Every path from the root to `name`, for tests and diagnostics.
    pub fn child_path(&self, path: &str) -> Option<&SourcemapNode> {
        let mut node = self;
        for segment in path.split('/').filter(|segment| !segment.is_empty()) {
            node = node.find_child(segment)?;
        }
        Some(node)
    }

    fn sort_recursively(&mut self) {
        self.children.sort_by(|a, b| a.name.cmp(&b.name));
        for child in &mut self.children {
            child.sort_recursively();
        }
    }
}

/// Builds a Rojo-shaped `sourcemap.json`: a `DataModel` root whose children are
/// the project's services, with `filePaths` pointing at the disk files that
/// define each script.
pub struct SourcemapGenerator;

impl SourcemapGenerator {
    /// Generate the sourcemap for a project.
    ///
    /// Two layouts are supported and they must stay distinct:
    ///
    /// * with an explicit `tree:`, each rule maps its `src` directory onto the
    ///   rule's `target` path, so the tree is attached where the sync engine
    ///   would put it;
    /// * without one, `root` mirrors the DataModel directory by directory, which
    ///   is what `rovue build` and the pre-v1 default already assume.
    pub fn generate(config: &RovueConfig, project_dir: &Path) -> Result<SourcemapNode> {
        let mut root = SourcemapNode::data_model();

        if config.tree.is_some() {
            Self::attach_tree_rules(&mut root, config, project_dir)?;
        } else {
            let root_dir = project_dir.join(&config.root);
            root.children = Self::parse_children(&root_dir, project_dir)?;
        }

        root.sort_recursively();
        Ok(root)
    }

    /// Generate a sourcemap for an arbitrary directory, ignoring `tree:`.
    ///
    /// Used by `rovue sourcemap --path <dir>` when the caller points at a
    /// subtree rather than at the project.
    pub fn generate_for_dir(dir: &Path, project_dir: &Path) -> Result<SourcemapNode> {
        let mut root = SourcemapNode::data_model();
        root.children = Self::parse_children(dir, project_dir)?;
        root.sort_recursively();
        Ok(root)
    }

    fn attach_tree_rules(
        root: &mut SourcemapNode,
        config: &RovueConfig,
        project_dir: &Path,
    ) -> Result<()> {
        for rule in config.effective_tree_rules() {
            // `ignore: true` removes the subtree from sync entirely; a sourcemap
            // that still advertised it would hand the LSP paths Studio cannot
            // reach.
            if rule.ignore.is_excluded() {
                continue;
            }

            let dir = project_dir.join(&rule.src);
            let leaf = if dir.is_dir() {
                Self::parse_dir(&dir, project_dir)?
            } else {
                SourcemapNode::folder(String::new())
            };

            insert_at_target(root, &rule.target, leaf);
        }
        Ok(())
    }

    fn parse_children(dir: &Path, project_dir: &Path) -> Result<Vec<SourcemapNode>> {
        let mut children = Vec::new();
        let Ok(entries) = fs::read_dir(dir) else {
            return Ok(children);
        };

        let mut entry_list: Vec<_> = entries.filter_map(|entry| entry.ok()).collect();
        entry_list.sort_by_key(|entry| entry.file_name());

        for entry in entry_list {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            if name.is_empty() || name.starts_with('.') {
                continue;
            }
            children.push(Self::parse_dir(&path, project_dir)?);
        }

        Ok(children)
    }

    fn parse_dir(dir: &Path, project_dir: &Path) -> Result<SourcemapNode> {
        // A packed folder holds one instance in a file; reading its `meta.yaml`
        // would describe the folder as an empty model-less Folder while the
        // file actually names a Part with a whole subtree. The LSP needs the
        // class and hierarchy, so the pack is the source of truth here.
        if let Some((file, format)) = crate::model_file::find_in_dir(dir) {
            return Ok(Self::parse_packed_dir(dir, file, format));
        }

        let meta = MetaFile::load_from_file(&dir.join("meta.yaml")).ok();
        let init_script = crate::script_files::find_init_script(dir);

        let class_name = meta
            .as_ref()
            .map(|meta| meta.class_name.clone())
            .unwrap_or_else(|| {
                init_script
                    .as_ref()
                    .map(|(_, kind)| kind.class_name().to_string())
                    .unwrap_or_else(|| "Folder".to_string())
            });

        let name = meta
            .as_ref()
            .and_then(|meta| meta.name.clone())
            .map(|name| name.trim().to_string())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| {
                dir.file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_else(|| "Root".to_string())
            });

        // luau-lsp opens the file that holds the script; `init.plugin.luau` and
        // friends describe the same node as `init.luau` does.
        let file_paths = init_script
            .map(|(path, _)| relative_path_string(&path, project_dir))
            .into_iter()
            .collect();

        Ok(SourcemapNode {
            name,
            class_name,
            file_paths,
            children: Self::parse_children(dir, project_dir)?,
        })
    }

    /// One node per instance stored in a pack file.
    ///
    /// Scripts inside a `.rbxm` have no file on disk, so their `filePaths` stay
    /// empty: luau-lsp cannot open a script it cannot address, but it still
    /// needs the class and the parent chain around it.
    fn parse_packed_dir(
        dir: &Path,
        file: PathBuf,
        format: crate::config::ModelFormat,
    ) -> SourcemapNode {
        let folder_name = dir
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        let Ok(packed) = crate::model_file::PackedModel::read(dir, file, format) else {
            // `rovue check` reports an unreadable pack as an error; a sourcemap
            // should still describe the folder rather than fail as a whole.
            return SourcemapNode::folder(folder_name);
        };
        Self::from_packed_tree(&crate::model_file::PackedTreeNode::from_pack(&packed))
    }

    fn from_packed_tree(tree: &crate::model_file::PackedTreeNode) -> SourcemapNode {
        SourcemapNode {
            name: tree.name.clone(),
            class_name: tree.class_name.clone(),
            file_paths: Vec::new(),
            children: tree.children.iter().map(Self::from_packed_tree).collect(),
        }
    }

    pub fn to_json_string(node: &SourcemapNode, pretty: bool) -> Result<String> {
        Ok(if pretty {
            serde_json::to_string_pretty(node)?
        } else {
            serde_json::to_string(node)?
        })
    }

    pub fn write_to_file(node: &SourcemapNode, output_path: &Path, pretty: bool) -> Result<()> {
        let content = Self::to_json_string(node, pretty)?;
        if let Some(parent) = output_path.parent() {
            if !parent.as_os_str().is_empty() && !parent.exists() {
                fs::create_dir_all(parent)?;
            }
        }
        fs::write(output_path, content)?;
        Ok(())
    }
}

/// Attach `leaf` at a Roblox target such as `game.ReplicatedStorage.Shared`.
///
/// The sync engine derives instance names from the target path, not from the
/// directory name (`SyncEngine::map_path_to_roblox`), so the leaf is renamed to
/// the last segment. Otherwise the tree would disagree with what Studio
/// receives.
fn insert_at_target(root: &mut SourcemapNode, target: &str, mut leaf: SourcemapNode) {
    let normalized = normalize_roblox_path(target);
    // `normalize_roblox_path` only strips a trailing `game/`; the bare root is
    // still `game` (or `DataModel`) and means "the DataModel itself".
    let is_root = normalized.is_empty()
        || normalized.eq_ignore_ascii_case("game")
        || normalized.eq_ignore_ascii_case("DataModel");
    let segments: Vec<&str> = if is_root {
        Vec::new()
    } else {
        normalized
            .split('/')
            .filter(|segment| !segment.is_empty())
            .collect()
    };

    // `target: game` mirrors the DataModel itself: the leaf's children are the
    // services, the leaf node is not an instance.
    if segments.is_empty() {
        for child in std::mem::take(&mut leaf.children) {
            merge_child(root, child);
        }
        return;
    }

    let mut cursor = root;
    for (index, segment) in segments.iter().enumerate() {
        let is_last = index + 1 == segments.len();
        if is_last {
            leaf.name = (*segment).to_string();
            merge_child(cursor, leaf);
            return;
        }

        // Only the first segment names a service (`ReplicatedStorage` is both
        // the key and the class). Deeper segments are plain folders, so a
        // folder called `Part` is not silently typed as a `Part`.
        let class_name = if index == 0 {
            (*segment).to_string()
        } else {
            "Folder".to_string()
        };
        let position = ensure_child(cursor, segment, class_name);
        cursor = &mut cursor.children[position];
    }
}

fn ensure_child(node: &mut SourcemapNode, name: &str, class_name: String) -> usize {
    if let Some(index) = node.children.iter().position(|child| child.name == name) {
        return index;
    }

    node.children.push(SourcemapNode {
        name: name.to_string(),
        class_name,
        file_paths: Vec::new(),
        children: Vec::new(),
    });
    node.children.len() - 1
}

fn merge_child(node: &mut SourcemapNode, leaf: SourcemapNode) {
    if let Some(existing) = node
        .children
        .iter_mut()
        .find(|child| child.name == leaf.name)
    {
        existing.class_name = leaf.class_name;
        existing.file_paths = leaf.file_paths;
        for child in leaf.children {
            merge_child(existing, child);
        }
        return;
    }
    node.children.push(leaf);
}

/// Paths in a sourcemap are relative to the project root and use `/`, the way
/// Rojo writes them. luau-lsp resolves them against the workspace folder.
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

    fn project(name: &str, config: &str, files: &[(&str, &str)]) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("rovue-sourcemap-{}-{}", std::process::id(), name));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("temp project");
        fs::write(root.join("rovue.yaml"), config).expect("config");
        for (relative, contents) in files {
            let path = root.join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).expect("parent");
            }
            fs::write(path, contents).expect("file");
        }
        root
    }

    fn generate(project_dir: &Path, config_yaml: &str) -> SourcemapNode {
        let config: RovueConfig = serde_yaml::from_str(config_yaml).expect("config parses");
        SourcemapGenerator::generate(&config, project_dir).expect("sourcemap")
    }

    #[test]
    fn the_root_is_a_data_model_so_luau_lsp_resolves_game() {
        let dir = project("root", "name: Demo\n", &[]);
        let map = generate(&dir, "name: Demo\n");
        assert_eq!(map.name, "game");
        assert_eq!(map.class_name, "DataModel");
    }

    #[test]
    fn without_a_tree_the_root_mirrors_the_datamodel_directories() {
        let dir = project(
            "mirror",
            "name: Demo\n",
            &[
                (
                    "src/ReplicatedStorage/Shared/meta.yaml",
                    "ClassName: Folder\n",
                ),
                (
                    "src/ReplicatedStorage/Shared/Util/meta.yaml",
                    "ClassName: ModuleScript\n",
                ),
                ("src/ReplicatedStorage/Shared/Util/init.luau", "return {}\n"),
            ],
        );

        let map = generate(&dir, "name: Demo\n");
        let shared = map.child_path("ReplicatedStorage/Shared").expect("Shared");
        assert_eq!(shared.class_name, "Folder");
        let util = map
            .child_path("ReplicatedStorage/Shared/Util")
            .expect("Util");
        assert_eq!(util.class_name, "ModuleScript");
        assert_eq!(
            util.file_paths,
            vec!["src/ReplicatedStorage/Shared/Util/init.luau".to_string()]
        );
    }

    #[test]
    fn a_tree_rule_attaches_its_directory_at_the_target() {
        let dir = project(
            "tree",
            "name: Demo\ntree:\n  - src: src\n    target: game.ReplicatedStorage.Shared\n",
            &[
                ("src/Util/meta.yaml", "ClassName: ModuleScript\n"),
                ("src/Util/init.luau", "return {}\n"),
            ],
        );

        let map = generate(
            &dir,
            "name: Demo\ntree:\n  - src: src\n    target: game.ReplicatedStorage.Shared\n",
        );

        let storage = map.find_child("ReplicatedStorage").expect("service");
        assert_eq!(storage.class_name, "ReplicatedStorage");
        let shared = storage.find_child("Shared").expect("Shared");
        assert_eq!(shared.class_name, "Folder");
        assert_eq!(
            shared.find_child("Util").expect("Util").file_paths,
            vec!["src/Util/init.luau".to_string()]
        );
    }

    #[test]
    fn deeper_target_segments_are_folders_not_classes() {
        let dir = project(
            "deep",
            "tree:\n  - src: src\n    target: game.Workspace.Part\n",
            &[("src/Item/meta.yaml", "ClassName: Folder\n")],
        );

        let map = generate(
            &dir,
            "tree:\n  - src: src\n    target: game.Workspace.Part\n",
        );
        let part = map.child_path("Workspace/Part").expect("Part folder");
        assert_eq!(part.class_name, "Folder");
    }

    #[test]
    fn a_packed_folder_reports_the_instance_stored_in_the_file() {
        let dir = project("packed", "name: Demo\n", &[]);
        let tool = dir.join("src/Tool");
        fs::create_dir_all(&tool).unwrap();
        let mut dom = rbx_dom_weak::WeakDom::new(rbx_dom_weak::InstanceBuilder::new("DataModel"));
        let mut part = rbx_dom_weak::InstanceBuilder::new("Part").with_name("StaleName");
        part.add_child(rbx_dom_weak::InstanceBuilder::new("Part").with_name("Grip"));
        dom.insert(dom.root_ref(), part);
        let roots = dom.root().children().to_vec();
        crate::model_file::write_dom(&mut dom, &roots, &tool.join("pack.rbxm")).unwrap();
        // Content beside the pack is invisible to the engine, so it must not
        // turn the folder into an empty Folder in the map.
        fs::write(tool.join("meta.yaml"), "ClassName: Folder\n").unwrap();

        let map = generate(&dir, "name: Demo\n");
        let tool = map.child_path("Tool").expect("Tool");
        assert_eq!(tool.name, "Tool", "the folder names the instance");
        assert_eq!(tool.class_name, "Part");
        assert_eq!(
            tool.find_child("Grip").expect("Grip").class_name,
            "Part",
            "the subtree comes from the file"
        );
    }

    #[test]
    fn a_target_of_game_mirrors_the_directory_under_the_datamodel() {
        let dir = project(
            "whole",
            "tree:\n  - src: src\n    target: game\n",
            &[("src/Workspace/meta.yaml", "ClassName: Workspace\n")],
        );

        let map = generate(&dir, "tree:\n  - src: src\n    target: game\n");
        assert!(map.find_child("Workspace").is_some());
        assert!(map.child_path("Workspace").is_some());
    }

    #[test]
    fn a_rule_target_names_the_mounted_instance_like_the_sync_engine() {
        let dir = project(
            "meta",
            "tree:\n  - src: src\n    target: game.ServerScriptService\n",
            &[("src/meta.yaml", "ClassName: Folder\nName: Bootstrap\n")],
        );

        let map = generate(
            &dir,
            "tree:\n  - src: src\n    target: game.ServerScriptService\n",
        );
        let node = map.find_child("ServerScriptService").expect("service");
        assert_eq!(node.name, "ServerScriptService");
        // `SyncEngine::map_path_to_roblox` names the instance after the target,
        // so the directory's `Name:` must not win here.
        assert!(map.find_child("Bootstrap").is_none());
    }

    #[test]
    fn in_mirror_mode_meta_name_and_class_win_over_the_directory_name() {
        let dir = project(
            "mirror-meta",
            "name: Demo\n",
            &[(
                "src/ServerScriptService/Legacy/meta.yaml",
                "ClassName: Script\nName: Bootstrap\n",
            )],
        );

        let map = generate(&dir, "name: Demo\n");
        let service = map.find_child("ServerScriptService").expect("service");
        let node = service.find_child("Bootstrap").expect("renamed node");
        assert_eq!(node.class_name, "Script");
    }

    #[test]
    fn a_plugin_script_is_a_script_with_its_file_path() {
        let dir = project(
            "plugin",
            "name: Demo\n",
            &[
                (
                    "src/ServerScriptService/Entry/init.plugin.luau",
                    "return nil\n",
                ),
                (
                    "src/ServerScriptService/Entry/meta.yaml",
                    "ClassName: Script\n",
                ),
            ],
        );

        let map = generate(&dir, "name: Demo\n");
        let entry = map
            .child_path("ServerScriptService/Entry")
            .expect("plugin node");
        assert_eq!(entry.class_name, "Script");
        assert_eq!(
            entry.file_paths,
            vec!["src/ServerScriptService/Entry/init.plugin.luau".to_string()]
        );
    }

    #[test]
    fn two_rules_share_a_parent_without_duplicating_it() {
        let dir = project(
            "merged",
            "tree:\n  - src: shared\n    target: game.ReplicatedStorage.Shared\n  - src: vendor\n    target: game.ReplicatedStorage.Vendor\n",
            &[
                ("shared/meta.yaml", "ClassName: Folder\n"),
                ("vendor/meta.yaml", "ClassName: Folder\n"),
            ],
        );

        let map = generate(
            &dir,
            "tree:\n  - src: shared\n    target: game.ReplicatedStorage.Shared\n  - src: vendor\n    target: game.ReplicatedStorage.Vendor\n",
        );
        let storage = map.find_child("ReplicatedStorage").expect("service");
        assert_eq!(storage.children.len(), 2);
        assert!(storage.find_child("Shared").is_some());
        assert!(storage.find_child("Vendor").is_some());
    }

    #[test]
    fn excluded_rules_are_not_advertised() {
        let dir = project(
            "ignored",
            "tree:\n  - src: vendor\n    target: game.ReplicatedStorage.Vendor\n    ignore: true\n",
            &[("vendor/meta.yaml", "ClassName: Folder\n")],
        );

        let map = generate(
            &dir,
            "tree:\n  - src: vendor\n    target: game.ReplicatedStorage.Vendor\n    ignore: true\n",
        );
        assert!(map.find_child("ReplicatedStorage").is_none());
    }
}

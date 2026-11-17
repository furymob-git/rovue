use crate::config::RovueConfig;
use crate::dom::{RovueDom, RovueNode};
use crate::model_file::{self, PackedModel};
use crate::yaml::MetaFile;
use crate::Result;
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

pub struct ProjectParser;

impl ProjectParser {
    pub fn parse_directory(root_dir: &Path) -> Result<RovueDom> {
        Self::parse_directory_with(root_dir, None, None)
    }

    /// Parse one directory with the project's policy.
    ///
    /// `project_root` is the directory `rovue.yaml` paths are relative to, so a
    /// `depth` or `models` rule can be resolved. Without a config the parser
    /// recognizes packed models everywhere and never applies a depth limit,
    /// which keeps the pre-v1 builder behavior.
    pub fn parse_directory_with(
        root_dir: &Path,
        config: Option<&RovueConfig>,
        project_root: Option<&Path>,
    ) -> Result<RovueDom> {
        Self::parse_sources_with(
            std::slice::from_ref(&root_dir.to_path_buf()),
            config,
            project_root,
            false,
        )
    }

    /// Parse several sync sources into one tree.
    ///
    /// A workspace has one disk root per project rule (`packages/plugin/src`,
    /// `packages/runtime/src`, ...). Everything else below the workspace
    /// directory — `.git`, docs, generated files — is not part of the project
    /// and must not become a Roblox instance.
    pub fn parse_sources(sources: &[PathBuf]) -> Result<RovueDom> {
        Self::parse_sources_with(sources, None, None, false)
    }

    /// Parse a workspace's sync sources, keeping each source root itself.
    ///
    /// Unlike [`Self::parse_sources`], the root of a rule source is an
    /// instance: its `meta.yaml` and `init.luau` describe the rule target,
    /// while its children are the target's descendants. A project like
    /// `packages/runtime/src` that only holds those two files still syncs.
    pub fn parse_sync_sources(sources: &[PathBuf]) -> Result<RovueDom> {
        Self::parse_sync_sources_with(sources, None, None)
    }

    /// [`Self::parse_sync_sources`] with the project's `depth`/`models` policy.
    pub fn parse_sync_sources_with(
        sources: &[PathBuf],
        config: Option<&RovueConfig>,
        project_root: Option<&Path>,
    ) -> Result<RovueDom> {
        Self::parse_sources_with(sources, config, project_root, true)
    }

    fn parse_sources_with(
        sources: &[PathBuf],
        config: Option<&RovueConfig>,
        project_root: Option<&Path>,
        include_roots: bool,
    ) -> Result<RovueDom> {
        let mut dom = RovueDom::new();
        for source in sources {
            Self::parse_source_into(&mut dom, source, include_roots, config, project_root)?;
        }
        Ok(dom)
    }

    /// Insert the directories of `root_dir` into `dom`. `include_root` decides
    /// whether the source itself is an instance (`tree:` rule root) or only a
    /// container (`build`'s source directory).
    fn parse_source_into(
        dom: &mut RovueDom,
        root_dir: &Path,
        include_root: bool,
        config: Option<&RovueConfig>,
        project_root: Option<&Path>,
    ) -> Result<()> {
        if !root_dir.exists() {
            return Ok(());
        }

        let mut node_paths = Vec::new();

        for entry in WalkDir::new(root_dir).into_iter().filter_map(|e| e.ok()) {
            let path = entry.path();
            if path.is_dir() && (path != root_dir || include_root) {
                node_paths.push(path.to_path_buf());
            }
        }

        node_paths.sort_by_key(|p| p.components().count());

        // Directories whose contents belong to a packed model or sit past the
        // rule's `depth` are not walked. The model is atomic: creating or
        // deleting a child inside it would contradict the file.
        let mut excluded: Vec<PathBuf> = Vec::new();

        for dir_path in node_paths {
            if excluded.iter().any(|prefix| dir_path.starts_with(prefix)) {
                continue;
            }

            let policy = match (config, project_root) {
                (Some(config), Some(project_root)) => {
                    let relative = dir_path
                        .strip_prefix(project_root)
                        .map(|path| {
                            crate::config::normalize_config_path(&path.display().to_string())
                        })
                        .unwrap_or_else(|_| {
                            crate::config::normalize_config_path(&dir_path.display().to_string())
                        });
                    Some(config.policy_for_disk_path(&relative))
                }
                _ => None,
            };

            if policy
                .as_ref()
                .is_some_and(|policy| policy.depth_exceeded || policy.is_ignored())
            {
                excluded.push(dir_path);
                continue;
            }

            let models_allowed = policy.as_ref().is_none_or(|policy| policy.models.is_some());

            if models_allowed {
                if let Some((file, format)) = model_file::find_in_dir(&dir_path) {
                    let packed = PackedModel::read(&dir_path, file, format)?;
                    model_file::expand_into(dom, &packed, project_root.unwrap_or(root_dir));
                    dom.models.insert(dir_path.clone(), packed);
                    excluded.push(dir_path);
                    continue;
                }
            }

            let meta_path = dir_path.join("meta.yaml");

            let init_script = crate::script_files::find_init_script(&dir_path);

            let mut meta = if meta_path.exists() {
                MetaFile::load_from_file(&meta_path)?
            } else {
                // Without a `meta.yaml` the file name is the only description:
                // an `init.plugin.luau` is a `Script` whose `RunContext` is
                // `Plugin`, an `init.luau` a `ModuleScript`, and so on. This is
                // the same inference the sourcemap and the Rojo projection use.
                let mut meta = MetaFile::new(
                    init_script
                        .as_ref()
                        .map(|(_, kind)| kind.class_name())
                        .unwrap_or("Folder"),
                );
                if let Some((_, kind)) = init_script.as_ref() {
                    if let Some(context) = kind.run_context() {
                        meta.properties.insert(
                            "RunContext".to_string(),
                            serde_yaml::Value::String(context.to_string()),
                        );
                    }
                }
                meta
            };

            let script_content = match &init_script {
                Some((path, _)) => Some(fs::read_to_string(path)?),
                None => None,
            };

            // A `meta.yaml` written before plugin scripts were supported may
            // still say `Script` for an `init.plugin.luau`. Only a missing
            // context is filled in, and only for a `Script`: an explicit class
            // or `RunContext` always wins.
            if meta_path.exists() && meta.class_name.eq_ignore_ascii_case("Script") {
                if let Some((_, kind)) = init_script.as_ref() {
                    if let Some(context) = kind.run_context() {
                        meta.properties
                            .entry("RunContext".to_string())
                            .or_insert_with(|| serde_yaml::Value::String(context.to_string()));
                    }
                }
            }

            let name = meta.name.clone().unwrap_or_else(|| {
                dir_path
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| "Root".to_string())
            });

            let node = RovueNode {
                name,
                class_name: meta.class_name,
                path: dir_path.clone(),
                script_content,
                properties: meta.properties,
                attributes: meta.attributes,
                tags: meta.tags,
                children: Vec::new(),
                model_root: None,
            };

            dom.insert_node(node);
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn parse_directory_empty_root_has_zero_nodes() {
        let temp = tempdir().unwrap();
        let dom = ProjectParser::parse_directory(temp.path()).unwrap();
        assert_eq!(dom.nodes.len(), 0);
    }

    #[test]
    fn parse_sync_sources_keeps_the_rule_root_as_an_instance() {
        let temp = tempdir().unwrap();
        let root = temp.path();
        let source = root.join("packages/runtime/src");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("meta.yaml"), "ClassName: Folder\n").unwrap();
        std::fs::write(source.join("init.luau"), "return 1\n").unwrap();

        let dom = ProjectParser::parse_sync_sources(std::slice::from_ref(&source)).unwrap();
        let node = dom.get_node(&source).expect("the source root is a node");
        assert_eq!(node.name, "src");
        assert_eq!(node.script_content.as_deref(), Some("return 1\n"));
    }

    #[test]
    fn parse_sources_only_walks_the_declared_sources() {
        let temp = tempdir().unwrap();
        let root = temp.path();
        std::fs::create_dir_all(root.join("game/src/Parts")).unwrap();
        std::fs::create_dir_all(root.join(".git/hooks")).unwrap();
        std::fs::write(root.join("README.md"), "docs").unwrap();

        let dom = ProjectParser::parse_sources(&[root.join("game/src")]).unwrap();
        let names: Vec<String> = dom.nodes.values().map(|node| node.name.clone()).collect();

        assert_eq!(names, vec!["Parts"], "only the source subtree is parsed");
        assert!(
            dom.nodes
                .keys()
                .all(|path| path.starts_with(root.join("game/src"))),
            "no node outside the sync source: {:?}",
            dom.nodes.keys().collect::<Vec<_>>()
        );
    }

    #[test]
    fn without_a_meta_file_the_init_script_name_describes_the_instance() {
        let temp = tempdir().unwrap();
        let root = temp.path();
        std::fs::create_dir_all(root.join("Plugin")).unwrap();
        std::fs::write(root.join("Plugin/init.plugin.luau"), "return nil\n").unwrap();
        std::fs::create_dir_all(root.join("Module")).unwrap();
        std::fs::write(root.join("Module/init.luau"), "return {}\n").unwrap();

        let dom = ProjectParser::parse_directory(root).unwrap();

        let plugin = dom.get_node(&root.join("Plugin")).expect("plugin node");
        assert_eq!(plugin.class_name, "Script");
        assert_eq!(
            plugin.properties.get("RunContext"),
            Some(&serde_yaml::Value::String("Plugin".to_string()))
        );
        assert_eq!(plugin.script_content.as_deref(), Some("return nil\n"));

        let module = dom.get_node(&root.join("Module")).expect("module node");
        assert_eq!(module.class_name, "ModuleScript");
        assert!(module.properties.is_empty());
    }

    fn write_packed(dir: &str, root: &std::path::Path) {
        use rbx_dom_weak::{InstanceBuilder, WeakDom};
        let dir = root.join(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut dom = WeakDom::new(InstanceBuilder::new("DataModel"));
        let mut tool = InstanceBuilder::new("Part").with_name("WrongName");
        tool.add_child(InstanceBuilder::new("Part").with_name("Grip"));
        dom.insert(dom.root_ref(), tool);
        let roots = dom.root().children().to_vec();
        crate::model_file::write_dom(&mut dom, &roots, &dir.join("pack.rbxm")).unwrap();
    }

    #[test]
    fn a_packed_folder_is_one_instance_whose_children_come_from_the_file() {
        let temp = tempdir().unwrap();
        let project = temp.path();
        write_packed("src/Tool", project);
        // Content beside the pack is not a second instance and must not be
        // treated as the folder's own metadata.
        std::fs::write(project.join("src/Tool/meta.yaml"), "ClassName: Folder\n").unwrap();

        let config = crate::config::RovueConfig::default_project(Some("Packed"));
        let dom =
            ProjectParser::parse_directory_with(&project.join("src"), Some(&config), Some(project))
                .unwrap();

        let root_node = dom.get_node(&project.join("src/Tool")).expect("model root");
        assert_eq!(root_node.name, "Tool");
        assert_eq!(root_node.class_name, "Part");
        assert_eq!(
            root_node.model_root.as_deref(),
            Some(project.join("src/Tool").as_path())
        );
        assert!(
            dom.get_node(&project.join("src/Tool/Grip")).is_some(),
            "children are expanded from the file"
        );
        assert!(dom.models.contains_key(&project.join("src/Tool")));
    }

    #[test]
    fn depth_stops_the_parser_at_the_managed_level() {
        let temp = tempdir().unwrap();
        let project = temp.path();
        std::fs::create_dir_all(project.join("src/Tool/Grip/Bolt")).unwrap();
        std::fs::write(project.join("src/Tool/meta.yaml"), "ClassName: Part\n").unwrap();
        std::fs::write(project.join("src/Tool/Grip/meta.yaml"), "ClassName: Part\n").unwrap();
        std::fs::write(
            project.join("src/Tool/Grip/Bolt/meta.yaml"),
            "ClassName: Part\n",
        )
        .unwrap();

        let config: crate::config::RovueConfig = serde_yaml::from_str(
            "root: src\ntree:\n  - src: src\n    target: game.Workspace.Rovue\n    depth: 1\n",
        )
        .unwrap();
        let dom =
            ProjectParser::parse_directory_with(&project.join("src"), Some(&config), Some(project))
                .unwrap();

        assert!(dom.get_node(&project.join("src/Tool")).is_some());
        assert!(
            dom.get_node(&project.join("src/Tool/Grip")).is_none(),
            "depth: 1 keeps the direct children of src, not their children"
        );
        assert!(dom.get_node(&project.join("src/Tool/Grip/Bolt")).is_none());
    }
}

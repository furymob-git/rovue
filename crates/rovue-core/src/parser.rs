use crate::dom::{RovueDom, RovueNode};
use crate::yaml::MetaFile;
use crate::Result;
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

pub struct ProjectParser;

impl ProjectParser {
    pub fn parse_directory(root_dir: &Path) -> Result<RovueDom> {
        Self::parse_sources(&[root_dir.to_path_buf()])
    }

    /// Parse several sync sources into one tree.
    ///
    /// A workspace has one disk root per project rule (`packages/plugin/src`,
    /// `packages/runtime/src`, ...). Everything else below the workspace
    /// directory — `.git`, docs, generated files — is not part of the project
    /// and must not become a Roblox instance.
    pub fn parse_sources(sources: &[PathBuf]) -> Result<RovueDom> {
        let mut dom = RovueDom::new();
        for source in sources {
            Self::parse_source_into(&mut dom, source, false)?;
        }
        Ok(dom)
    }

    /// Parse a workspace's sync sources, keeping each source root itself.
    ///
    /// Unlike [`Self::parse_sources`], the root of a rule source is an
    /// instance: its `meta.yaml` and `init.luau` describe the rule target,
    /// while its children are the target's descendants. A project like
    /// `packages/runtime/src` that only holds those two files still syncs.
    pub fn parse_sync_sources(sources: &[PathBuf]) -> Result<RovueDom> {
        let mut dom = RovueDom::new();
        for source in sources {
            Self::parse_source_into(&mut dom, source, true)?;
        }
        Ok(dom)
    }

    /// Insert the directories of `root_dir` into `dom`. `include_root` decides
    /// whether the source itself is an instance (`tree:` rule root) or only a
    /// container (`build`'s source directory).
    fn parse_source_into(dom: &mut RovueDom, root_dir: &Path, include_root: bool) -> Result<()> {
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

        for dir_path in node_paths {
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
}

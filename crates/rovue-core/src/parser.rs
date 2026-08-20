use crate::dom::{RovueDom, RovueNode};
use crate::yaml::MetaFile;
use crate::Result;
use std::fs;
use std::path::Path;
use walkdir::WalkDir;

pub struct ProjectParser;

impl ProjectParser {
    pub fn parse_directory(root_dir: &Path) -> Result<RovueDom> {
        let mut dom = RovueDom::new();

        if !root_dir.exists() {
            return Ok(dom);
        }

        let mut node_paths = Vec::new();

        for entry in WalkDir::new(root_dir).into_iter().filter_map(|e| e.ok()) {
            let path = entry.path();
            if path.is_dir() && path != root_dir {
                node_paths.push(path.to_path_buf());
            }
        }

        node_paths.sort_by_key(|p| p.components().count());

        for dir_path in node_paths {
            let meta_path = dir_path.join("meta.yaml");
            let init_path = dir_path.join("init.luau");

            let meta = if meta_path.exists() {
                MetaFile::load_from_file(&meta_path)?
            } else {
                MetaFile::new("Folder")
            };

            let script_content = if init_path.exists() {
                Some(fs::read_to_string(&init_path)?)
            } else {
                None
            };

            let name = dir_path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "Root".to_string());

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

        Ok(dom)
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
}

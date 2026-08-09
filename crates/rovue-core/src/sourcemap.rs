use crate::yaml::MetaFile;
use crate::{Result, RovueError};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourcemapNode {
    pub name: String,
    #[serde(rename = "className")]
    pub class_name: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<SourcemapNode>,
}

pub struct SourcemapGenerator;

impl SourcemapGenerator {
    pub fn generate(root_path: &Path, project_name: &str) -> Result<SourcemapNode> {
        let mut root_node = SourcemapNode {
            name: project_name.to_string(),
            class_name: "DataModel".to_string(),
            paths: Vec::new(),
            children: Vec::new(),
        };

        if root_path.exists() {
            let child_node = Self::parse_dir(root_path)?;
            root_node.children.push(child_node);
        }

        Ok(root_node)
    }

    fn parse_dir(dir_path: &Path) -> Result<SourcemapNode> {
        let meta_path = dir_path.join("meta.yaml");
        let init_path = dir_path.join("init.luau");

        let meta = if meta_path.exists() {
            MetaFile::load_from_file(&meta_path)?
        } else {
            MetaFile::new("Folder")
        };

        let name = dir_path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "Root".to_string());

        let mut paths = Vec::new();
        if init_path.exists() {
            paths.push(init_path.display().to_string());
        }

        let mut children = Vec::new();

        if let Ok(entries) = fs::read_dir(dir_path) {
            for entry in entries.filter_map(|e| e.ok()) {
                let path = entry.path();
                if path.is_dir() {
                    let child_node = Self::parse_dir(&path)?;
                    children.push(child_node);
                }
            }
        }

        Ok(SourcemapNode {
            name,
            class_name: meta.class_name,
            paths,
            children,
        })
    }

    pub fn write_to_file(node: &SourcemapNode, output_path: &Path) -> Result<()> {
        let content = serde_json::to_string_pretty(node)?;
        fs::write(output_path, content)?;
        Ok(())
    }
}

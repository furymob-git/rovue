use crate::yaml::MetaFile;
use crate::Result;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourcemapNode {
    pub name: String,
    pub class_name: String,
    #[serde(rename = "filePaths", skip_serializing_if = "Vec::is_empty")]
    pub file_paths: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<SourcemapNode>,
}

pub struct SourcemapGenerator;

impl SourcemapGenerator {
    pub fn generate(root_path: &Path, project_name: &str) -> Result<SourcemapNode> {
        let base_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        if root_path.exists() {
            let mut root_node = Self::parse_dir(root_path, &base_dir)?;
            if !project_name.is_empty() {
                root_node.name = project_name.to_string();
            }
            Ok(root_node)
        } else {
            Ok(SourcemapNode {
                name: project_name.to_string(),
                class_name: "Folder".to_string(),
                file_paths: Vec::new(),
                children: Vec::new(),
            })
        }
    }

    fn parse_dir(dir_path: &Path, base_dir: &Path) -> Result<SourcemapNode> {
        let meta_path = dir_path.join("meta.yaml");
        let init_path = dir_path.join("init.luau");

        let meta = if meta_path.exists() {
            MetaFile::load_from_file(&meta_path).ok()
        } else {
            None
        };

        let class_name = meta
            .as_ref()
            .map(|m| m.class_name.clone())
            .unwrap_or_else(|| {
                if init_path.exists() {
                    "ModuleScript".to_string()
                } else {
                    "Folder".to_string()
                }
            });

        let name = dir_path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "Root".to_string());

        let mut file_paths = Vec::new();
        if init_path.exists() {
            file_paths.push(relative_path_string(&init_path, base_dir));
        }

        let mut children = Vec::new();

        if let Ok(entries) = fs::read_dir(dir_path) {
            let mut entry_list: Vec<_> = entries.filter_map(|e| e.ok()).collect();
            entry_list.sort_by_key(|e| e.file_name());

            for entry in entry_list {
                let p = entry.path();
                if p.is_dir() {
                    let folder_name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                    if folder_name.starts_with('.') {
                        continue;
                    }
                    let child_node = Self::parse_dir(&p, base_dir)?;
                    children.push(child_node);
                }
            }
        }

        Ok(SourcemapNode {
            name,
            class_name,
            file_paths,
            children,
        })
    }

    pub fn write_to_file(node: &SourcemapNode, output_path: &Path, pretty: bool) -> Result<()> {
        let content = if pretty {
            serde_json::to_string_pretty(node)?
        } else {
            serde_json::to_string(node)?
        };
        if let Some(parent) = output_path.parent() {
            if !parent.as_os_str().is_empty() && !parent.exists() {
                fs::create_dir_all(parent)?;
            }
        }
        fs::write(output_path, content)?;
        Ok(())
    }
}

fn relative_path_string(path: &Path, base_dir: &Path) -> String {
    if let Ok(rel) = path.strip_prefix(base_dir) {
        rel.display().to_string()
    } else {
        path.display().to_string()
    }
}

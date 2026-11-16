use rbx_dom_weak::types::Ref;
use rbx_dom_weak::{InstanceBuilder, WeakDom};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct RovueNode {
    pub name: String,
    pub class_name: String,
    pub path: PathBuf,
    pub script_content: Option<String>,
    pub properties: std::collections::BTreeMap<String, serde_yaml::Value>,
    pub attributes: Option<std::collections::BTreeMap<String, serde_yaml::Value>>,
    pub tags: Option<Vec<String>>,
    pub children: Vec<PathBuf>,
    /// When this node lives inside a packed model, the folder that owns it.
    /// Its children and values come from the file, not from individual files.
    pub model_root: Option<PathBuf>,
}

pub struct RovueDom {
    pub weak_dom: WeakDom,
    pub path_to_ref: HashMap<PathBuf, Ref>,
    pub ref_to_path: HashMap<Ref, PathBuf>,
    pub nodes: HashMap<PathBuf, RovueNode>,
    /// Decoded packed models, keyed by the instance folder that holds them.
    pub models: HashMap<PathBuf, crate::model_file::PackedModel>,
}

impl Default for RovueDom {
    fn default() -> Self {
        Self::new()
    }
}

impl RovueDom {
    pub fn new() -> Self {
        let root_builder = InstanceBuilder::new("DataModel");
        let weak_dom = WeakDom::new(root_builder);
        let root_ref = weak_dom.root_ref();

        let mut path_to_ref = HashMap::new();
        let mut ref_to_path = HashMap::new();
        let root_path = PathBuf::from(".");

        path_to_ref.insert(root_path.clone(), root_ref);
        ref_to_path.insert(root_ref, root_path);

        Self {
            weak_dom,
            path_to_ref,
            ref_to_path,
            nodes: HashMap::new(),
            models: HashMap::new(),
        }
    }

    pub fn insert_node(&mut self, node: RovueNode) {
        self.nodes.insert(node.path.clone(), node);
    }

    pub fn get_node(&self, path: &Path) -> Option<&RovueNode> {
        self.nodes.get(path)
    }

    pub fn get_node_mut(&mut self, path: &Path) -> Option<&mut RovueNode> {
        self.nodes.get_mut(path)
    }

    pub fn remove_node(&mut self, path: &Path) -> Option<RovueNode> {
        self.nodes.remove(path)
    }
}

use crate::{Result, RovueError};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct MetaFile {
    #[serde(rename = "ClassName")]
    pub class_name: String,

    #[serde(rename = "Properties", default, skip_serializing_if = "BTreeMap::is_empty")]
    pub properties: BTreeMap<String, serde_yaml::Value>,

    #[serde(
        rename = "Attributes",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub attributes: Option<BTreeMap<String, serde_yaml::Value>>,

    #[serde(rename = "Tags", default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
}

impl MetaFile {
    pub fn new(class_name: impl Into<String>) -> Self {
        Self {
            class_name: class_name.into(),
            properties: BTreeMap::new(),
            attributes: None,
            tags: None,
        }
    }

    pub fn load_from_file(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Err(RovueError::InvalidMetaFile(
                path.display().to_string(),
            ));
        }
        let content = fs::read_to_string(path)?;
        Self::parse(&content)
    }

    pub fn parse(content: &str) -> Result<Self> {
        if content.trim().is_empty() {
            return Ok(Self::new("Folder"));
        }

        let raw_val: serde_yaml::Value = serde_yaml::from_str(content)?;
        let mut class_name = String::from("Folder");
        let mut properties = BTreeMap::new();
        let mut attributes = None;
        let mut tags = None;

        if let serde_yaml::Value::Mapping(map) = raw_val {
            for (k, v) in map {
                let key_str = k.as_str().unwrap_or_default();
                match key_str {
                    "ClassName" | "className" => {
                        if let Some(s) = v.as_str() {
                            class_name = s.to_string();
                        }
                    }
                    "Properties" | "properties" => {
                        if let serde_yaml::Value::Mapping(p_map) = v {
                            for (pk, pv) in p_map {
                                if let Some(pk_str) = pk.as_str() {
                                    properties.insert(pk_str.to_string(), normalize_value(pv));
                                }
                            }
                        }
                    }
                    "Attributes" | "attributes" => {
                        if let serde_yaml::Value::Mapping(a_map) = v {
                            let mut attr_map = BTreeMap::new();
                            for (ak, av) in a_map {
                                if let Some(ak_str) = ak.as_str() {
                                    attr_map.insert(ak_str.to_string(), normalize_value(av));
                                }
                            }
                            attributes = Some(attr_map);
                        }
                    }
                    "Tags" | "tags" => {
                        if let serde_yaml::Value::Sequence(seq) = v {
                            let tag_list = seq
                                .into_iter()
                                .filter_map(|t| t.as_str().map(|s| s.to_string()))
                                .collect();
                            tags = Some(tag_list);
                        }
                    }
                    _ => {
                        // Support top-level flattened Roblox properties for convenience
                        properties.insert(key_str.to_string(), normalize_value(v));
                    }
                }
            }
        }

        Ok(Self {
            class_name,
            properties,
            attributes,
            tags,
        })
    }

    pub fn to_string(&self) -> Result<String> {
        let mut out = String::new();
        out.push_str(&format!("ClassName: {}\n", self.class_name));

        if let Some(ref tags) = self.tags {
            if !tags.is_empty() {
                out.push_str("Tags:\n");
                for tag in tags {
                    out.push_str(&format!("  - {}\n", tag));
                }
            }
        }

        if !self.properties.is_empty() {
            out.push_str("Properties:\n");
            for (k, v) in &self.properties {
                let v_str = serde_yaml::to_string(v)?;
                let trimmed = v_str.trim_end();
                if trimmed.contains('\n') {
                    out.push_str(&format!("  {}:\n", k));
                    for line in trimmed.lines() {
                        out.push_str(&format!("    {}\n", line));
                    }
                } else {
                    out.push_str(&format!("  {}: {}\n", k, trimmed));
                }
            }
        }

        if let Some(ref attrs) = self.attributes {
            if !attrs.is_empty() {
                out.push_str("Attributes:\n");
                for (k, v) in attrs {
                    let v_str = serde_yaml::to_string(v)?;
                    let trimmed = v_str.trim_end();
                    if trimmed.contains('\n') {
                        out.push_str(&format!("  {}:\n", k));
                        for line in trimmed.lines() {
                            out.push_str(&format!("    {}\n", line));
                        }
                    } else {
                        out.push_str(&format!("  {}: {}\n", k, trimmed));
                    }
                }
            }
        }

        Ok(out)
    }

    pub fn save_atomic(&self, path: &Path) -> Result<()> {
        let content = self.to_string()?;
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        let tmp_path = parent.join(format!(".tmp_{}", uuid::Uuid::new_v4()));

        {
            let mut file = File::create(&tmp_path)?;
            file.write_all(content.as_bytes())?;
            file.flush()?;
        }

        fs::rename(tmp_path, path)?;
        Ok(())
    }
}

fn normalize_value(val: serde_yaml::Value) -> serde_yaml::Value {
    match val {
        serde_yaml::Value::String(ref s) => {
            let trimmed = s.trim();
            if trimmed.starts_with('#') && trimmed.len() == 7 {
                return serde_yaml::Value::String(trimmed.to_uppercase());
            }
            val
        }
        _ => val,
    }
}

use rbx_reflection::PropertyTag;
use rbx_reflection_database::get as get_database;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

pub struct ReflectionEngine;

fn clean_type_name(data_type: &impl std::fmt::Debug) -> String {
    let raw = format!("{:?}", data_type);
    if raw.starts_with("Enum(") {
        return "Enum".to_string();
    }

    if let Some(inner) = raw.strip_prefix("Value(").and_then(|s| s.strip_suffix(')')) {
        match inner {
            "Bool" => "boolean".to_string(),
            "String" | "BinaryString" | "ProtectedString" | "Content" => "string".to_string(),
            "Int32" | "Int64" | "Float32" | "Float64" | "Double" => "number".to_string(),
            "Color3" | "Color3uint8" => "Color3".to_string(),
            "Vector2" | "Vector2int16" => "Vector2".to_string(),
            "Vector3" | "Vector3int16" => "Vector3".to_string(),
            "CFrame" => "CFrame".to_string(),
            "UDim" => "UDim".to_string(),
            "UDim2" => "UDim2".to_string(),
            "Ray" => "Ray".to_string(),
            "Rect" => "Rect".to_string(),
            "Font" => "Font".to_string(),
            "BrickColor" => "BrickColor".to_string(),
            "NumberRange" => "NumberRange".to_string(),
            "NumberSequence" => "NumberSequence".to_string(),
            "ColorSequence" => "ColorSequence".to_string(),
            "PhysicalProperties" => "PhysicalProperties".to_string(),
            "Ref" | "SharedString" => "Instance".to_string(),
            "Attributes" => "Attributes".to_string(),
            "Tags" => "Tags".to_string(),
            other => other.to_string(),
        }
    } else {
        raw
    }
}

impl ReflectionEngine {
    pub fn get_full_schema(
        class_name: &str,
        set_props: &BTreeMap<String, serde_yaml::Value>,
        all: bool,
    ) -> Value {
        Self::get_full_schema_for_path(class_name, set_props, all, None)
    }

    pub fn get_full_schema_for_path(
        class_name: &str,
        set_props: &BTreeMap<String, serde_yaml::Value>,
        all: bool,
        dir_path: Option<&Path>,
    ) -> Value {
        let db_opt = get_database().ok();
        let mut properties_map = Map::new();

        let (auto_name, auto_parent, auto_source) = if let Some(path) = dir_path {
            let name = path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "Root".to_string());
            let parent = path
                .parent()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "game".to_string());

            let init_path = path.join("init.luau");
            let source = if init_path.exists() {
                fs::read_to_string(init_path).ok()
            } else {
                None
            };

            (Some(name), Some(parent), source)
        } else {
            (None, None, None)
        };

        if let Some(db) = db_opt {
            let mut current_class_name = Some(class_name);
            while let Some(c_name) = current_class_name {
                if let Some(class_descriptor) = db.classes.get(c_name) {
                    for (prop_name, prop_descriptor) in &class_descriptor.properties {
                        let key_str: &str = prop_name;

                        if properties_map.contains_key(key_str) {
                            continue;
                        }

                        let is_hidden_or_internal = prop_descriptor.tags.contains(&PropertyTag::Hidden)
                            || prop_descriptor.tags.contains(&PropertyTag::NotBrowsable)
                            || prop_descriptor.tags.contains(&PropertyTag::Deprecated);

                        if !all && is_hidden_or_internal {
                            continue;
                        }

                        let is_locked = prop_descriptor.tags.contains(&PropertyTag::ReadOnly);

                        let mut tags_vec: Vec<String> = Vec::new();
                        for tag in prop_descriptor.tags.iter() {
                            tags_vec.push(format!("{:?}", tag));
                        }

                        let datatype_str = clean_type_name(&prop_descriptor.data_type);
                        let category_str = "Data".to_string();

                        let is_edited = set_props.contains_key(key_str);

                        let prop_value = if is_edited {
                            let yaml_val = &set_props[key_str];
                            serde_json::to_value(yaml_val).unwrap_or(Value::Null)
                        } else if key_str == "Name" && auto_name.is_some() {
                            Value::String(auto_name.clone().unwrap())
                        } else if key_str == "Parent" && auto_parent.is_some() {
                            Value::String(auto_parent.clone().unwrap())
                        } else if key_str == "Source" && auto_source.is_some() {
                            Value::String(auto_source.clone().unwrap())
                        } else {
                            Value::String("Default".to_string())
                        };

                        let prop_info = json!({
                            "type": datatype_str,
                            "category": category_str,
                            "value": prop_value,
                            "edited": is_edited,
                            "locked": is_locked,
                            "tags": tags_vec,
                        });

                        properties_map.insert(key_str.to_string(), prop_info);
                    }

                    current_class_name = class_descriptor.superclass.as_deref();
                } else {
                    break;
                }
            }
        }

        for (k, v) in set_props {
            if !properties_map.contains_key(k) {
                let prop_value = serde_json::to_value(v).unwrap_or(Value::Null);
                properties_map.insert(
                    k.clone(),
                    json!({
                        "type": "Custom",
                        "category": "Data",
                        "value": prop_value,
                        "edited": true,
                        "locked": false,
                        "tags": Vec::<String>::new()
                    }),
                );
            }
        }

        json!({
            "ClassName": class_name,
            "Properties": properties_map
        })
    }
}

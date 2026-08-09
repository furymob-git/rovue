use rbx_reflection_database::get as get_database;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

pub struct ReflectionEngine;

impl ReflectionEngine {
    pub fn get_full_schema(
        class_name: &str,
        set_props: &BTreeMap<String, serde_yaml::Value>,
    ) -> Value {
        let db = get_database();
        let mut properties_map = Map::new();

        let mut current_class_name = Some(class_name);
        while let Some(c_name) = current_class_name {
            if let Some(class_descriptor) = db.classes.get(c_name) {
                for (prop_name, prop_descriptor) in &class_descriptor.properties {
                    if properties_map.contains_key(prop_name.as_ref()) {
                        continue;
                    }

                    let datatype_str = match &prop_descriptor.data_type {
                        rbx_reflection::PropertyType::Primitive(prim) => format!("{:?}", prim),
                        rbx_reflection::PropertyType::Enum(enum_name) => {
                            format!("Enum.{}", enum_name)
                        }
                        _ => "Variant".to_string(),
                    };

                    let category_str = prop_descriptor
                        .category
                        .as_deref()
                        .unwrap_or("Data")
                        .to_string();

                    let is_edited = set_props.contains_key(prop_name.as_ref());

                    let prop_value = if is_edited {
                        let yaml_val = &set_props[prop_name.as_ref()];
                        serde_json::to_value(yaml_val).unwrap_or(Value::Null)
                    } else {
                        Value::String("Default".to_string())
                    };

                    let prop_info = json!({
                        "type": datatype_str,
                        "category": category_str,
                        "value": prop_value,
                        "edited": is_edited,
                    });

                    properties_map.insert(prop_name.to_string(), prop_info);
                }

                current_class_name = class_descriptor.superclass.as_deref();
            } else {
                break;
            }
        }

        // Include any user properties set in meta.yaml that might not be in reflection DB
        for (k, v) in set_props {
            if !properties_map.contains_key(k) {
                let prop_value = serde_json::to_value(v).unwrap_or(Value::Null);
                properties_map.insert(
                    k.clone(),
                    json!({
                        "type": "Custom",
                        "category": "Data",
                        "value": prop_value,
                        "edited": true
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

use rbx_reflection::{ClassTag, PropertyTag};
use rbx_reflection_database::get as get_database;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

pub struct ReflectionEngine;

const FILTERED_PROPERTIES: &[&str] = &[
    "UniqueId",
    "Sandboxed",
    "PredictionMode",
    "Capabilities",
    "IsInSandbox",
    "Source",
    "AttributesReplicate",
    "AttributesSerialize",
    "Disabled",
];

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

/// Extract all floats from a Debug string (e.g. "Color3 { r: 0.5, g: 0.3, b: 0.1 }" -> [0.5, 0.3, 0.1])
fn extract_floats(s: &str) -> Vec<f64> {
    let mut floats = Vec::new();
    for part in s.split(|c: char| !c.is_ascii_digit() && c != '.' && c != '-') {
        let trimmed = part.trim();
        if !trimmed.is_empty() {
            if let Ok(f) = trimmed.parse::<f64>() {
                floats.push(f);
            }
        }
    }
    floats
}

/// Extract a quoted string value from Debug output (e.g. `family: "rbxasset://..."` -> "rbxasset://...")
fn extract_quoted(s: &str, key: &str) -> Option<String> {
    let pattern = format!("{}: \"", key);
    if let Some(start) = s.find(&pattern) {
        let after = &s[start + pattern.len()..];
        if let Some(end) = after.find('"') {
            return Some(after[..end].to_string());
        }
    }
    None
}

pub fn parse_variant_debug_to_json(var: &impl std::fmt::Debug) -> Value {
    parse_variant_debug_to_json_with_enum(var, None)
}

pub fn parse_variant_debug_to_json_with_enum(
    var: &impl std::fmt::Debug,
    enum_name: Option<&str>,
) -> Value {
    let s = format!("{:?}", var);

    // Bool(true/false)
    if let Some(inner) = s
        .strip_prefix("Bool(")
        .and_then(|str| str.strip_suffix(')'))
    {
        return Value::Bool(inner.trim() == "true");
    }

    // Int32(N) / Int64(N)
    for prefix in &["Int32(", "Int64("] {
        if let Some(inner) = s.strip_prefix(prefix).and_then(|str| str.strip_suffix(')')) {
            if let Ok(i) = inner.trim().parse::<i64>() {
                return Value::Number(i.into());
            }
        }
    }

    // Float32(N) / Float64(N)
    for prefix in &["Float32(", "Float64("] {
        if let Some(inner) = s.strip_prefix(prefix).and_then(|str| str.strip_suffix(')')) {
            if let Ok(f) = inner.trim().parse::<f64>() {
                return serde_json::Number::from_f64(f)
                    .map(Value::Number)
                    .unwrap_or(json!(f));
            }
        }
    }

    // String("...")
    if let Some(inner) = s
        .strip_prefix("String(\"")
        .and_then(|str| str.strip_suffix("\")"))
    {
        return Value::String(inner.to_string());
    }

    // Color3(Color3 { r: R, g: G, b: B }) -> "#RRGGBB" (hex string)
    if s.starts_with("Color3(") {
        let floats = extract_floats(&s);
        if floats.len() >= 3 {
            let r = (floats[0] * 255.0).round() as u8;
            let g = (floats[1] * 255.0).round() as u8;
            let b = (floats[2] * 255.0).round() as u8;
            return Value::String(format!("#{:02X}{:02X}{:02X}", r, g, b));
        }
    }

    // Vector2(Vector2 { x: X, y: Y }) -> "X, Y"
    if s.starts_with("Vector2(") {
        let floats = extract_floats(&s);
        if floats.len() >= 2 {
            return Value::String(format!("{}, {}", floats[0], floats[1]));
        }
    }

    // Vector3(Vector3 { x: X, y: Y, z: Z }) -> "X, Y, Z"
    if s.starts_with("Vector3(") {
        let floats = extract_floats(&s);
        if floats.len() >= 3 {
            return Value::String(format!("{}, {}, {}", floats[0], floats[1], floats[2]));
        }
    }

    // UDim2(UDim2 { x: UDim { scale: SX, offset: OX }, y: UDim { scale: SY, offset: OY } })
    // -> "{SX, OX}, {SY, OY}"
    if s.starts_with("UDim2(") {
        let floats = extract_floats(&s);
        if floats.len() >= 4 {
            return Value::String(format!(
                "{{{}, {}}}, {{{}, {}}}",
                floats[0], floats[1] as i32, floats[2], floats[3] as i32
            ));
        }
    }

    // UDim(UDim { scale: S, offset: O }) -> "{S, O}"
    if s.starts_with("UDim(") && !s.starts_with("UDim2(") {
        let floats = extract_floats(&s);
        if floats.len() >= 2 {
            return Value::String(format!("{{{}, {}}}", floats[0], floats[1] as i32));
        }
    }

    // Rect(Rect { min: Vector2 { x: X1, y: Y1 }, max: Vector2 { x: X2, y: Y2 } })
    if s.starts_with("Rect(") {
        let floats = extract_floats(&s);
        if floats.len() >= 4 {
            return Value::String(format!(
                "{}, {}, {}, {}",
                floats[0], floats[1], floats[2], floats[3]
            ));
        }
    }

    // NumberRange(NumberRange { min: MIN, max: MAX })
    if s.starts_with("NumberRange(") {
        let floats = extract_floats(&s);
        if floats.len() >= 2 {
            return Value::String(format!("{}, {}", floats[0], floats[1]));
        }
    }

    // CFrame(...)
    if s.starts_with("CFrame(") {
        let floats = extract_floats(&s);
        return Value::String(
            floats
                .iter()
                .map(|f| f.to_string())
                .collect::<Vec<_>>()
                .join(", "),
        );
    }

    // Enum(Enum { value: N }) -> resolve to enum item name if possible
    if s.starts_with("Enum(") {
        let floats = extract_floats(&s);
        if let Some(&val) = floats.first() {
            let enum_val = val as u32;
            // Try to resolve enum name from database
            if let Some(e_name) = enum_name {
                if let Ok(db) = get_database() {
                    if let Some(enum_desc) = db.enums.get(e_name) {
                        if let Some((item_name, _)) =
                            enum_desc.items.iter().find(|(_, &v)| v == enum_val)
                        {
                            return Value::String(item_name.to_string());
                        }
                    }
                }
            }
            return Value::Number(enum_val.into());
        }
    }

    // Font(Font { family: "...", weight: W, style: S, ... })
    if s.starts_with("Font(") {
        let family = extract_quoted(&s, "family").unwrap_or_default();
        let weight = s
            .split("weight: ")
            .nth(1)
            .and_then(|s| s.split(',').next())
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|| "Regular".to_string());
        let style = s
            .split("style: ")
            .nth(1)
            .and_then(|s| s.split(',').next().or_else(|| s.split('}').next()))
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|| "Normal".to_string());
        return Value::String(format!("{}, {}, {}", family, weight, style));
    }

    // BrickColor(N)
    if let Some(inner) = s
        .strip_prefix("BrickColor(")
        .and_then(|str| str.strip_suffix(')'))
    {
        if let Ok(n) = inner.trim().parse::<u32>() {
            return Value::Number(n.into());
        }
        return Value::String(inner.to_string());
    }

    // Fallback: return raw Debug string
    Value::String(s)
}

// Auto-generated at build time from the Roblox API dump — zero hardcoding.
mod api_categories {
    include!(concat!(env!("OUT_DIR"), "/api_categories.rs"));
}

mod explorer_orders {
    include!(concat!(env!("OUT_DIR"), "/explorer_orders.rs"));
}

impl ReflectionEngine {
    /// Returns the Studio Explorer priority for a ClassName.
    pub fn explorer_order(class_name: &str) -> Option<i32> {
        explorer_orders::all().get(class_name).copied()
    }

    pub fn all_explorer_orders() -> std::collections::BTreeMap<String, i32> {
        explorer_orders::all()
            .into_iter()
            .map(|(class_name, order)| (class_name.to_string(), order))
            .collect()
    }

    /// Returns Roblox classes that can be created as instance folders.
    ///
    /// The reflection database is the source of truth shared by `mk` and the
    /// editor integrations, so the list cannot drift from CLI validation.
    pub fn get_creatable_classes() -> crate::Result<Vec<String>> {
        let db = get_database()
            .map_err(|error| crate::RovueError::ReflectionError(error.to_string()))?;

        let mut classes: Vec<String> = db
            .classes
            .values()
            .filter(|class| {
                !class.tags.contains(&ClassTag::NotCreatable)
                    && !class.tags.contains(&ClassTag::Service)
                    && !class.tags.contains(&ClassTag::Deprecated)
            })
            .map(|class| class.name.to_string())
            .collect();
        classes.sort();
        classes.dedup();
        Ok(classes)
    }

    pub fn is_valid_class_name(class_name: &str) -> bool {
        if let Ok(db) = get_database() {
            db.classes
                .keys()
                .any(|c| c.eq_ignore_ascii_case(class_name))
        } else {
            true
        }
    }

    pub fn validate_and_canonicalize_class_name(
        class_name: &str,
        force: bool,
    ) -> crate::Result<String> {
        if let Ok(db) = get_database() {
            if let Some((canonical, _)) = db
                .classes
                .iter()
                .find(|(c, _)| c.eq_ignore_ascii_case(class_name))
            {
                return Ok(canonical.to_string());
            }
        }
        if force {
            Ok(class_name.to_string())
        } else {
            Err(crate::RovueError::InvalidClassName(class_name.to_string()))
        }
    }

    pub fn get_valid_properties_for_class(class_name: &str) -> std::collections::HashSet<String> {
        let mut valid_props = std::collections::HashSet::new();
        if let Ok(db) = get_database() {
            let mut current_class = Some(class_name);
            while let Some(c_name) = current_class {
                if let Some(class_descriptor) = db.classes.get(c_name) {
                    for prop_name in class_descriptor.properties.keys() {
                        valid_props.insert(prop_name.to_string());
                    }
                    current_class = class_descriptor.superclass;
                } else {
                    break;
                }
            }
        }
        valid_props
    }

    pub fn validate_and_canonicalize_property(
        class_name: &str,
        key: &str,
        force: bool,
    ) -> crate::Result<String> {
        let valid_props = Self::get_valid_properties_for_class(class_name);
        if valid_props.is_empty() || force {
            return Ok(key.to_string());
        }
        if let Some(matched) = valid_props.iter().find(|p| p.eq_ignore_ascii_case(key)) {
            Ok(matched.to_string())
        } else {
            Err(crate::RovueError::InvalidProperty(
                key.to_string(),
                class_name.to_string(),
            ))
        }
    }

    pub fn purge_invalid_properties(
        class_name: &str,
        props: &mut BTreeMap<String, serde_yaml::Value>,
    ) {
        let valid_props = Self::get_valid_properties_for_class(class_name);
        if !valid_props.is_empty() {
            props.retain(|key, _| valid_props.iter().any(|p| p.eq_ignore_ascii_case(key)));
        }
    }

    pub fn get_property_type(class_name: &str, prop_name: &str) -> Option<String> {
        if let Ok(db) = get_database() {
            let mut current_class = Some(class_name);
            while let Some(c_name) = current_class {
                if let Some(class_descriptor) = db.classes.get(c_name) {
                    for (p_name, prop_descriptor) in &class_descriptor.properties {
                        if p_name.eq_ignore_ascii_case(prop_name) {
                            return Some(clean_type_name(&prop_descriptor.data_type));
                        }
                    }
                    current_class = class_descriptor.superclass;
                } else {
                    break;
                }
            }
        }
        None
    }

    pub fn resolve_dynamic_default_value(
        class_name: &str,
        prop_name: &str,
        prop_descriptor: &rbx_reflection::PropertyDescriptor,
        db: &rbx_reflection::ReflectionDatabase,
    ) -> Value {
        // Resolve the enum name if this property is an Enum type (needed for Debug parsing)
        let enum_name_opt = match &prop_descriptor.data_type {
            rbx_reflection::DataType::Enum(e) => Some(e.to_string()),
            _ => None,
        };

        // 1. Walk up the superclass hierarchy to find explicit default in default_properties
        let mut current_class_name = Some(class_name);
        while let Some(c_name) = current_class_name {
            if let Some(class_descriptor) = db.classes.get(c_name) {
                if let Some(default_var) = class_descriptor.default_properties.get(prop_name) {
                    return parse_variant_debug_to_json_with_enum(
                        default_var,
                        enum_name_opt.as_deref(),
                    );
                }
                current_class_name = class_descriptor.superclass;
            } else {
                break;
            }
        }

        // 2. Pure dynamic type fallback without hardcoded property names or class names
        match &prop_descriptor.data_type {
            rbx_reflection::DataType::Value(ptype) => match format!("{:?}", ptype).as_str() {
                "Bool" => Value::Bool(false),
                "Float32" | "Float64" | "Double" => {
                    Value::Number(serde_json::Number::from_f64(0.0).unwrap())
                }
                "Int32" | "Int64" => Value::Number(0.into()),
                "String" | "Content" | "ProtectedString" => Value::String("".to_string()),
                "Color3" | "Color3uint8" => Value::String("255, 255, 255".to_string()),
                "Vector2" => Value::String("0, 0".to_string()),
                "Vector3" => Value::String("0, 0, 0".to_string()),
                "UDim" => Value::String("{0, 0}".to_string()),
                "UDim2" => Value::String("{0, 0}, {0, 0}".to_string()),
                "CFrame" => Value::String("0, 0, 0, 0, 0, 0".to_string()),
                "Rect" => Value::String("0, 0, 0, 0".to_string()),
                "Font" => Value::String(
                    "rbxasset://fonts/families/Legacy.json, Regular, Normal".to_string(),
                ),
                _ => Value::String("".to_string()),
            },
            rbx_reflection::DataType::Enum(enum_name) => {
                if let Some(enum_desc) = db.enums.get(&**enum_name) {
                    if let Some((item_name, _)) = enum_desc
                        .items
                        .iter()
                        .find(|(_, &val)| val == 0)
                        .or_else(|| enum_desc.items.iter().next())
                    {
                        return Value::String(item_name.to_string());
                    }
                }
                Value::String("".to_string())
            }
            _ => Value::String("".to_string()),
        }
    }

    pub fn property_to_variant(
        class_name: &str,
        prop_name: &str,
        val: &serde_yaml::Value,
    ) -> Option<rbx_dom_weak::types::Variant> {
        use rbx_dom_weak::types::{
            Color3, Color3uint8, Enum, UDim, UDim2, Variant, Vector2, Vector3,
        };
        use rbx_reflection::DataType;

        if let Ok(db) = get_database() {
            let mut current_class = Some(class_name);
            while let Some(c_name) = current_class {
                if let Some(class_descriptor) = db.classes.get(c_name) {
                    for (p_name, prop_descriptor) in &class_descriptor.properties {
                        if p_name.eq_ignore_ascii_case(prop_name) {
                            match &prop_descriptor.data_type {
                                DataType::Value(ptype) => match format!("{:?}", ptype).as_str() {
                                    "Float32" => {
                                        let num = match val {
                                            serde_yaml::Value::Number(n) => n.as_f64()? as f32,
                                            serde_yaml::Value::String(s) => {
                                                s.parse::<f32>().ok()?
                                            }
                                            _ => return None,
                                        };
                                        return Some(Variant::Float32(num));
                                    }
                                    "Float64" => {
                                        let num = match val {
                                            serde_yaml::Value::Number(n) => n.as_f64()?,
                                            serde_yaml::Value::String(s) => {
                                                s.parse::<f64>().ok()?
                                            }
                                            _ => return None,
                                        };
                                        return Some(Variant::Float64(num));
                                    }
                                    "Int32" => {
                                        let num = match val {
                                            serde_yaml::Value::Number(n) => n.as_i64()? as i32,
                                            serde_yaml::Value::String(s) => {
                                                s.parse::<i32>().ok()?
                                            }
                                            _ => return None,
                                        };
                                        return Some(Variant::Int32(num));
                                    }
                                    "Int64" => {
                                        let num = match val {
                                            serde_yaml::Value::Number(n) => n.as_i64()?,
                                            serde_yaml::Value::String(s) => {
                                                s.parse::<i64>().ok()?
                                            }
                                            _ => return None,
                                        };
                                        return Some(Variant::Int64(num));
                                    }
                                    "Bool" => {
                                        let b = match val {
                                            serde_yaml::Value::Bool(b) => *b,
                                            serde_yaml::Value::String(s) => {
                                                s.eq_ignore_ascii_case("true") || s == "1"
                                            }
                                            _ => return None,
                                        };
                                        return Some(Variant::Bool(b));
                                    }
                                    "String" | "Content" | "ProtectedString" => {
                                        let s = match val {
                                            serde_yaml::Value::String(s) => s.clone(),
                                            _ => serde_json::to_string(val).unwrap_or_default(),
                                        };
                                        return Some(Variant::String(s));
                                    }
                                    "Color3" => {
                                        if let serde_yaml::Value::String(s) = val {
                                            if let Ok(c) = parse_color3_components(s) {
                                                return Some(Variant::Color3(Color3::new(
                                                    c.0, c.1, c.2,
                                                )));
                                            }
                                        }
                                    }
                                    "Color3uint8" => {
                                        if let serde_yaml::Value::String(s) = val {
                                            if let Ok(c) = parse_color3_bytes(s) {
                                                return Some(Variant::Color3uint8(
                                                    Color3uint8::new(c.0, c.1, c.2),
                                                ));
                                            }
                                        }
                                    }
                                    "Vector2" => {
                                        let nums = parse_number_seq(val)?;
                                        if nums.len() == 2 {
                                            return Some(Variant::Vector2(Vector2::new(
                                                nums[0], nums[1],
                                            )));
                                        }
                                    }
                                    "Vector3" => {
                                        let nums = parse_number_seq(val)?;
                                        if nums.len() == 3 {
                                            return Some(Variant::Vector3(Vector3::new(
                                                nums[0], nums[1], nums[2],
                                            )));
                                        }
                                    }
                                    "UDim" => {
                                        let nums = parse_number_seq(val)?;
                                        if nums.len() == 2 {
                                            return Some(Variant::UDim(UDim::new(
                                                nums[0],
                                                nums[1] as i32,
                                            )));
                                        }
                                    }
                                    "UDim2" => {
                                        let nums = parse_number_seq(val)?;
                                        if nums.len() == 4 {
                                            return Some(Variant::UDim2(UDim2::new(
                                                UDim::new(nums[0], nums[1] as i32),
                                                UDim::new(nums[2], nums[3] as i32),
                                            )));
                                        }
                                    }
                                    _ => {}
                                },
                                DataType::Enum(enum_name) => {
                                    if let Some(enum_desc) = db.enums.get(&**enum_name) {
                                        let str_val = match val {
                                            serde_yaml::Value::String(s) => s.as_str(),
                                            serde_yaml::Value::Number(n) => {
                                                if let Some(u) = n.as_u64() {
                                                    return Some(Variant::Enum(Enum::from_u32(
                                                        u as u32,
                                                    )));
                                                } else {
                                                    ""
                                                }
                                            }
                                            _ => "",
                                        };
                                        if !str_val.is_empty() {
                                            if let Some(&numeric_val) = enum_desc.items.get(str_val)
                                            {
                                                return Some(Variant::Enum(Enum::from_u32(
                                                    numeric_val,
                                                )));
                                            }
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    current_class = class_descriptor.superclass;
                } else {
                    break;
                }
            }
        }

        yaml_value_to_variant_fallback(val)
    }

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

                        let is_filtered_name = FILTERED_PROPERTIES.contains(&key_str);

                        let is_hidden_or_internal =
                            prop_descriptor.tags.contains(&PropertyTag::Hidden)
                                || prop_descriptor.tags.contains(&PropertyTag::NotBrowsable)
                                || prop_descriptor.tags.contains(&PropertyTag::Deprecated)
                                || is_filtered_name;

                        if !all && is_hidden_or_internal {
                            continue;
                        }

                        let is_locked = prop_descriptor.tags.contains(&PropertyTag::ReadOnly);

                        let mut tags_vec: Vec<String> = Vec::new();
                        for tag in prop_descriptor.tags.iter() {
                            tags_vec.push(format!("{:?}", tag));
                        }

                        let datatype_str = clean_type_name(&prop_descriptor.data_type);
                        let category_str = api_categories::lookup_category(class_name, key_str);

                        let is_edited = set_props.contains_key(key_str);

                        let prop_value = if is_edited {
                            let yaml_val = &set_props[key_str];
                            serde_json::to_value(yaml_val).unwrap_or(Value::Null)
                        } else if key_str == "Enabled"
                            && matches!(class_name, "Script" | "LocalScript" | "ModuleScript")
                        {
                            // Studio-created scripts are enabled unless the project
                            // explicitly stores another value in meta.yaml.
                            Value::Bool(true)
                        } else if key_str == "Name" && auto_name.is_some() {
                            Value::String(auto_name.clone().unwrap())
                        } else if key_str == "ClassName" {
                            Value::String(class_name.to_string())
                        } else if key_str == "Parent" && auto_parent.is_some() {
                            Value::String(auto_parent.clone().unwrap())
                        } else if key_str == "Source" && auto_source.is_some() {
                            Value::String(auto_source.clone().unwrap())
                        } else {
                            Self::resolve_dynamic_default_value(
                                class_name,
                                key_str,
                                prop_descriptor,
                                db,
                            )
                        };

                        let enum_options = match &prop_descriptor.data_type {
                            rbx_reflection::DataType::Enum(enum_name) => {
                                let mut options = db
                                    .enums
                                    .get(&**enum_name)
                                    .map(|descriptor| {
                                        descriptor
                                            .items
                                            .keys()
                                            .map(|item| item.to_string())
                                            .collect::<Vec<_>>()
                                    })
                                    .unwrap_or_default();
                                options.sort();
                                options
                            }
                            _ => Vec::new(),
                        };

                        let prop_info = json!({
                            "type": datatype_str,
                            "category": category_str,
                            "value": prop_value,
                            "edited": is_edited,
                            "locked": is_locked,
                            "tags": tags_vec,
                            "options": enum_options,
                        });

                        properties_map.insert(key_str.to_string(), prop_info);
                    }

                    current_class_name = class_descriptor.superclass;
                } else {
                    break;
                }
            }
        }

        for (k, v) in set_props {
            if !properties_map.contains_key(k) {
                let prop_value = serde_json::to_value(v).unwrap_or(Value::Null);
                let cat = api_categories::lookup_category(class_name, k);
                properties_map.insert(
                    k.clone(),
                    json!({
                        "type": "Custom",
                        "category": cat,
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

pub fn yaml_value_to_variant_fallback(
    val: &serde_yaml::Value,
) -> Option<rbx_dom_weak::types::Variant> {
    use rbx_dom_weak::types::Variant;
    match val {
        serde_yaml::Value::Bool(b) => Some(Variant::Bool(*b)),
        serde_yaml::Value::Number(n) => n
            .as_i64()
            .map(Variant::Int64)
            .or_else(|| n.as_f64().map(Variant::Float64)),
        serde_yaml::Value::String(s) => Some(Variant::String(s.clone())),
        serde_yaml::Value::Sequence(seq) => {
            let float_vec: Vec<f32> = seq
                .iter()
                .filter_map(|v| match v {
                    serde_yaml::Value::Number(n) => n.as_f64().map(|f| f as f32),
                    _ => None,
                })
                .collect();
            if float_vec.len() == 2 {
                Some(Variant::Vector2(rbx_dom_weak::types::Vector2::new(
                    float_vec[0],
                    float_vec[1],
                )))
            } else if float_vec.len() == 3 {
                Some(Variant::Vector3(rbx_dom_weak::types::Vector3::new(
                    float_vec[0],
                    float_vec[1],
                    float_vec[2],
                )))
            } else if float_vec.len() == 4 {
                Some(Variant::UDim2(rbx_dom_weak::types::UDim2::new(
                    rbx_dom_weak::types::UDim::new(float_vec[0], float_vec[1] as i32),
                    rbx_dom_weak::types::UDim::new(float_vec[2], float_vec[3] as i32),
                )))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn parse_number_seq(val: &serde_yaml::Value) -> Option<Vec<f32>> {
    match val {
        serde_yaml::Value::Sequence(seq) => {
            let res: Option<Vec<f32>> = seq
                .iter()
                .map(|v| match v {
                    serde_yaml::Value::Number(n) => n.as_f64().map(|f| f as f32),
                    serde_yaml::Value::String(s) => s.parse::<f32>().ok(),
                    _ => None,
                })
                .collect();
            res
        }
        serde_yaml::Value::String(s) => {
            let parts: Vec<&str> = s.split(',').map(|p| p.trim()).collect();
            let res: Option<Vec<f32>> = parts.iter().map(|p| p.parse::<f32>().ok()).collect();
            res
        }
        _ => None,
    }
}

fn parse_color3_bytes(s: &str) -> Result<(u8, u8, u8), ()> {
    let hex_str = s.trim_start_matches('#').trim();
    if hex_str.len() == 6 && hex_str.chars().all(|c| c.is_ascii_hexdigit()) {
        let r = u8::from_str_radix(&hex_str[0..2], 16).map_err(|_| ())?;
        let g = u8::from_str_radix(&hex_str[2..4], 16).map_err(|_| ())?;
        let b = u8::from_str_radix(&hex_str[4..6], 16).map_err(|_| ())?;
        Ok((r, g, b))
    } else if s.contains(',') {
        let parts: Vec<&str> = s.split(',').map(|p| p.trim()).collect();
        if parts.len() == 3 {
            if let (Ok(r), Ok(g), Ok(b)) = (
                parts[0].parse::<u8>(),
                parts[1].parse::<u8>(),
                parts[2].parse::<u8>(),
            ) {
                return Ok((r, g, b));
            }
        }
        Err(())
    } else {
        Err(())
    }
}

fn parse_color3_components(s: &str) -> Result<(f32, f32, f32), ()> {
    if let Ok((r, g, b)) = parse_color3_bytes(s) {
        Ok((r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0))
    } else if s.contains(',') {
        let parts: Vec<&str> = s.split(',').map(|p| p.trim()).collect();
        if parts.len() == 3 {
            if let (Ok(r), Ok(g), Ok(b)) = (
                parts[0].parse::<f32>(),
                parts[1].parse::<f32>(),
                parts[2].parse::<f32>(),
            ) {
                return Ok((r, g, b));
            }
        }
        Err(())
    } else {
        Err(())
    }
}

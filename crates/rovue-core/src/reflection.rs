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

fn editor_for_type(type_name: &str) -> &'static str {
    match type_name {
        "boolean" => "boolean",
        "number" => "number",
        "Color3" => "color",
        "Enum" => "enum",
        "ContentId" => "content",
        "Vector2" | "Vector2int16" => "vector2",
        "Vector3" | "Vector3int16" => "vector3",
        "UDim" => "udim",
        "UDim2" => "udim2",
        "CFrame" | "OptionalCFrame" => "cframe",
        "Region3" | "Region3int16" => "region3",
        "NetAssetRef" => "content",
        "MaterialColors" | "SecurityCapabilities" | "UniqueId" => "opaque",
        "NumberRange" => "number-range",
        "NumberSequence" => "number-sequence",
        "ColorSequence" => "color-sequence",
        "Rect" => "rect",
        "Ray" => "ray",
        "Faces" | "Axes" => "flags",
        "Font" => "font",
        "PhysicalProperties" => "physical-properties",
        "Instance" => "instance",
        "BinaryString" | "SharedString" => "opaque",
        _ => "text",
    }
}

fn clean_type_name(data_type: &impl std::fmt::Debug) -> String {
    let raw = format!("{:?}", data_type);
    if raw.starts_with("Enum(") {
        return "Enum".to_string();
    }

    if let Some(inner) = raw.strip_prefix("Value(").and_then(|s| s.strip_suffix(')')) {
        match inner {
            "Bool" => "boolean".to_string(),
            "String" | "ProtectedString" => "string".to_string(),
            "BinaryString" => "BinaryString".to_string(),
            "Content" | "ContentId" => "ContentId".to_string(),
            "Int32" | "Int64" | "Float32" | "Float64" | "Double" => "number".to_string(),
            "Color3" | "Color3uint8" => "Color3".to_string(),
            "Vector2" | "Vector2int16" => "Vector2".to_string(),
            "Vector3" | "Vector3int16" => "Vector3".to_string(),
            "CFrame" => "CFrame".to_string(),
            "OptionalCFrame" => "OptionalCFrame".to_string(),
            "Region3" => "Region3".to_string(),
            "Region3int16" => "Region3int16".to_string(),
            "UDim" => "UDim".to_string(),
            "UDim2" => "UDim2".to_string(),
            "Ray" => "Ray".to_string(),
            "Rect" => "Rect".to_string(),
            "Faces" => "Faces".to_string(),
            "Axes" => "Axes".to_string(),
            "Font" => "Font".to_string(),
            "BrickColor" => "BrickColor".to_string(),
            "NumberRange" => "NumberRange".to_string(),
            "NumberSequence" => "NumberSequence".to_string(),
            "ColorSequence" => "ColorSequence".to_string(),
            "PhysicalProperties" => "PhysicalProperties".to_string(),
            "NetAssetRef" => "NetAssetRef".to_string(),
            "MaterialColors" => "MaterialColors".to_string(),
            "SecurityCapabilities" => "SecurityCapabilities".to_string(),
            "UniqueId" => "UniqueId".to_string(),
            "Ref" => "Instance".to_string(),
            "SharedString" => "SharedString".to_string(),
            "Attributes" => "Attributes".to_string(),
            "Tags" => "Tags".to_string(),
            other => other.to_string(),
        }
    } else {
        raw
    }
}

/// Extract numeric tokens without accidentally reading the `3` in `Color3`
/// or the digits in a type name. Scientific notation is supported.
fn extract_floats(s: &str) -> Vec<f64> {
    let chars: Vec<char> = s.chars().collect();
    let mut values = Vec::new();
    let mut index = 0;

    while index < chars.len() {
        let current = chars[index];
        let starts_number = current.is_ascii_digit()
            || (matches!(current, '-' | '+')
                && chars
                    .get(index + 1)
                    .is_some_and(|next| next.is_ascii_digit() || *next == '.'))
            || (current == '.'
                && chars
                    .get(index + 1)
                    .is_some_and(|next| next.is_ascii_digit()));

        if !starts_number {
            index += 1;
            continue;
        }

        if index > 0 && chars[index - 1].is_ascii_alphabetic() {
            index += 1;
            continue;
        }

        let start = index;
        index += 1;
        while index < chars.len()
            && (chars[index].is_ascii_digit()
                || matches!(chars[index], '.' | 'e' | 'E' | '+' | '-'))
        {
            index += 1;
        }

        let token: String = chars[start..index].iter().collect();
        if let Ok(value) = token.parse::<f64>() {
            values.push(value);
        }
    }

    values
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

/// Normalize Content/ContentId/Ref debug output to a storage-safe string.
/// Empty Roblox content and empty references are represented by an empty string,
/// never by the dependency's debug representation.
fn looks_like_debug_value(value: &str) -> bool {
    [
        "Content(",
        "ContentId(",
        "Ref(",
        "Color3(",
        "Color3uint8(",
        "Vector2(",
        "Vector2int16(",
        "Vector3(",
        "Vector3int16(",
        "UDim(",
        "UDim2(",
        "CFrame(",
        "OptionalCFrame(",
        "Rect(",
        "Ray(",
        "Region3(",
        "NumberRange(",
        "NumberSequence {",
        "ColorSequence {",
        "PhysicalProperties(",
        "Faces(",
        "Axes(",
        "Font(",
        "BrickColor(",
    ]
    .iter()
    .any(|prefix| value.starts_with(prefix))
}

fn extract_named_float(s: &str, key: &str) -> Option<f64> {
    let marker = format!("{}: ", key);
    let start = s.find(&marker)? + marker.len();
    let token = s[start..]
        .split([',', '}'])
        .next()?
        .trim()
        .trim_matches('"');
    match token.to_ascii_lowercase().as_str() {
        "inf" | "+inf" | "infinity" | "+infinity" => Some(f64::INFINITY),
        "-inf" | "-infinity" => Some(f64::NEG_INFINITY),
        _ => token.parse::<f64>().ok(),
    }
}

fn format_debug_float(value: f64) -> String {
    if value == f64::INFINITY {
        "Infinity".to_string()
    } else if value == f64::NEG_INFINITY {
        "-Infinity".to_string()
    } else {
        value.to_string()
    }
}

fn extract_content_value(s: &str) -> Option<String> {
    let is_content = s.starts_with("Content(")
        || s.starts_with("ContentId(")
        || s.starts_with("Ref(")
        || s.starts_with("BinaryString(")
        || s.starts_with("SharedString(");
    if !is_content {
        return None;
    }

    if s.contains("None") || s.contains("empty") {
        return Some(String::new());
    }

    for key in ["url", "uri", "value", "path"] {
        if let Some(value) = extract_quoted(s, key) {
            return Some(value);
        }
    }

    if let Some(start) = s.find('"') {
        if let Some(end) = s[start + 1..].find('"') {
            return Some(s[start + 1..start + 1 + end].to_string());
        }
    }

    if let Some(inner) = s
        .strip_prefix("ContentId(\"")
        .and_then(|value| value.strip_suffix("\")"))
    {
        return Some(inner.to_string());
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

    if let Some(content) = extract_content_value(&s) {
        return Value::String(content);
    }

    // Color3uint8 must be handled before Color3 because its debug values are
    // already bytes rather than 0..1 floats.
    if s.starts_with("Color3uint8(") {
        let values = extract_floats(&s);
        if values.len() >= 3 {
            return Value::String(format!(
                "#{:02X}{:02X}{:02X}",
                values[0].clamp(0.0, 255.0) as u8,
                values[1].clamp(0.0, 255.0) as u8,
                values[2].clamp(0.0, 255.0) as u8
            ));
        }
    }

    // Color3(Color3 { r: R, g: G, b: B }) -> "#RRGGBB" (hex string)
    if s.starts_with("Color3(") {
        let floats = extract_floats(&s);
        if floats.len() >= 3 {
            let r = (floats[0] * 255.0).round().clamp(0.0, 255.0) as u8;
            let g = (floats[1] * 255.0).round().clamp(0.0, 255.0) as u8;
            let b = (floats[2] * 255.0).round().clamp(0.0, 255.0) as u8;
            return Value::String(format!("#{:02X}{:02X}{:02X}", r, g, b));
        }
    }

    // Vector2(Vector2 { x: X, y: Y }) -> "X, Y"
    if s.starts_with("Vector2(") || s.starts_with("Vector2int16(") {
        if let (Some(x), Some(y)) = (extract_named_float(&s, "x"), extract_named_float(&s, "y")) {
            return Value::String(format!(
                "{}, {}",
                format_debug_float(x),
                format_debug_float(y)
            ));
        }
        let floats = extract_floats(&s);
        if floats.len() >= 2 {
            return Value::String(format!("{}, {}", floats[0], floats[1]));
        }
    }

    // Vector3(Vector3 { x: X, y: Y, z: Z }) -> "X, Y, Z"
    if s.starts_with("Vector3(") || s.starts_with("Vector3int16(") {
        if let (Some(x), Some(y), Some(z)) = (
            extract_named_float(&s, "x"),
            extract_named_float(&s, "y"),
            extract_named_float(&s, "z"),
        ) {
            return Value::String(format!(
                "{}, {}, {}",
                format_debug_float(x),
                format_debug_float(y),
                format_debug_float(z)
            ));
        }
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

    if s.starts_with("PhysicalProperties(") {
        if s.contains("Default") {
            return Value::String("Default".to_string());
        }
        let floats = extract_floats(&s);
        if floats.len() >= 5 {
            return Value::String(
                floats
                    .iter()
                    .take(5)
                    .map(|value| value.to_string())
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
        return Value::String("Default".to_string());
    } // NumberRange(NumberRange { min: MIN, max: MAX })
    if s.starts_with("NumberRange(") {
        let floats = extract_floats(&s);
        if floats.len() >= 2 {
            return Value::String(format!("{}, {}", floats[0], floats[1]));
        }
    }

    // Sequences are stored as canonical keypoint strings. The reflection
    // database debug output contains three numeric fields per number keypoint
    // and one time plus RGB components per color keypoint.
    if s.starts_with("NumberSequence") {
        let floats = extract_floats(&s);
        if floats.len() >= 3 && floats.len().is_multiple_of(3) {
            return Value::String(
                floats
                    .chunks(3)
                    .map(|point| format!("{} {} {}", point[0], point[1], point[2]))
                    .collect::<Vec<_>>()
                    .join("; "),
            );
        }
    }
    if s.starts_with("ColorSequence") {
        let floats = extract_floats(&s);
        if floats.len() >= 4 && floats.len().is_multiple_of(4) {
            return Value::String(
                floats
                    .chunks(4)
                    .map(|point| {
                        format!(
                            "{} #{:02X}{:02X}{:02X}",
                            point[0],
                            (point[1] * 255.0).round().clamp(0.0, 255.0) as u8,
                            (point[2] * 255.0).round().clamp(0.0, 255.0) as u8,
                            (point[3] * 255.0).round().clamp(0.0, 255.0) as u8
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("; "),
            );
        }
    }

    if s.starts_with("Region3(") || s.starts_with("Region3int16(") || s.starts_with("Ray(") {
        let floats = extract_floats(&s);
        if floats.len() >= 6 {
            return Value::String(
                floats
                    .iter()
                    .take(6)
                    .map(|f| f.to_string())
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
    }

    if s.starts_with("Faces(") || s.starts_with("Axes(") {
        return Value::String(
            s.trim_start_matches("Faces(")
                .trim_start_matches("Axes(")
                .trim_end_matches(')')
                .to_string(),
        );
    }

    // CFrame(...)
    // OptionalCFrame(None) is represented as null so it can be
    // round-tripped without exposing dependency debug text.
    if s.starts_with("OptionalCFrame(") {
        if s.contains("None") {
            return Value::Null;
        }
        let floats = extract_floats(&s);
        if floats.len() >= 12 {
            return Value::String(
                floats
                    .iter()
                    .take(12)
                    .map(|f| f.to_string())
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
    }
    if s.starts_with("CFrame(") {
        let floats = extract_floats(&s);
        return Value::String(
            floats
                .iter()
                .take(12)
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
    pub fn explorer_order(class_name: &str) -> Option<i32> {
        explorer_orders::all().get(class_name).copied()
    }

    pub fn all_explorer_orders() -> std::collections::BTreeMap<String, i32> {
        explorer_orders::all()
            .into_iter()
            .map(|(class_name, order)| (class_name.to_string(), order))
            .collect()
    }

    pub fn serializable_properties_map() -> std::collections::BTreeMap<String, Vec<String>> {
        let mut result = std::collections::BTreeMap::new();
        let Ok(db) = get_database() else {
            return result;
        };

        for (class_name, _) in &db.classes {
            let mut props = Vec::new();
            let mut current_class = Some(*class_name);
            while let Some(current) = current_class {
                if let Some(desc) = db.classes.get(current) {
                    for (prop_name, prop_desc) in &desc.properties {
                        if prop_desc.tags.contains(&PropertyTag::ReadOnly)
                            || prop_desc.tags.contains(&PropertyTag::NotScriptable)
                            || prop_desc.tags.contains(&PropertyTag::Hidden)
                        {
                            continue;
                        }
                        let prop_str: &str = prop_name.as_ref();
                        if FILTERED_PROPERTIES.contains(&prop_str) {
                            continue;
                        }
                        if prop_str == "Parent" || prop_str == "Name" || prop_str == "ClassName" {
                            continue;
                        }
                        if Self::is_shadowed_property(class_name, prop_str) {
                            continue;
                        }
                        props.push(prop_str.to_string());
                    }
                    current_class = desc.superclass;
                } else {
                    break;
                }
            }
            props.sort();
            props.dedup();
            if !props.is_empty() {
                result.insert(class_name.to_string(), props);
            }
        }

        result
    }

    pub fn is_shadowed_property(class_name: &str, prop_name: &str) -> bool {
        if Self::is_basepart_subclass(class_name) {
            let p = prop_name.to_ascii_lowercase();
            if p == "brickcolor" || p == "color3uint8" {
                return true;
            }
        }
        false
    }

    pub fn is_basepart_subclass(class_name: &str) -> bool {
        let Ok(db) = get_database() else {
            return false;
        };
        let mut current = Some(class_name);
        while let Some(c) = current {
            if c == "BasePart" {
                return true;
            }
            current = db.classes.get(c).and_then(|d| d.superclass);
        }
        false
    }

    pub fn audit_value_compatibility() -> crate::Result<Value> {
        let db = get_database()
            .map_err(|error| crate::RovueError::ReflectionError(error.to_string()))?;
        let mut type_counts: BTreeMap<String, usize> = BTreeMap::new();
        let mut issues = Vec::new();
        let mut property_count = 0usize;
        let mut defaults_count = 0usize;

        for (class_name, class_descriptor) in &db.classes {
            for (prop_name, prop_descriptor) in &class_descriptor.properties {
                property_count += 1;
                let type_name = clean_type_name(&prop_descriptor.data_type);
                *type_counts.entry(type_name.clone()).or_default() += 1;

                let mut current_class = Some(*class_name);
                let mut has_explicit_default = false;
                while let Some(current) = current_class {
                    if let Some(descriptor) = db.classes.get(current) {
                        if descriptor.default_properties.contains_key(prop_name) {
                            has_explicit_default = true;
                            break;
                        }
                        current_class = descriptor.superclass;
                    } else {
                        break;
                    }
                }

                if has_explicit_default {
                    defaults_count += 1;
                }

                let value =
                    Self::resolve_dynamic_default_value(class_name, prop_name, prop_descriptor, db);
                let editor = editor_for_type(&type_name);
                let status = if editor == "opaque" {
                    "opaque"
                } else if value.as_str().is_some_and(looks_like_debug_value) {
                    "raw-debug"
                } else if has_explicit_default {
                    "normalized"
                } else {
                    "dynamic-fallback"
                };

                if status == "raw-debug" {
                    issues.push(json!({
                        "class": class_name,
                        "property": prop_name,
                        "type": type_name,
                        "value": value,
                        "status": status,
                    }));
                }
            }
        }

        let type_summary = type_counts
            .into_iter()
            .map(|(name, count)| {
                (
                    name.clone(),
                    json!({
                        "properties": count,
                        "editor": editor_for_type(&name),
                    }),
                )
            })
            .collect::<Map<String, Value>>();

        Ok(json!({
            "classes": db.classes.len(),
            "properties": property_count,
            "explicitDefaults": defaults_count,
            "types": type_summary,
            "issues": issues,
        }))
    }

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
            let mut current_class = db
                .classes
                .keys()
                .find(|candidate| candidate.eq_ignore_ascii_case(class_name))
                .copied();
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

    /// Return the reflection database spelling for a property when it is known.
    /// Unknown properties are kept untouched so forward-compatible metadata can
    /// still be round-tripped.
    pub fn canonicalize_property_name(class_name: &str, key: &str) -> String {
        // Some API-dump versions contain case-only duplicates. Choose the
        // conventional Roblox spelling (an uppercase initial) deterministically
        // instead of relying on HashSet iteration order.
        let mut matches: Vec<String> = Self::get_valid_properties_for_class(class_name)
            .into_iter()
            .filter(|property| property.eq_ignore_ascii_case(key))
            .collect();
        matches.sort_by(|left, right| {
            let left_is_lowercase = left
                .chars()
                .next()
                .is_some_and(|character| character.is_ascii_lowercase());
            let right_is_lowercase = right
                .chars()
                .next()
                .is_some_and(|character| character.is_ascii_lowercase());
            left_is_lowercase
                .cmp(&right_is_lowercase)
                .then_with(|| left.cmp(right))
        });
        matches
            .into_iter()
            .next()
            .unwrap_or_else(|| key.to_string())
    }

    pub fn validate_and_canonicalize_property(
        class_name: &str,
        key: &str,
        force: bool,
    ) -> crate::Result<String> {
        let valid_props = Self::get_valid_properties_for_class(class_name);
        if valid_props.is_empty() || force {
            return Ok(Self::canonicalize_property_name(class_name, key));
        }
        if valid_props.iter().any(|p| p.eq_ignore_ascii_case(key)) {
            Ok(Self::canonicalize_property_name(class_name, key))
        } else {
            Err(crate::RovueError::InvalidProperty(
                key.to_string(),
                class_name.to_string(),
            ))
        }
    }

    /// Insert a property while removing case-only duplicates such as `enabled`
    /// next to the canonical Roblox key `Enabled`.
    pub fn upsert_property(
        class_name: &str,
        properties: &mut BTreeMap<String, serde_yaml::Value>,
        key: &str,
        value: serde_yaml::Value,
        force: bool,
    ) -> crate::Result<String> {
        let canonical_key = Self::validate_and_canonicalize_property(class_name, key, force)?;

        if Self::is_shadowed_property(class_name, &canonical_key) {
            properties.remove(&canonical_key);
            return Ok(canonical_key);
        }

        if canonical_key == "Color" && Self::is_basepart_subclass(class_name) {
            properties.remove("BrickColor");
            properties.remove("Color3uint8");
        }

        let duplicate_keys: Vec<String> = properties
            .keys()
            .filter(|existing| {
                existing.as_str() != canonical_key && existing.eq_ignore_ascii_case(&canonical_key)
            })
            .cloned()
            .collect();

        for duplicate_key in duplicate_keys {
            properties.remove(&duplicate_key);
        }
        properties.insert(canonical_key.clone(), value);
        Ok(canonical_key)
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

    /// Normalize Roblox's legacy script property name for the disk/protocol
    /// representation used by Rovue. Studio exposes `Enabled`, while some
    /// Changed payloads still report `Disabled`.
    pub fn normalize_script_property(
        class_name: &str,
        key: &str,
        value: &Value,
    ) -> (String, Value) {
        let is_script = matches!(class_name, "Script" | "LocalScript" | "ModuleScript");
        if !is_script || !key.eq_ignore_ascii_case("Disabled") {
            return (key.to_string(), value.clone());
        }

        let normalized_value = match value {
            Value::Bool(disabled) => Value::Bool(!disabled),
            Value::String(text) if text.eq_ignore_ascii_case("true") => Value::Bool(false),
            Value::String(text) if text.eq_ignore_ascii_case("false") => Value::Bool(true),
            _ => value.clone(),
        };
        ("Enabled".to_string(), normalized_value)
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
        let enum_name_opt = match &prop_descriptor.data_type {
            rbx_reflection::DataType::Enum(e) => Some(e.to_string()),
            _ => None,
        };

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

        match &prop_descriptor.data_type {
            rbx_reflection::DataType::Value(ptype) => match format!("{:?}", ptype).as_str() {
                "Bool" => Value::Bool(false),
                "Float32" | "Float64" | "Double" => {
                    Value::Number(serde_json::Number::from_f64(0.0).unwrap())
                }
                "Int32" | "Int64" => Value::Number(0.into()),
                "String" | "Content" | "ContentId" | "ProtectedString" => {
                    Value::String(String::new())
                }
                "Color3" | "Color3uint8" => Value::String("#FFFFFF".to_string()),
                "Vector2" => Value::String("0, 0".to_string()),
                "Vector3" => Value::String("0, 0, 0".to_string()),
                "UDim" => Value::String("{0, 0}".to_string()),
                "UDim2" => Value::String("{0, 0}, {0, 0}".to_string()),
                "CFrame" | "OptionalCFrame" => {
                    Value::String("0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1".to_string())
                }
                "Rect" => Value::String("0, 0, 0, 0".to_string()),
                "Ray" => Value::String("0, 0, 0, 0, 0, 0".to_string()),
                "Region3" | "Region3int16" => Value::String("0, 0, 0, 0, 0, 0".to_string()),
                "Font" => Value::String(
                    "rbxasset://fonts/families/Legacy.json, Regular, Normal".to_string(),
                ),
                "PhysicalProperties" => Value::String("Default".to_string()),
                _ => Value::String(String::new()),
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
                Value::String(String::new())
            }
            _ => Value::String(String::new()),
        }
    }

    pub fn property_to_variant(
        class_name: &str,
        prop_name: &str,
        val: &serde_yaml::Value,
    ) -> Option<rbx_dom_weak::types::Variant> {
        use rbx_dom_weak::types::{
            CFrame, Color3, Color3uint8, Content, CustomPhysicalProperties, Enum, Matrix3,
            NumberRange, PhysicalProperties, Ray, Region3, Region3int16, UDim, UDim2, Variant,
            Vector2, Vector2int16, Vector3, Vector3int16,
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
                                    "String" | "ProtectedString" => {
                                        let s = match val {
                                            serde_yaml::Value::String(s) => s.clone(),
                                            _ => serde_json::to_string(val).unwrap_or_default(),
                                        };
                                        return Some(Variant::String(s));
                                    }
                                    "Content" | "ContentId" => {
                                        let s = match val {
                                            serde_yaml::Value::String(s) => s.clone(),
                                            _ => serde_json::to_string(val).unwrap_or_default(),
                                        };
                                        return Some(Variant::Content(Content::from(s)));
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
                                    "Vector2int16" => {
                                        let nums = parse_number_seq(val)?;
                                        if nums.len() == 2 {
                                            return Some(Variant::Vector2int16(Vector2int16::new(
                                                nums[0] as i16,
                                                nums[1] as i16,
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
                                    "Vector3int16" => {
                                        let nums = parse_number_seq(val)?;
                                        if nums.len() == 3 {
                                            return Some(Variant::Vector3int16(Vector3int16::new(
                                                nums[0] as i16,
                                                nums[1] as i16,
                                                nums[2] as i16,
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
                                    "NumberRange" => {
                                        let nums = parse_number_seq(val)?;
                                        if nums.len() == 2 {
                                            return Some(Variant::NumberRange(NumberRange::new(
                                                nums[0], nums[1],
                                            )));
                                        }
                                    }
                                    "NumberSequence" => {
                                        if let Some(sequence) = parse_number_sequence_variant(val) {
                                            return Some(Variant::NumberSequence(sequence));
                                        }
                                    }
                                    "ColorSequence" => {
                                        if let Some(sequence) = parse_color_sequence_variant(val) {
                                            return Some(Variant::ColorSequence(sequence));
                                        }
                                    }
                                    "BrickColor" => {
                                        if let Some(brick_color) = parse_brick_color_variant(val) {
                                            return Some(Variant::BrickColor(brick_color));
                                        }
                                    }
                                    "Faces" => {
                                        if let Some(faces) = parse_faces_variant(val) {
                                            return Some(Variant::Faces(faces));
                                        }
                                    }
                                    "Axes" => {
                                        if let Some(axes) = parse_axes_variant(val) {
                                            return Some(Variant::Axes(axes));
                                        }
                                    }
                                    "Font" => {
                                        if let Some(font) = parse_font_variant(val) {
                                            return Some(Variant::Font(font));
                                        }
                                    }
                                    "PhysicalProperties" => {
                                        if let serde_yaml::Value::String(value) = val {
                                            if value.eq_ignore_ascii_case("default") {
                                                return Some(Variant::PhysicalProperties(
                                                    PhysicalProperties::Default,
                                                ));
                                            }
                                        }
                                        let nums = parse_number_seq(val)?;
                                        if nums.len() >= 5 {
                                            return Some(Variant::PhysicalProperties(
                                                CustomPhysicalProperties {
                                                    density: nums[0],
                                                    friction: nums[1],
                                                    elasticity: nums[2],
                                                    friction_weight: nums[3],
                                                    elasticity_weight: nums[4],
                                                }
                                                .into(),
                                            ));
                                        }
                                    }
                                    "Rect" => {
                                        let nums = parse_number_seq(val)?;
                                        if nums.len() == 4 {
                                            return Some(Variant::Rect(
                                                rbx_dom_weak::types::Rect::new(
                                                    Vector2::new(nums[0], nums[1]),
                                                    Vector2::new(nums[2], nums[3]),
                                                ),
                                            ));
                                        }
                                    }
                                    "Ray" => {
                                        let nums = parse_number_seq(val)?;
                                        if nums.len() == 6 {
                                            return Some(Variant::Ray(Ray::new(
                                                Vector3::new(nums[0], nums[1], nums[2]),
                                                Vector3::new(nums[3], nums[4], nums[5]),
                                            )));
                                        }
                                    }
                                    "Region3" => {
                                        let nums = parse_number_seq(val)?;
                                        if nums.len() == 6 {
                                            return Some(Variant::Region3(Region3::new(
                                                Vector3::new(nums[0], nums[1], nums[2]),
                                                Vector3::new(nums[3], nums[4], nums[5]),
                                            )));
                                        }
                                    }
                                    "Region3int16" => {
                                        let nums = parse_number_seq(val)?;
                                        if nums.len() == 6 {
                                            return Some(Variant::Region3int16(Region3int16::new(
                                                Vector3int16::new(
                                                    nums[0] as i16,
                                                    nums[1] as i16,
                                                    nums[2] as i16,
                                                ),
                                                Vector3int16::new(
                                                    nums[3] as i16,
                                                    nums[4] as i16,
                                                    nums[5] as i16,
                                                ),
                                            )));
                                        }
                                    }
                                    "CFrame" | "OptionalCFrame" => {
                                        let nums = parse_number_seq(val)?;
                                        let is_optional =
                                            format!("{:?}", ptype) == "OptionalCFrame";
                                        if nums.len() == 3 {
                                            let cframe = CFrame::new(
                                                Vector3::new(nums[0], nums[1], nums[2]),
                                                Matrix3::new(
                                                    Vector3::new(1.0, 0.0, 0.0),
                                                    Vector3::new(0.0, 1.0, 0.0),
                                                    Vector3::new(0.0, 0.0, 1.0),
                                                ),
                                            );
                                            return if is_optional {
                                                Some(Variant::OptionalCFrame(Some(cframe)))
                                            } else {
                                                Some(Variant::CFrame(cframe))
                                            };
                                        }
                                        if nums.len() == 12 {
                                            let cframe = CFrame::new(
                                                Vector3::new(nums[0], nums[1], nums[2]),
                                                Matrix3::new(
                                                    Vector3::new(nums[3], nums[4], nums[5]),
                                                    Vector3::new(nums[6], nums[7], nums[8]),
                                                    Vector3::new(nums[9], nums[10], nums[11]),
                                                ),
                                            );
                                            return if is_optional {
                                                Some(Variant::OptionalCFrame(Some(cframe)))
                                            } else {
                                                Some(Variant::CFrame(cframe))
                                            };
                                        }
                                        if is_optional && matches!(val, serde_yaml::Value::Null) {
                                            return Some(Variant::OptionalCFrame(None));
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
                                                }
                                                ""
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
                        let tags_vec: Vec<String> = prop_descriptor
                            .tags
                            .iter()
                            .map(|tag| format!("{:?}", tag))
                            .collect();
                        let datatype_str = clean_type_name(&prop_descriptor.data_type);
                        let category_str = api_categories::lookup_category(class_name, key_str);
                        let is_edited = set_props.contains_key(key_str);
                        let prop_value = if is_edited {
                            serde_json::to_value(&set_props[key_str]).unwrap_or(Value::Null)
                        } else if key_str == "Enabled"
                            && matches!(class_name, "Script" | "LocalScript" | "ModuleScript")
                        {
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

                        let editor = editor_for_type(&datatype_str);
                        let prop_info = json!({
                            "type": datatype_str,
                            "editor": editor,
                            "editable": !is_locked && editor != "opaque",
                            "readOnlyReason": if is_locked {
                                Some("Roblox marks this property as read-only")
                            } else if editor == "opaque" {
                                Some("Opaque Roblox value is preserved but not edited")
                            } else {
                                None::<&str>
                            },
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

        for (key, value) in set_props {
            if !properties_map.contains_key(key) {
                let prop_value = serde_json::to_value(value).unwrap_or(Value::Null);
                let cat = api_categories::lookup_category(class_name, key);
                properties_map.insert(
                    key.clone(),
                    json!({
                        "type": "Custom",
                        "editor": "text",
                        "editable": true,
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

fn normalized_structured_value(
    val: &serde_yaml::Value,
    type_name: &str,
) -> Option<serde_yaml::Value> {
    match val {
        serde_yaml::Value::String(input) => {
            crate::types::RobloxTypeParser::parse_value(type_name, input).ok()
        }
        _ => Some(val.clone()),
    }
}

fn yaml_f32(value: &serde_yaml::Value) -> Option<f32> {
    match value {
        serde_yaml::Value::Number(number) => number.as_f64().map(|value| value as f32),
        serde_yaml::Value::String(string) => string.parse::<f32>().ok(),
        _ => None,
    }
}

fn parse_number_sequence_variant(
    val: &serde_yaml::Value,
) -> Option<rbx_dom_weak::types::NumberSequence> {
    use rbx_dom_weak::types::{NumberSequence, NumberSequenceKeypoint};

    let value = normalized_structured_value(val, "NumberSequence")?;
    let keypoints = value.as_sequence()?;
    let keypoints = keypoints
        .iter()
        .map(|keypoint| {
            let values = keypoint.as_sequence()?;
            let time = yaml_f32(values.first()?)?;
            let item_value = yaml_f32(values.get(1)?)?;
            let envelope = values.get(2).and_then(yaml_f32).unwrap_or(0.0);
            Some(NumberSequenceKeypoint::new(time, item_value, envelope))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(NumberSequence { keypoints })
}

fn parse_color_sequence_variant(
    val: &serde_yaml::Value,
) -> Option<rbx_dom_weak::types::ColorSequence> {
    use rbx_dom_weak::types::{Color3, ColorSequence, ColorSequenceKeypoint};

    let value = normalized_structured_value(val, "ColorSequence")?;
    let keypoints = value.as_sequence()?;
    let keypoints = keypoints
        .iter()
        .map(|keypoint| {
            let values = keypoint.as_sequence()?;
            let time = yaml_f32(values.first()?)?;
            let color = values.get(1)?.as_str()?;
            let (red, green, blue) = parse_color3_components(color).ok()?;
            Some(ColorSequenceKeypoint::new(
                time,
                Color3::new(red, green, blue),
            ))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(ColorSequence { keypoints })
}

fn parse_brick_color_variant(val: &serde_yaml::Value) -> Option<rbx_dom_weak::types::BrickColor> {
    use rbx_dom_weak::types::BrickColor;

    match val {
        serde_yaml::Value::Number(number) => number
            .as_u64()
            .and_then(|value| BrickColor::from_number(value as u16)),
        serde_yaml::Value::String(name) => name
            .parse::<u16>()
            .ok()
            .and_then(BrickColor::from_number)
            .or_else(|| BrickColor::from_name(name.trim())),
        _ => None,
    }
}

fn parse_flags_value(val: &serde_yaml::Value) -> Vec<String> {
    match val {
        serde_yaml::Value::Sequence(values) => values
            .iter()
            .filter_map(|value| value.as_str().map(ToOwned::to_owned))
            .collect(),
        serde_yaml::Value::String(value) => value
            .trim()
            .trim_start_matches("Faces(")
            .trim_start_matches("Axes(")
            .trim_end_matches(')')
            .split(|character: char| character == ',' || character.is_whitespace())
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
            .collect(),
        _ => Vec::new(),
    }
}

fn parse_faces_variant(val: &serde_yaml::Value) -> Option<rbx_dom_weak::types::Faces> {
    use rbx_dom_weak::types::Faces;

    let mut bits = 0u8;
    for name in parse_flags_value(val) {
        bits |= match name.to_ascii_lowercase().as_str() {
            "right" => Faces::RIGHT.bits(),
            "top" => Faces::TOP.bits(),
            "back" => Faces::BACK.bits(),
            "left" => Faces::LEFT.bits(),
            "bottom" => Faces::BOTTOM.bits(),
            "front" => Faces::FRONT.bits(),
            _ => return None,
        };
    }
    Faces::from_bits(bits)
}

fn parse_axes_variant(val: &serde_yaml::Value) -> Option<rbx_dom_weak::types::Axes> {
    use rbx_dom_weak::types::Axes;

    let mut bits = 0u8;
    for name in parse_flags_value(val) {
        bits |= match name.to_ascii_uppercase().as_str() {
            "X" => Axes::X.bits(),
            "Y" => Axes::Y.bits(),
            "Z" => Axes::Z.bits(),
            _ => return None,
        };
    }
    Axes::from_bits(bits)
}

fn parse_font_variant(val: &serde_yaml::Value) -> Option<rbx_dom_weak::types::Font> {
    use rbx_dom_weak::types::{Font, FontStyle, FontWeight};

    let input = val.as_str()?;
    let mut parts = input.splitn(3, ',').map(str::trim);
    let family = parts.next()?.to_string();
    if family.is_empty() {
        return None;
    }
    let weight_name = parts.next().unwrap_or("Regular");
    let style_name = parts.next().unwrap_or("Normal");
    let weight = match weight_name.to_ascii_lowercase().as_str() {
        "thin" => FontWeight::Thin,
        "extralight" | "extra light" => FontWeight::ExtraLight,
        "light" => FontWeight::Light,
        "medium" => FontWeight::Medium,
        "semibold" | "semi bold" => FontWeight::SemiBold,
        "bold" => FontWeight::Bold,
        "extrabold" | "extra bold" => FontWeight::ExtraBold,
        "heavy" => FontWeight::Heavy,
        "regular" | "normal" => FontWeight::Regular,
        value => value.parse::<u16>().ok().and_then(FontWeight::from_u16)?,
    };
    let style = match style_name.to_ascii_lowercase().as_str() {
        "italic" => FontStyle::Italic,
        "normal" | "regular" => FontStyle::Normal,
        value => value.parse::<u8>().ok().and_then(FontStyle::from_u8)?,
    };
    Some(Font::new(&family, weight, style))
}

fn parse_float_token(value: &str) -> Option<f32> {
    match value.trim().to_ascii_lowercase().as_str() {
        "inf" | "+inf" | "infinity" | "+infinity" => Some(f32::INFINITY),
        "-inf" | "-infinity" => Some(f32::NEG_INFINITY),
        other => other.parse::<f32>().ok(),
    }
}

fn parse_number_seq(val: &serde_yaml::Value) -> Option<Vec<f32>> {
    match val {
        serde_yaml::Value::Sequence(seq) => {
            let res: Option<Vec<f32>> = seq
                .iter()
                .map(|value| match value {
                    serde_yaml::Value::Number(number) => number.as_f64().map(|f| f as f32),
                    serde_yaml::Value::String(string) => parse_float_token(string),
                    _ => None,
                })
                .collect();
            res
        }
        serde_yaml::Value::String(string) => {
            let cleaned = string.replace(&['[', ']', '(', ')', '{', '}'][..], "");
            let parts: Vec<&str> = cleaned
                .split(&[',', ' '][..])
                .filter(|part| !part.is_empty())
                .collect();
            parts.iter().map(|part| parse_float_token(part)).collect()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_serializable_properties_map_resolves_inheritance() {
        let map = ReflectionEngine::serializable_properties_map();

        // Part should contain its own properties (e.g. Shape) + BasePart properties (Anchored, CanCollide, Size, Color, etc.)
        let part_props = map.get("Part").expect("Part class should exist");
        assert!(
            part_props.contains(&"Shape".to_string()),
            "Part should have Shape"
        );
        assert!(
            part_props.contains(&"Anchored".to_string()),
            "Part should inherit Anchored from BasePart"
        );
        assert!(
            part_props.contains(&"CanCollide".to_string()),
            "Part should inherit CanCollide from BasePart"
        );
        assert!(
            part_props.contains(&"Size".to_string()),
            "Part should inherit Size from BasePart"
        );
        assert!(
            part_props.contains(&"Color".to_string()),
            "Part should inherit Color from BasePart"
        );
        assert!(
            !part_props.contains(&"BrickColor".to_string()),
            "Part should NOT have BrickColor (canonical Color is preferred)"
        );
        assert!(
            !part_props.contains(&"Color3uint8".to_string()),
            "Part should NOT have Color3uint8 (canonical Color is preferred)"
        );
        assert!(
            part_props.contains(&"Transparency".to_string()),
            "Part should inherit Transparency from BasePart"
        );
        assert!(
            part_props.contains(&"Material".to_string()),
            "Part should inherit Material from BasePart"
        );
        assert!(
            part_props.contains(&"CFrame".to_string()),
            "Part should inherit CFrame from BasePart"
        );
        assert!(
            part_props.contains(&"Archivable".to_string()),
            "Part should inherit Archivable from Instance"
        );

        // TextLabel should contain its own properties (Text, TextColor3, etc.) + GuiObject properties (Position, Size, BackgroundColor3, etc.)
        let text_label_props = map.get("TextLabel").expect("TextLabel class should exist");
        assert!(
            text_label_props.contains(&"Text".to_string()),
            "TextLabel should have Text"
        );
        assert!(
            text_label_props.contains(&"TextColor3".to_string()),
            "TextLabel should have TextColor3"
        );
        assert!(
            text_label_props.contains(&"Position".to_string()),
            "TextLabel should inherit Position from GuiObject"
        );
        assert!(
            text_label_props.contains(&"Size".to_string()),
            "TextLabel should inherit Size from GuiObject"
        );
        assert!(
            text_label_props.contains(&"BackgroundColor3".to_string()),
            "TextLabel should inherit BackgroundColor3 from GuiObject"
        );
    }
}

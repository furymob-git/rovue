use rbx_reflection::{ClassTag, PropertyKind, PropertySerialization, PropertyTag};
use rbx_reflection_database::get as get_database;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::Path;

use crate::studio_catalog::{ValueKind, FONT_STYLES, FONT_WEIGHTS};

pub struct ReflectionEngine;

/// Which Studio tab a schema describes.
///
/// The panel's two tabs do not show different properties: both list the
/// readable, non-deprecated, non-denied rows. They differ in arrangement —
/// General groups by category in the plugin's ranking, All is one flat
/// alphabetical section. Modelling that here keeps `--all` honest: it is
/// Studio's All tab, not a dump of rbx-dom's legacy aliases.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaTab {
    General,
    All,
}

/// What a generated schema includes.
#[derive(Debug, Clone, Copy)]
pub struct SchemaOptions {
    pub tab: SchemaTab,
    /// Include the rows Studio's panel hides: deprecated, unreadable, and
    /// deny-listed properties. Completion and validation want these.
    pub include_hidden: bool,
    /// Include rbx-dom properties the catalogue does not know, such as the
    /// XML serialization aliases (`siz`, `shap`). Debugging only.
    pub include_aliases: bool,
}

impl SchemaOptions {
    pub const GENERAL: Self = Self {
        tab: SchemaTab::General,
        include_hidden: false,
        include_aliases: false,
    };

    pub const ALL_TAB: Self = Self {
        tab: SchemaTab::All,
        include_hidden: false,
        include_aliases: false,
    };

    pub const EVERYTHING: Self = Self {
        tab: SchemaTab::All,
        include_hidden: true,
        include_aliases: true,
    };
}

/// Sorted and de-duplicated, the shape every property list reaches the plugin in.
fn dedup_sorted(mut values: Vec<String>) -> Vec<String> {
    values.sort();
    values.dedup();
    values
}

/// Sorted enum item names, e.g. for `Part.Shape`.
fn enum_options(db: &rbx_reflection::ReflectionDatabase, enum_name: &str) -> Vec<String> {
    enum_options_for(db, enum_name).unwrap_or_default()
}

fn enum_options_for(
    db: &rbx_reflection::ReflectionDatabase,
    enum_name: &str,
) -> Option<Vec<String>> {
    let descriptor = db.enums.get(enum_name)?;
    let mut options: Vec<String> = descriptor
        .items
        .keys()
        .map(|item| item.to_string())
        .collect();
    options.sort();
    Some(options)
}

/// Cap on the conflict rows the audit carries; `defaultConflictsTotal` still
/// reports how many there really are, so the JSON stays bounded.
const DEFAULT_CONFLICT_CAP: usize = 500;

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
        "string" => "text",
        "Color3" | "Color3uint8" => "color",
        "BrickColor" => "brick-color",
        "Enum" => "enum",
        "ContentId" | "NetAssetRef" => "content",
        "Vector2" | "Vector2int16" => "vector2",
        "Vector3" | "Vector3int16" => "vector3",
        "UDim" => "udim",
        "UDim2" => "udim2",
        "CFrame" | "OptionalCFrame" => "cframe",
        "Region3" | "Region3int16" => "region3",
        "MaterialColors"
        | "SecurityCapabilities"
        | "UniqueId"
        | "Path2DControlPoint"
        | "SystemAddress"
        | "BinaryString"
        | "SharedString"
        | "AssetContentMap" => "opaque",
        "NumberRange" => "number-range",
        "NumberSequence" => "number-sequence",
        "ColorSequence" => "color-sequence",
        "Rect" => "rect",
        "Ray" => "ray",
        "Faces" => "faces",
        "Axes" => "axes",
        "Font" => "font",
        "PhysicalProperties" => "physical-properties",
        "Instance" => "instance",
        "DateTime" => "date-time",
        "TweenInfo" => "tween-info",
        _ => "text",
    }
}

/// Properties Studio greys out (read-only) or never shows are not editable, so
/// they must not inflate the list of defaults still missing.
fn editor_is_locked_or_hidden(descriptor: &rbx_reflection::PropertyDescriptor) -> bool {
    [
        PropertyTag::ReadOnly,
        PropertyTag::Hidden,
        PropertyTag::NotBrowsable,
        PropertyTag::Deprecated,
    ]
    .iter()
    .any(|tag| descriptor.tags.contains(tag))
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

/// The integer after `key: ` in a `Debug` struct dump.
fn debug_field_i64(s: &str, key: &str) -> Option<i64> {
    let marker = format!("{key}: ");
    let start = s.find(&marker)? + marker.len();
    s[start..]
        .split([',', '}'])
        .next()?
        .trim()
        .parse::<i64>()
        .ok()
}

/// The first `[u8, u8, ...]` array in a `Debug` dump, which is how binary
/// handles spell their payload.
fn debug_byte_array(s: &str) -> Vec<u8> {
    let Some(open) = s.find('[') else {
        return Vec::new();
    };
    let Some(close) = s[open..].find(']') else {
        return Vec::new();
    };
    s[open + 1..open + close]
        .split(',')
        .filter_map(|part| part.trim().parse::<u8>().ok())
        .collect()
}

/// `12 bytes · 01 02 03 …`, or `Empty`.
fn describe_bytes(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return "Empty".to_string();
    }
    let preview = bytes
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02X}"))
        .collect::<Vec<_>>()
        .join(" ");
    if bytes.len() > 8 {
        format!("{} bytes · {preview} …", bytes.len())
    } else {
        format!("{} byte(s) · {preview}", bytes.len())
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

/// Compares two default values the way the engine would.
///
/// JSON spells `1` and `1.0` differently while Roblox stores both as the same
/// number, so a raw `Value` equality would report a conflict between a database
/// default and a capture that in fact agree. Every default comparison
/// (`is_captured_default_in`, the audit's database-vs-capture conflicts) goes
/// through here so they cannot disagree about what "the same value" means.
pub(crate) fn default_values_equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => match (left.as_f64(), right.as_f64()) {
            (Some(left), Some(right)) => left == right,
            _ => left == right,
        },
        _ => left == right,
    }
}

pub fn parse_variant_debug_to_json(var: &impl std::fmt::Debug) -> Value {
    parse_variant_debug_to_json_with_enum(var, None)
}

pub fn parse_variant_debug_to_json_with_enum(
    var: &impl std::fmt::Debug,
    enum_name: Option<&str>,
) -> Value {
    parse_variant_debug_text(&format!("{:?}", var), enum_name)
}

/// The debug-string half of [`parse_variant_debug_to_json_with_enum`].
///
/// rbx-dom publishes defaults as `Debug` output, and several variants
/// (`UniqueId`, `SecurityCapabilities`, binary handles) have no JSON form of
/// their own. This turns each into the most readable spelling that still names
/// the real value, never the raw dependency dump.
fn parse_variant_debug_text(s: &str, enum_name: Option<&str>) -> Value {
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

    if let Some(content) = extract_content_value(s) {
        return Value::String(content);
    }

    // Color3uint8 must be handled before Color3 because its debug values are
    // already bytes rather than 0..1 floats.
    if s.starts_with("Color3uint8(") {
        let values = extract_floats(s);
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
        let floats = extract_floats(s);
        if floats.len() >= 3 {
            let r = (floats[0] * 255.0).round().clamp(0.0, 255.0) as u8;
            let g = (floats[1] * 255.0).round().clamp(0.0, 255.0) as u8;
            let b = (floats[2] * 255.0).round().clamp(0.0, 255.0) as u8;
            return Value::String(format!("#{:02X}{:02X}{:02X}", r, g, b));
        }
    }

    // Vector2(Vector2 { x: X, y: Y }) -> "X, Y"
    if s.starts_with("Vector2(") || s.starts_with("Vector2int16(") {
        if let (Some(x), Some(y)) = (extract_named_float(s, "x"), extract_named_float(s, "y")) {
            return Value::String(format!(
                "{}, {}",
                format_debug_float(x),
                format_debug_float(y)
            ));
        }
        let floats = extract_floats(s);
        if floats.len() >= 2 {
            return Value::String(format!("{}, {}", floats[0], floats[1]));
        }
    }

    // Vector3(Vector3 { x: X, y: Y, z: Z }) -> "X, Y, Z"
    if s.starts_with("Vector3(") || s.starts_with("Vector3int16(") {
        if let (Some(x), Some(y), Some(z)) = (
            extract_named_float(s, "x"),
            extract_named_float(s, "y"),
            extract_named_float(s, "z"),
        ) {
            return Value::String(format!(
                "{}, {}, {}",
                format_debug_float(x),
                format_debug_float(y),
                format_debug_float(z)
            ));
        }
        let floats = extract_floats(s);
        if floats.len() >= 3 {
            return Value::String(format!("{}, {}, {}", floats[0], floats[1], floats[2]));
        }
    }

    // UDim2(UDim2 { x: UDim { scale: SX, offset: OX }, y: UDim { scale: SY, offset: OY } })
    // -> "{SX, OX}, {SY, OY}"
    if s.starts_with("UDim2(") {
        let floats = extract_floats(s);
        if floats.len() >= 4 {
            return Value::String(format!(
                "{{{}, {}}}, {{{}, {}}}",
                floats[0], floats[1] as i32, floats[2], floats[3] as i32
            ));
        }
    }

    // UDim(UDim { scale: S, offset: O }) -> "{S, O}"
    if s.starts_with("UDim(") && !s.starts_with("UDim2(") {
        let floats = extract_floats(s);
        if floats.len() >= 2 {
            return Value::String(format!("{{{}, {}}}", floats[0], floats[1] as i32));
        }
    }

    // Rect(Rect { min: Vector2 { x: X1, y: Y1 }, max: Vector2 { x: X2, y: Y2 } })
    if s.starts_with("Rect(") {
        let floats = extract_floats(s);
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
        let floats = extract_floats(s);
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
        let floats = extract_floats(s);
        if floats.len() >= 2 {
            return Value::String(format!("{}, {}", floats[0], floats[1]));
        }
    }

    // Sequences are stored as canonical keypoint strings. The reflection
    // database debug output contains three numeric fields per number keypoint
    // and one time plus RGB components per color keypoint.
    if s.starts_with("NumberSequence") {
        let floats = extract_floats(s);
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
        let floats = extract_floats(s);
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
        let floats = extract_floats(s);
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
        let floats = extract_floats(s);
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
        let floats = extract_floats(s);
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
        let floats = extract_floats(s);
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
        let family = extract_quoted(s, "family").unwrap_or_default();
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

    // UniqueId(UniqueId { index: I, time: T, random: R }) -> the 32 hexadecimal
    // characters `UniqueId.fromString` accepts, or `nil` for the all-zero id
    // every fresh instance has. Showing the Debug dump would leak dependency
    // field names into the panel.
    if s.starts_with("UniqueId(") {
        let index = debug_field_i64(s, "index").unwrap_or(0) as u32;
        let time = debug_field_i64(s, "time").unwrap_or(0) as u32;
        let random = debug_field_i64(s, "random").unwrap_or(0);
        if random == 0 && time == 0 && index == 0 {
            return Value::String("nil".to_string());
        }
        return Value::String(format!("{random:016x}{time:08x}{index:08x}"));
    }

    // SecurityCapabilities(SecurityCapabilities { value: N }) -> the stored
    // bitset, or `None` when it holds nothing.
    if s.starts_with("SecurityCapabilities(") {
        let bits = debug_field_i64(s, "value").unwrap_or(0) as u64;
        return Value::String(if bits == 0 {
            "None".to_string()
        } else {
            format!("0x{bits:016x}")
        });
    }

    // Binary handles: a size and a short hex preview, never every byte.
    if s.starts_with("BinaryString(")
        || s.starts_with("SharedString(")
        || s.starts_with("NetAssetRef(")
    {
        let bytes = debug_byte_array(s);
        return Value::String(describe_bytes(&bytes));
    }

    // MaterialColors(MaterialColors { inner: { ... } }) -> how many materials
    // override the default palette.
    if s.starts_with("MaterialColors(") {
        let overrides = s.matches("Color3uint8 {").count();
        return Value::String(if overrides == 0 {
            "Default".to_string()
        } else {
            format!("{overrides} material override(s)")
        });
    }

    // Fallback: the raw Debug string, which no editor should normally reach.
    Value::String(s.to_string())
}

// Auto-generated at build time from the Roblox API dump — zero hardcoding.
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

    /// The properties a capture should read for each class.
    ///
    /// This is Studio's own row list (readable, non-deprecated, not denied),
    /// not the bundled reflection database's 0.728-era guess. The old filter
    /// dropped `Hidden` rows, which removed `Position`, `Orientation` and every
    /// other property Studio shows but the API dump marks hidden — so those
    /// never received a captured default.
    pub fn serializable_properties_map() -> std::collections::BTreeMap<String, Vec<String>> {
        let catalog = crate::studio_catalog::StudioCatalog::active();
        let mut result = std::collections::BTreeMap::new();

        for (class_name, entry) in &catalog.classes {
            let props: Vec<String> = entry
                .rows
                .iter()
                .filter(|row| row.visible)
                .filter(|row| !row.denied)
                .filter(|row| row.kind().round_trippable())
                .filter(|row| !FILTERED_PROPERTIES.contains(&row.name.as_str()))
                .filter(|row| !matches!(row.name.as_str(), "Parent" | "Name" | "ClassName"))
                .filter(|row| !Self::is_shadowed_property(class_name, &row.name))
                .map(|row| row.name.clone())
                .collect();
            let props = dedup_sorted(props);
            if !props.is_empty() {
                result.insert(class_name.clone(), props);
            }
        }

        result
    }

    /// Whether the engine accepts a value for this property at all.
    ///
    /// Why a property cannot live in a project file, or `None` when it can.
    ///
    /// Two reasons exist, and they are not the same message: Studio removed the
    /// row entirely (security capabilities, script source), or the row is real
    /// but its value family has no rbx-dom representation, so a stored value
    /// would vanish on the next build. Callers that accept a value from a user
    /// use this to explain the refusal instead of accepting it silently.
    pub fn storage_refusal(class_name: &str, property_name: &str) -> Option<String> {
        if crate::studio_catalog::is_denied(class_name, property_name) {
            return Some("is removed from Studio's Properties panel and cannot be set".to_string());
        }
        let catalog = crate::studio_catalog::StudioCatalog::active();
        catalog.row(class_name, property_name).and_then(|row| {
            let kind = row.kind();
            (!kind.round_trippable()).then(|| {
                format!(
                    "is a {} property, which Rovue cannot store in a project file",
                    kind.type_name()
                )
            })
        })
    }

    /// A snapshot serializes what an instance holds, so a value the engine
    /// refuses to store must never reach a `meta.yaml`: `Mass` is computed from
    /// the assembly and `part.Mass = 5` raises "Property is read only". The
    /// answer comes from the Studio catalogue (`Permits.Write`), which is the
    /// same test Studio's own editor uses — not from the 0.728-era tag table
    /// that also called settable properties like `Position` read-only.
    pub fn is_writable_property(class_name: &str, property_name: &str) -> bool {
        if crate::studio_catalog::is_denied(class_name, property_name) {
            return false;
        }
        let catalog = crate::studio_catalog::StudioCatalog::active();
        if let Some(row) = catalog.row(class_name, property_name) {
            // `denied` is the panel's own removal list (security capabilities,
            // script source): Studio cannot edit those rows and neither can a
            // project. `round_trippable` keeps out families the export path
            // has no representation for, so a diff never writes a value that
            // would vanish on the next build.
            return row.writable && !row.denied && row.kind().round_trippable();
        }

        // A class the catalogue does not describe: keep the rbx-dom answer.
        let Ok(db) = get_database() else {
            return true;
        };
        let mut current = Some(class_name);
        while let Some(name) = current {
            let Some(descriptor) = db.classes.get(name) else {
                break;
            };
            if let Some(property) = descriptor.properties.get(property_name) {
                return !property.tags.contains(&PropertyTag::ReadOnly)
                    && !property.tags.contains(&PropertyTag::Hidden);
            }
            current = descriptor.superclass;
        }
        true
    }

    /// Properties the engine reports beside its canonical form but that are
    /// not the source of truth: `BasePart.Position` and `BasePart.Rotation` are
    /// lossy views of `CFrame`, and the shadowed colour aliases duplicate
    /// `Color`.
    ///
    /// They are dropped on the way to disk so a round-trip cannot write both a
    /// matrix and a lossy decomposition of it (or both colour spellings).
    pub fn is_derived_alias_property(class_name: &str, property_name: &str) -> bool {
        if Self::is_shadowed_property(class_name, property_name) {
            return true;
        }
        Self::is_basepart_subclass(class_name)
            && matches!(
                property_name.to_ascii_lowercase().as_str(),
                "rotation" | "position" | "orientation"
            )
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

    /// The property pairs a captured engine default answers for.
    ///
    /// A capture is keyed by the class the engine instantiated (`Part`), while
    /// the database declares a property on the class that introduced it
    /// (`BasePart`), and the audit walks the declarations. So a captured
    /// `Part.Color` has to count as a known default for `BasePart.Color` too —
    /// otherwise a real capture would leave the report claiming every one of
    /// those properties is still unknown.
    fn captured_pairs(
        db: &rbx_reflection::ReflectionDatabase,
        capture: Option<&crate::defaults::DefaultRegistry>,
    ) -> HashSet<(String, String)> {
        let mut known = HashSet::new();
        for (class_name, properties) in capture
            .map(|registry| registry.classes())
            .into_iter()
            .flatten()
        {
            let mut current = Some(class_name.as_str());
            while let Some(declaring) = current {
                for property_name in properties.keys() {
                    known.insert((declaring.to_string(), property_name.clone()));
                }
                current = db.classes.get(declaring).and_then(|item| item.superclass);
            }
        }
        known
    }

    /// The captured value that answers for each `(declaring class, property)`,
    /// so the audit can compare it against the database's own answer.
    ///
    /// Like `captured_pairs` this walks each captured class up its superclass
    /// chain, because a capture is keyed by the class the engine instantiated
    /// (`Part`) while the database declares the property on the class that
    /// introduced it (`BasePart`).
    fn captured_defaults_by_declaration(
        db: &rbx_reflection::ReflectionDatabase,
        capture: Option<&crate::defaults::DefaultRegistry>,
    ) -> BTreeMap<(String, String), Value> {
        let mut values = BTreeMap::new();
        for (class_name, properties) in capture
            .map(|registry| registry.classes())
            .into_iter()
            .flatten()
        {
            let mut current = Some(class_name.as_str());
            while let Some(declaring) = current {
                for (property_name, value) in properties {
                    values
                        .entry((declaring.to_string(), property_name.clone()))
                        .or_insert_with(|| value.clone());
                }
                current = db.classes.get(declaring).and_then(|item| item.superclass);
            }
        }
        values
    }

    /// `[0, 741, 19, 7411056]` -> `"0.741.19.7411056"`, the same spelling the
    /// engine reports, so the audit can print the two side by side.
    fn database_version_string(db: &rbx_reflection::ReflectionDatabase) -> String {
        db.version
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(".")
    }

    pub fn audit_value_compatibility() -> crate::Result<Value> {
        let db = get_database()
            .map_err(|error| crate::RovueError::ReflectionError(error.to_string()))?;
        // Only a capture the session trusts may shorten a payload, so only a
        // trusted capture counts as "known" or is compared for conflicts. The
        // raw registry is still reported, so a stale capture is visible rather
        // than silently hidden.
        let trusted_capture = crate::defaults::trusted();
        let captured_pairs = Self::captured_pairs(db, trusted_capture);
        let declared_captured = Self::captured_defaults_by_declaration(db, trusted_capture);
        let raw_capture = crate::defaults::active();
        let mut type_counts: BTreeMap<String, usize> = BTreeMap::new();
        let mut issues = Vec::new();
        let mut property_count = 0usize;
        let mut defaults_count = 0usize;
        let mut captured_count = 0usize;
        let mut editable_known_count = 0usize;
        let mut unknown_editable: Vec<Value> = Vec::new();
        let mut default_conflicts: Vec<Value> = Vec::new();
        let mut default_conflicts_total = 0usize;

        for (class_name, class_descriptor) in &db.classes {
            for (prop_name, prop_descriptor) in &class_descriptor.properties {
                property_count += 1;
                let type_name = clean_type_name(&prop_descriptor.data_type);
                *type_counts.entry(type_name.clone()).or_default() += 1;

                let has_explicit_default = Self::has_reflection_default(class_name, prop_name, db);
                let captured =
                    captured_pairs.contains(&(class_name.to_string(), prop_name.to_string()));
                let known = has_explicit_default || captured;
                let editable = !editor_is_locked_or_hidden(prop_descriptor)
                    && editor_for_type(&type_name) != "opaque";

                if has_explicit_default {
                    defaults_count += 1;
                } else if captured {
                    captured_count += 1;
                }
                if known {
                    if editable {
                        editable_known_count += 1;
                    }
                } else if editable {
                    unknown_editable.push(json!({
                        "class": class_name,
                        "property": prop_name,
                        "type": type_name,
                    }));
                }

                let value = Self::try_resolve_dynamic_default_value(
                    class_name,
                    prop_name,
                    prop_descriptor,
                    db,
                );
                let editor = editor_for_type(&type_name);
                let status = if editor == "opaque" {
                    "opaque"
                } else if value
                    .as_ref()
                    .is_some_and(|value| value.as_str().is_some_and(looks_like_debug_value))
                {
                    "raw-debug"
                } else if known {
                    "normalized"
                } else {
                    "unknown"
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

                // The whole point of the audit: where the database and the
                // engine's own capture disagree, one of them is wrong. Compare
                // only when both answered, through the same numeric-aware
                // equality the omission path uses, so `1` vs `1.0` is not a
                // conflict.
                let db_value = Self::resolve_database_default_value(
                    class_name,
                    prop_name,
                    prop_descriptor,
                    db,
                );
                if let (Some(db_value), Some(captured_value)) = (
                    db_value.as_ref(),
                    declared_captured.get(&(class_name.to_string(), prop_name.to_string())),
                ) {
                    if !default_values_equal(db_value, captured_value) {
                        default_conflicts_total += 1;
                        if default_conflicts.len() < DEFAULT_CONFLICT_CAP {
                            default_conflicts.push(json!({
                                "class": class_name,
                                "property": prop_name,
                                "type": type_name,
                                "dbValue": db_value,
                                "capturedValue": captured_value,
                            }));
                        }
                    }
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
            "capturedDefaults": captured_count,
            "knownDefaults": defaults_count + captured_count,
            "unknownDefaults": property_count - defaults_count - captured_count,
            "editableKnownDefaults": editable_known_count,
            "editableUnknownDefaults": unknown_editable.len(),
            "unknownEditable": unknown_editable,
            "databaseVersion": Self::database_version_string(db),
            "captureStudioVersion": raw_capture.and_then(|registry| registry.studio_version()),
            "captureSource": raw_capture.and_then(|registry| registry.source()),
            "captureTrusted": trusted_capture.is_some(),
            "defaultConflicts": default_conflicts,
            "defaultConflictsTotal": default_conflicts_total,
            "types": type_summary,
            "issues": issues,
        }))
    }

    /// Classes `Instance.new` accepts.
    ///
    /// The catalogue answers this with the engine's own verdict (the snapshot
    /// was built by trying `Instance.new` on every class), so classes added
    /// after the bundled 0.728 database still appear. The database stays as a
    /// union for the reverse case: a class it knows but the snapshot does not.
    pub fn get_creatable_classes() -> crate::Result<Vec<String>> {
        let catalog = crate::studio_catalog::StudioCatalog::active();
        let mut classes = catalog.creatable_classes();

        let db = get_database()
            .map_err(|error| crate::RovueError::ReflectionError(error.to_string()))?;
        classes.extend(
            db.classes
                .values()
                .filter(|class| {
                    !class.tags.contains(&ClassTag::NotCreatable)
                        && !class.tags.contains(&ClassTag::Service)
                        && !class.tags.contains(&ClassTag::Deprecated)
                })
                .map(|class| class.name.to_string()),
        );

        Ok(dedup_sorted(classes))
    }

    pub fn is_valid_class_name(class_name: &str) -> bool {
        let catalog = crate::studio_catalog::StudioCatalog::active();
        if catalog
            .classes
            .keys()
            .any(|candidate| candidate.eq_ignore_ascii_case(class_name))
        {
            return true;
        }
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
        let catalog = crate::studio_catalog::StudioCatalog::active();
        if let Some(canonical) = catalog
            .classes
            .keys()
            .find(|candidate| candidate.eq_ignore_ascii_case(class_name))
        {
            return Ok(canonical.clone());
        }
        if force {
            Ok(class_name.to_string())
        } else {
            Err(crate::RovueError::InvalidClassName(class_name.to_string()))
        }
    }

    /// Whether `name` is a class Roblox marks as a service.
    ///
    /// Rojo's project format lets a service be declared with its name alone
    /// (`"ReplicatedStorage": { "$path": "src" }`) because a `DataModel` child
    /// whose name matches a service class *is* that service. The importer needs
    /// the same knowledge, otherwise every such mount becomes a `Folder`.
    pub fn is_service_class(name: &str) -> bool {
        get_database()
            .map(|db| {
                db.classes
                    .get(name)
                    .is_some_and(|class| class.tags.contains(&ClassTag::Service))
            })
            .unwrap_or(false)
    }

    pub fn get_valid_properties_for_class(class_name: &str) -> std::collections::HashSet<String> {
        let mut valid_props = std::collections::HashSet::new();

        // The catalogue is the engine's own list, so a class or property added
        // after the bundled 0.728 database is still writable through `set` and
        // accepted by `check`. rbx-dom stays as a union for the reverse case.
        let catalog = crate::studio_catalog::StudioCatalog::active();
        for property_name in catalog.property_names(class_name) {
            valid_props.insert(property_name);
        }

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

        // Studio's BrickColor row is an editable view of `Color`: choosing a
        // palette entry writes RGB to the same property. Mirroring that keeps a
        // `set --BrickColor` from silently disappearing behind the canonical
        // shadow rule.
        if Self::is_basepart_subclass(class_name)
            && canonical_key.eq_ignore_ascii_case("BrickColor")
        {
            if let Some(color) = brick_color_hex(&value) {
                properties.remove("BrickColor");
                properties.remove("Color3uint8");
                properties.insert("Color".to_string(), serde_yaml::Value::String(color));
                return Ok("Color".to_string());
            }
        }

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
        // Engine-only property (or a class newer than the bundled database):
        // the catalogue still knows its type well enough to parse the value.
        let catalog = crate::studio_catalog::StudioCatalog::active();
        catalog
            .row(class_name, prop_name)
            .map(|row| row.kind().type_name().to_string())
    }

    /// The enum a property is declared with.
    ///
    /// rbx-dom's descriptor is authoritative when it knows the property; the
    /// Studio catalogue answers for engine-only properties, where its rows carry
    /// the enum name.
    pub fn enum_name_for(class_name: &str, property_name: &str) -> Option<String> {
        if let Ok(db) = get_database() {
            if let Some(descriptor) = Self::find_property_descriptor(db, class_name, property_name)
            {
                if let rbx_reflection::DataType::Enum(enum_name) = &descriptor.data_type {
                    return Some((*enum_name).to_string());
                }
            }
        }
        crate::studio_catalog::StudioCatalog::active()
            .row(class_name, property_name)
            .and_then(|row| row.enum_name.clone())
    }

    /// The item name for an ordinal in a named enum, when the database knows it.
    ///
    /// A model and the API store enums as numbers; a project stores the name so
    /// the panel and a hand edit stay readable. This is the one conversion both
    /// directions use.
    pub fn enum_item_name(enum_name: &str, ordinal: u32) -> Option<String> {
        let db = get_database().ok()?;
        let descriptor = db.enums.get(enum_name)?;
        descriptor
            .items
            .iter()
            .find(|(_, value)| **value == ordinal)
            .map(|(name, _)| (*name).to_string())
    }

    /// The default value of one property, or `None` when nobody has told us what
    /// it is.
    ///
    /// Only facts are returned. The fallback that used to live here invented a
    /// plausible zero for every property the API dump does not describe (`false`,
    /// `0`, `""`, `#FFFFFF`, the enum item with ordinal 0) and it was wrong
    /// exactly where it mattered: `Script.Enabled` came out `false` instead of
    /// `true`, `Humanoid.Health` `0` instead of `100`, `ScreenGui.IgnoreGuiInset`
    /// `false` instead of `true`, `Part.BrickColor` an empty string that is not
    /// even a colour.
    ///
    /// `None` is therefore a first-class answer: an unknown default is never a
    /// reason to drop, flatten or reject a value. The only authority on what a
    /// fresh instance holds is Studio itself, and the plugin asks it at runtime
    /// (a throwaway `Instance.new(class)` read through the same serializer the
    /// sync uses), so this function is the offline half of that pair, not a
    /// substitute for it.
    pub fn try_resolve_dynamic_default_value(
        class_name: &str,
        prop_name: &str,
        prop_descriptor: &rbx_reflection::PropertyDescriptor,
        db: &rbx_reflection::ReflectionDatabase,
    ) -> Option<Value> {
        // A capture comes from the engine itself, so it beats the database's
        // description of the same engine (and it is the only answer for the
        // 2 162 properties the database does not describe at all).
        //
        // A family the project cannot store is the exception: an older build
        // captured those as raw Debug dumps, which are neither a value the
        // panel should show nor one the build could use. The database's
        // formatted default is the better answer for a display-only row.
        if let Some(captured) = crate::defaults::lookup(class_name, prop_name) {
            let storable = crate::studio_catalog::StudioCatalog::active()
                .row(class_name, prop_name)
                .is_none_or(|row| row.kind().round_trippable());
            if storable {
                return Some(captured);
            }
        }

        Self::resolve_database_default_value(class_name, prop_name, prop_descriptor, db)
    }

    /// The reflection database's own answer for one property, ignoring any
    /// capture.
    ///
    /// `try_resolve_dynamic_default_value` prefers a capture because it is the
    /// engine's own word; the audit needs the database half *on its own* to
    /// compare the two and report where they disagree.
    fn resolve_database_default_value(
        class_name: &str,
        prop_name: &str,
        prop_descriptor: &rbx_reflection::PropertyDescriptor,
        db: &rbx_reflection::ReflectionDatabase,
    ) -> Option<Value> {
        let enum_name_opt = match &prop_descriptor.data_type {
            rbx_reflection::DataType::Enum(e) => Some(e.to_string()),
            _ => None,
        };

        let mut current_class_name = Some(class_name);
        while let Some(c_name) = current_class_name {
            if let Some(class_descriptor) = db.classes.get(c_name) {
                if let Some(default_var) = class_descriptor.default_properties.get(prop_name) {
                    return Some(parse_variant_debug_to_json_with_enum(
                        default_var,
                        enum_name_opt.as_deref(),
                    ));
                }
                current_class_name = class_descriptor.superclass;
            } else {
                break;
            }
        }

        None
    }

    /// Whether `value` is exactly the default the engine reported for this
    /// property, so writing it to a file would only restate what the engine
    /// already does for a fresh instance.
    ///
    /// Only a *capture* may answer this, and the reflection database is
    /// deliberately not consulted. The database's defaults are third-party data
    /// (Roblox's own API dump carries no property default at all: 2 459
    /// properties, zero `Default` fields, on the current Studio build), so a
    /// value dropping out of a project because a stale table disagreed with the
    /// engine would be silent data loss. A capture is written by the engine
    /// through the same serializer the sync uses, so a match is a real match;
    /// an unknown default keeps the value, which is the safe direction.
    pub fn is_captured_default(class_name: &str, property_name: &str, value: &Value) -> bool {
        // `trusted()` (not `active()`) is what keeps a capture from another
        // engine generation from omitting a value: an untrusted capture behaves
        // exactly like no capture.
        Self::is_captured_default_in(class_name, property_name, value, crate::defaults::trusted())
    }

    /// [`is_captured_default`](Self::is_captured_default) for a value read from
    /// a `meta.yaml`.
    ///
    /// A file stores the canonical spelling, but a hand-edited value may spell
    /// the same number, vector or colour differently (`0.5,0.5,0` versus
    /// `0.5, 0.5, 0`). Both sides are therefore parsed into the same `Variant`
    /// and compared there: the question is whether the values are the same, not
    /// whether their bytes are. Anything this parser cannot represent keeps its
    /// value, because an unknown default is the safe direction.
    pub fn is_captured_default_yaml(
        class_name: &str,
        property_name: &str,
        value: &serde_yaml::Value,
    ) -> bool {
        Self::is_captured_default_yaml_in(
            class_name,
            property_name,
            value,
            crate::defaults::trusted(),
        )
    }

    /// The registry-taking form of [`is_captured_default_yaml`], so the cleanup
    /// pass can be tested with an explicit capture.
    pub(crate) fn is_captured_default_yaml_in(
        class_name: &str,
        property_name: &str,
        value: &serde_yaml::Value,
        capture: Option<&crate::defaults::DefaultRegistry>,
    ) -> bool {
        if Self::is_builtin_default_yaml(property_name, value) {
            return true;
        }
        let Some(capture) = capture else {
            return false;
        };
        let Some(value_variant) = Self::property_to_variant(class_name, property_name, value)
        else {
            return false;
        };

        let mut current = Some(class_name);
        while let Some(name) = current {
            if let Some(default) = capture.get(name, property_name) {
                let Ok(default_yaml) = serde_yaml::to_value(default) else {
                    return false;
                };
                let Some(default_variant) =
                    Self::property_to_variant(name, property_name, &default_yaml)
                else {
                    return false;
                };
                return default_variant == value_variant;
            }
            current = get_database()
                .ok()
                .and_then(|db| db.classes.get(name))
                .and_then(|descriptor| descriptor.superclass);
        }

        false
    }

    /// The registry-taking form, so a test can install a capture without the
    /// process-wide lookup.
    ///
    /// A capture is keyed by the class the engine instantiated, while the
    /// property may be declared on a superclass: a default captured on
    /// `BasePart` must still answer for a `Part` instance. Walking the
    /// superclass chain here mirrors `captured_pairs`, which walks it when the
    /// audit lines a capture up with the declarations.
    fn is_captured_default_in(
        class_name: &str,
        property_name: &str,
        value: &Value,
        capture: Option<&crate::defaults::DefaultRegistry>,
    ) -> bool {
        if Self::is_builtin_default(property_name, value) {
            return true;
        }
        let Some(capture) = capture else {
            return false;
        };

        let mut current = Some(class_name);
        while let Some(name) = current {
            if capture
                .get(name, property_name)
                .is_some_and(|default| default_values_equal(default, value))
            {
                return true;
            }
            current = get_database()
                .ok()
                .and_then(|db| db.classes.get(name))
                .and_then(|descriptor| descriptor.superclass);
        }

        false
    }

    /// Engine defaults Rovue can state without a capture.
    ///
    /// `Archivable` is `true` on every fresh instance. It is not a value the
    /// public API dump describes, so even a live capture can miss it; the engine
    /// itself still treats `true` as the default, and a file that spells it out
    /// is restating the engine. Keeping this explicit means a capture that omits
    /// the row cannot keep the property in every `meta.yaml`.
    fn is_builtin_default(property_name: &str, value: &Value) -> bool {
        property_name.eq_ignore_ascii_case("Archivable") && value == &Value::Bool(true)
    }

    /// [`is_builtin_default`](Self::is_builtin_default) for a `meta.yaml` value.
    fn is_builtin_default_yaml(property_name: &str, value: &serde_yaml::Value) -> bool {
        property_name.eq_ignore_ascii_case("Archivable")
            && matches!(value, serde_yaml::Value::Bool(true))
    }

    /// Properties whose value is never left out as "just the class default".
    ///
    /// A script's `Source` rides its own channel — the `init.luau` file on disk —
    /// and an empty value is meaningful there; `Name`, `Parent` and `ClassName`
    /// are not properties a capture describes at all. They are named explicitly
    /// rather than relying on a capture simply never mentioning them, because
    /// the cost of being wrong on this side is a silently lost value.
    pub fn never_treated_as_default(property_name: &str) -> bool {
        ["Source", "Name", "Parent", "ClassName"]
            .iter()
            .any(|name| property_name.eq_ignore_ascii_case(name))
    }

    /// Curated `(class, property)` pairs that must never leave a project as
    /// "just the class default".
    ///
    /// Deliberately *not* [`ReflectionEngine::never_treated_as_default`]. That
    /// list names the four properties that have no engine-default meaning at
    /// all (`Source` rides `init.luau`; `Name`, `Parent` and `ClassName` are
    /// structural), so nothing about them is even a value comparison. This list
    /// is a compatibility record of a different kind: properties the reflection
    /// database (or a stale capture) *does* record a default for, but where the
    /// engine's real behaviour is known to diverge from the serialized form, or
    /// where the "default" is a fresh identity the project owns. Different
    /// reason, different sources, different lifetime — keeping them in one list
    /// would blur which entries a database bump is allowed to retire.
    ///
    /// Sources: rbx-dom issues #385 and #637, rbx-dom `patches/instance.yml` and
    /// `patches/model.yml`, `docs/roblox-compatibility.md`, and Rojo #942.
    /// rbx-dom #638 (null defaults) is still open, which is why these are
    /// pinned here rather than derived from the database.
    fn protected_properties() -> &'static [(&'static str, &'static str)] {
        &[
            // The engine never round-trips the id: the serializer writes a
            // zeroed UniqueId and the loader treats that as "unset"; a default
            // must not let a project forget the id it holds.
            // https://github.com/rojo-rbx/rbx-dom/issues/385
            ("Instance", "UniqueId"),
            // `Instance.Archivable` is deliberately *not* here: its default is
            // `true` on every fresh instance and
            // [`is_builtin_default`](Self::is_builtin_default) strips exactly
            // that value, so a project never stores the bit it did not choose.
            // Same class of engine-internal identity as UniqueId; present in the
            // bundled database, so a stray default comparison could remove it.
            // https://github.com/rojo-rbx/rbx-dom/issues/385
            ("Instance", "HistoryId"),
            // Lighting is a designed look, and Rojo/rbx-dom disagree with the
            // database about a fresh value.
            // https://github.com/rojo-rbx/rojo/issues/942
            ("Lighting", "Technology"),
            // Same disagreement for the quality-mode selector.
            // https://github.com/rojo-rbx/rojo/issues/942
            ("Lighting", "PrioritizeLightingQuality"),
            // Same disagreement for the style selector.
            // https://github.com/rojo-rbx/rojo/issues/942
            ("Lighting", "LightingStyle"),
            // Same disagreement for the light level.
            // https://github.com/rojo-rbx/rojo/issues/942
            ("Lighting", "Brightness"),
            // Same disagreement for the exposure bias.
            // https://github.com/rojo-rbx/rojo/issues/942
            ("Lighting", "ExposureCompensation"),
            // The serialized default for auto-joints has moved between
            // releases, so the database may describe a different build than the
            // one Studio runs.
            // https://github.com/rojo-rbx/rbx-dom/blob/master/patches/instance.yml
            ("Workspace", "ExplicitAutoJoints"),
            // A migration marker, not authored content, pinned by rbx-dom so a
            // default comparison can never remove it.
            // https://github.com/rojo-rbx/rbx-dom/blob/master/patches/model.yml
            ("Model", "NeedsPivotMigration"),
            // A serialized Model field whose database default has disagreed
            // with the engine; dropping it changes the model.
            // https://github.com/rojo-rbx/rbx-dom/issues/637
            ("Model", "Scale"),
            // Derived pivot data the engine restores; a database default is not
            // a reliable identity for it.
            // https://github.com/rojo-rbx/rbx-dom/blob/master/patches/model.yml
            ("Model", "WorldPivotData"),
            // A versioned migration flag in opaque terrain data; treating it as
            // a default would silently downgrade voxels.
            // docs/roblox-compatibility.md
            ("Terrain", "SmoothVoxelsUpgraded"),
            // The default colour differs between the database and the engine, so
            // a real value could compare equal to a wrong default.
            // https://github.com/rojo-rbx/rojo/issues/942
            ("SurfaceAppearance", "Color"),
            // ScreenGui.DisplayOrder is deliberately absent: no documented
            // divergence, so it stays an ordinary default.
        ]
    }

    /// Whether `class_name.property_name` is a migration source whose target
    /// the current reflection database marks as never serialized.
    ///
    /// A few legacy aliases migrate to properties Roblox stopped writing
    /// (today: `Decal.ColorMap` -> `ColorMapContent`). `rbx_binary` panics on
    /// those instead of skipping them, and the target cannot reach Studio
    /// anyway, so writers resolve the source before encoding; see
    /// [`crate::model_file::resolve_unserializable_migrations`].
    pub fn is_unserializable_migration(class_name: &str, property_name: &str) -> bool {
        let Ok(db) = get_database() else {
            return false;
        };
        let Some(class) = db.classes.get(class_name) else {
            return false;
        };
        // rbx_binary resolves the source on the class that declares it and
        // assumes the migration target lives on that same class.
        let Some(declaring) = db
            .superclasses_iter(class)
            .find(|descriptor| descriptor.properties.contains_key(property_name))
        else {
            return false;
        };
        let Some(property) = declaring.properties.get(property_name) else {
            return false;
        };
        let PropertyKind::Canonical {
            serialization: PropertySerialization::Migrate(migration),
        } = &property.kind
        else {
            return false;
        };

        migration.new_property_names().iter().any(|target| {
            match declaring
                .properties
                .get(target)
                .map(|property| &property.kind)
            {
                // rbx_binary panics when the target descriptor is missing too.
                None => true,
                Some(PropertyKind::Canonical { serialization }) => {
                    matches!(serialization, PropertySerialization::DoesNotSerialize)
                }
                _ => false,
            }
        })
    }

    /// Whether this exact property is one a default comparison must never
    /// remove. Entries are `(class, property)` pairs; the superclass chain is
    /// walked so an `Instance` entry covers every subclass, the same way
    /// `has_reflection_default` resolves an inherited default.
    pub fn is_protected_property(class_name: &str, property_name: &str) -> bool {
        let entries = Self::protected_properties();
        let matches = |class: &str| {
            entries.iter().any(|(entry_class, entry_property)| {
                entry_class.eq_ignore_ascii_case(class)
                    && entry_property.eq_ignore_ascii_case(property_name)
            })
        };
        let mut current = Some(class_name);
        while let Some(name) = current {
            if matches(name) {
                return true;
            }
            current = get_database()
                .ok()
                .and_then(|db| db.classes.get(name))
                .and_then(|descriptor| descriptor.superclass);
        }
        false
    }

    /// The protected list condensed for the handshake:
    /// `{ "<Class>": ["<Property>", ...] }`, pre-expanded over subclasses and
    /// restricted to the properties the handshake already serializes, so the
    /// plugin knows exactly which names it must never drop.
    pub fn protected_properties_map() -> BTreeMap<String, Vec<String>> {
        let mut result = BTreeMap::new();
        for (class_name, properties) in Self::serializable_properties_map() {
            let protected: Vec<String> = properties
                .into_iter()
                .filter(|property| Self::is_protected_property(&class_name, property))
                .collect();
            if !protected.is_empty() {
                result.insert(class_name, protected);
            }
        }
        result
    }

    /// Whether the reflection database records a default at all for this
    /// property. Walking the superclass chain matters: `Part` inherits
    /// `Anchored` from `BasePart`, where the default is recorded.
    pub fn has_reflection_default(
        class_name: &str,
        prop_name: &str,
        db: &rbx_reflection::ReflectionDatabase,
    ) -> bool {
        let mut current_class_name = Some(class_name);
        while let Some(c_name) = current_class_name {
            if let Some(class_descriptor) = db.classes.get(c_name) {
                if class_descriptor.default_properties.contains_key(prop_name) {
                    return true;
                }
                current_class_name = class_descriptor.superclass;
            } else {
                break;
            }
        }
        false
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

        let catalog = crate::studio_catalog::StudioCatalog::active();
        if let Some(row) = catalog.row(class_name, prop_name) {
            // A family the export path cannot represent must never become the
            // string fallback below: writing `"2026-11-12T…"` into a DateTime
            // property would produce a value of the wrong type. Dropping it is
            // the honest answer, and the schema marks the row read-only.
            if !row.kind().round_trippable() {
                return None;
            }
        }
        let mut found_descriptor = false;

        if let Ok(db) = get_database() {
            let mut current_class = Some(class_name);
            while let Some(c_name) = current_class {
                if let Some(class_descriptor) = db.classes.get(c_name) {
                    for (p_name, prop_descriptor) in &class_descriptor.properties {
                        if p_name.eq_ignore_ascii_case(prop_name) {
                            found_descriptor = true;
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
                                                CustomPhysicalProperties::new(
                                                    nums[0], nums[1], nums[2], nums[3], nums[4],
                                                    0.0,
                                                )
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

        if !found_descriptor {
            if let Some(row) = catalog.row(class_name, prop_name) {
                match row.kind() {
                    // The database has no descriptor, so only the catalogue can
                    // say which enum the ordinal belongs to.
                    ValueKind::Enum => {
                        return catalogue_enum_variant(row.enum_name.as_deref(), val);
                    }
                    // The builder resolves instance references in its own pass,
                    // once every path has a referent.
                    ValueKind::Instance => return None,
                    kind => return catalogue_variant(kind, val),
                }
            }
        }

        yaml_value_to_variant_fallback(val)
    }

    /// The old boolean form of [`ReflectionEngine::get_full_schema_for_path`].
    ///
    /// `false` is Studio's General tab. `true` is the *debug* view
    /// ([`SchemaOptions::EVERYTHING`]): every catalogue row, plus rbx-dom's
    /// serialization aliases. The CLI no longer routes `--all` here — that flag
    /// means Studio's All tab — so new callers should pass [`SchemaOptions`].
    pub fn get_full_schema(
        class_name: &str,
        set_props: &BTreeMap<String, serde_yaml::Value>,
        all: bool,
    ) -> Value {
        let options = if all {
            SchemaOptions::EVERYTHING
        } else {
            SchemaOptions::GENERAL
        };
        Self::get_full_schema_for_path(class_name, set_props, options, None, None)
    }

    /// One class's rows as Studio's Properties panel draws them.
    ///
    /// The catalogue decides which rows exist, their category, and whether the
    /// panel lets you edit them. rbx-dom still supplies the value type, the
    /// captured/database default, and enum items. `Sections` and each row's
    /// `order` are explicit because JSON objects have no insertion order.
    pub fn get_full_schema_for_path(
        class_name: &str,
        set_props: &BTreeMap<String, serde_yaml::Value>,
        options: SchemaOptions,
        dir_path: Option<&Path>,
        instance_name: Option<&str>,
    ) -> Value {
        let db_opt = get_database().ok();
        let catalog = crate::studio_catalog::StudioCatalog::active();
        let mut properties_map = Map::new();

        let (auto_name, auto_parent, auto_source) = if let Some(path) = dir_path {
            let name = instance_name
                .map(str::to_string)
                .or_else(|| path.file_name().map(|s| s.to_string_lossy().to_string()))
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

        // Studio's row list, in Studio's order. `visible_rows` is already
        // sorted by (category rank, category name, row name); hidden rows keep
        // that grouping, and the All tab re-sorts flat and alphabetically.
        let mut selected: Vec<&crate::studio_catalog::PropertyRow> = if options.include_hidden {
            let mut rows = catalog.rows_for(class_name);
            crate::studio_catalog::sort_rows(&mut rows);
            rows
        } else {
            catalog.visible_rows(class_name)
        };
        if options.tab == SchemaTab::All {
            selected.sort_by(|a, b| a.name.cmp(&b.name));
        }

        // A project can store a property Studio's General tab hides, because
        // the importer captured it or an older Rovue wrote it (`FormFactor` on
        // a Part). The custom-properties pass below would turn such a row into
        // a generic `Default` text field, so adopt the catalogue's real row
        // instead. It stays hidden through its `Hidden` tag; the panel decides
        // whether to show hidden rows.
        if !options.include_hidden {
            let mut adopted = false;
            for key in set_props.keys() {
                if selected
                    .iter()
                    .any(|row| row.name.eq_ignore_ascii_case(key))
                {
                    continue;
                }
                if let Some(row) = catalog
                    .rows_for(class_name)
                    .into_iter()
                    .find(|row| row.name.eq_ignore_ascii_case(key))
                {
                    selected.push(row);
                    adopted = true;
                }
            }
            if adopted {
                if options.tab == SchemaTab::All {
                    selected.sort_by(|a, b| a.name.cmp(&b.name));
                } else {
                    crate::studio_catalog::sort_rows(&mut selected);
                }
            }
        }

        let provenance = catalog.provenance.as_str();
        let mut order = 0usize;
        // Keyed by lowercase name: the catalogue knows both `Archivable` and
        // the deprecated `archivable`, and emitting both is how `--all` used to
        // produce keys a case-insensitive parser considered duplicates.
        let mut seen: BTreeMap<String, (String, bool)> = BTreeMap::new();

        for row in selected {
            let lower = row.name.to_ascii_lowercase();
            if let Some((existing_name, existing_visible)) = seen.get(&lower) {
                if *existing_visible || !row.visible {
                    continue;
                }
                properties_map.remove(existing_name);
            }
            seen.insert(lower, (row.name.clone(), row.visible));

            let descriptor =
                db_opt.and_then(|db| Self::find_property_descriptor(db, class_name, &row.name));
            let kind = row.kind();
            // `UniqueId` is engine-internal identity: scripts cannot read it,
            // and the serializer writes a zeroed value rather than the id the
            // instance actually holds. There is no value to show and nothing to
            // store, so the panel renders this one locked row with a `None`
            // hint instead of the database's meaningless `nil` default.
            let is_unique_id = kind == ValueKind::UniqueId;
            let round_trippable = kind.round_trippable();
            let datatype_str = descriptor
                .map(|descriptor| clean_type_name(&descriptor.data_type))
                .unwrap_or_else(|| kind.type_name().to_string());
            let is_locked = !row.writable || row.denied || !round_trippable;
            let is_edited = set_props.contains_key(&row.name);
            let default_value = if is_edited {
                None
            } else if let (Some(descriptor), Some(db)) = (descriptor, db_opt) {
                Self::try_resolve_dynamic_default_value(class_name, &row.name, descriptor, db)
            } else {
                crate::defaults::lookup(class_name, &row.name)
            };
            let default_known = !is_unique_id && default_value.is_some();
            let prop_value = if is_edited {
                serde_json::to_value(&set_props[&row.name]).unwrap_or(Value::Null)
            } else if row.name == "Name" && auto_name.is_some() {
                Value::String(auto_name.clone().unwrap())
            } else if row.name == "ClassName" {
                Value::String(class_name.to_string())
            } else if row.name == "Parent" && auto_parent.is_some() {
                Value::String(auto_parent.clone().unwrap())
            } else if row.name == "Source" && auto_source.is_some() {
                Value::String(auto_source.clone().unwrap())
            } else if is_unique_id {
                Value::String(String::new())
            } else if row.name == "BrickColor" && Self::is_basepart_subclass(class_name) {
                // Studio treats BrickColor as an editable view of Color. The
                // project stores Color, so show the palette entry that matches
                // it (or the raw hex when the colour is not in the palette).
                match set_props.get("Color").and_then(|value| value.as_str()) {
                    Some(hex) => Value::String(
                        brick_color_name_for_hex(hex).unwrap_or_else(|| hex.to_string()),
                    ),
                    None => default_value.clone().unwrap_or(Value::Null),
                }
            } else {
                default_value.unwrap_or(Value::Null)
            };

            // A project imported from a model (or hand-edited) may hold an enum
            // as its ordinal. The dropdown matches by item name, so resolve the
            // number here or the panel would silently show the first option.
            let prop_value = match (&prop_value, kind) {
                (Value::Number(number), ValueKind::Enum) => number
                    .as_u64()
                    .and_then(|ordinal| {
                        Self::enum_name_for(class_name, &row.name)
                            .and_then(|name| Self::enum_item_name(&name, ordinal as u32))
                    })
                    .map(Value::String)
                    .unwrap_or(prop_value),
                _ => prop_value,
            };

            let enum_options = match descriptor.map(|descriptor| &descriptor.data_type) {
                Some(rbx_reflection::DataType::Enum(enum_name)) => db_opt
                    .map(|db| enum_options(db, enum_name))
                    .unwrap_or_default(),
                _ => row
                    .enum_name
                    .as_deref()
                    .and_then(|name| db_opt.and_then(|db| enum_options_for(db, name)))
                    .unwrap_or_default(),
            };

            let editor = kind.editor();
            let mut tags_vec: Vec<String> = descriptor
                .map(|descriptor| {
                    descriptor
                        .tags
                        .iter()
                        .map(|tag| format!("{:?}", tag))
                        .collect()
                })
                .unwrap_or_default();
            // The catalogue is the engine's display verdict. rbx-dom's
            // 0.728-era tags disagree in both directions (`TextLabel.TextColor`
            // is Deprecated there, shown in Studio; `Position` is Hidden there,
            // shown in Studio), so those three tags are recomputed rather than
            // inherited.
            tags_vec.retain(|tag| !matches!(tag.as_str(), "Deprecated" | "Hidden" | "ReadOnly"));
            if row.deprecated && !tags_vec.iter().any(|tag| tag == "Deprecated") {
                tags_vec.push("Deprecated".to_string());
            }
            if is_locked && !tags_vec.iter().any(|tag| tag == "ReadOnly") {
                tags_vec.push("ReadOnly".to_string());
            }
            if !row.visible && !tags_vec.iter().any(|tag| tag == "Hidden") {
                tags_vec.push("Hidden".to_string());
            }
            if row.denied && !tags_vec.iter().any(|tag| tag == "Denied") {
                tags_vec.push("Denied".to_string());
            }

            let category = row.category.clone();
            let category_rank = crate::studio_catalog::category_rank(&category);
            let prop_info = json!({
                "type": datatype_str,
                "editor": editor,
                "defaultKnown": default_known,
                "editable": !is_locked && editor != "opaque",
                "readOnlyReason": if is_unique_id {
                    Some("UniqueId is engine-internal and cannot be read or stored by Rovue")
                } else if !round_trippable {
                    Some("Rovue cannot store this type in a project file")
                } else if is_locked {
                    Some("Studio does not let you edit this property")
                } else if editor == "opaque" {
                    Some("Opaque Roblox value is preserved but not edited")
                } else {
                    None::<&str>
                },
                // A locked row whose value cannot be extracted still has
                // something to say: show this hint instead of the row's empty
                // value, and keep the row visible rather than letting the
                // empty-locked-row filter hide it.
                "emptyHint": if is_unique_id { Some("None") } else { None::<&str> },
                "category": category,
                "categoryRank": category_rank,
                "owner": row.owner.clone(),
                "order": order,
                "readOnly": is_locked,
                "roundTrippable": round_trippable,
                "visible": row.visible,
                "provenance": provenance,
                "value": prop_value,
                "edited": is_edited,
                "locked": is_locked,
                "tags": tags_vec,
                "options": enum_options,
            });
            properties_map.insert(row.name.clone(), prop_info);
            order += 1;
        }

        // rbx-dom knows properties the engine snapshot does not (XML aliases
        // and a handful of legacy spellings). Only the debug view asks for
        // them; the panel never shows them.
        if options.include_aliases {
            if let Some(db) = db_opt {
                let mut aliases: Vec<(&str, &rbx_reflection::PropertyDescriptor)> = Vec::new();
                let mut current = Some(class_name);
                while let Some(name) = current {
                    let Some(descriptor) = db.classes.get(name) else {
                        break;
                    };
                    for (property_name, property) in &descriptor.properties {
                        let property_name: &str = property_name;
                        let lower = property_name.to_ascii_lowercase();
                        if !seen.contains_key(&lower) {
                            aliases.push((property_name, property));
                        }
                    }
                    current = descriptor.superclass;
                }
                aliases.sort_by(|a, b| a.0.cmp(b.0));
                for (property_name, property) in aliases {
                    let datatype_str = clean_type_name(&property.data_type);
                    let editor = editor_for_type(&datatype_str);
                    let is_locked = property.tags.contains(&PropertyTag::ReadOnly);
                    let enum_options = match &property.data_type {
                        rbx_reflection::DataType::Enum(enum_name) => enum_options(db, enum_name),
                        _ => Vec::new(),
                    };
                    properties_map.insert(
                        property_name.to_string(),
                        json!({
                            "type": datatype_str,
                            "editor": editor,
                            "defaultKnown": false,
                            "editable": false,
                            "readOnlyReason": "Serialization alias, not a Studio property",
                            "category": "Default",
                            "categoryRank": crate::studio_catalog::category_rank("Default"),
                            "owner": class_name,
                            "order": order,
                            "readOnly": true,
                            "visible": false,
                            "serializationAlias": true,
                            "provenance": provenance,
                            "value": Value::Null,
                            "edited": false,
                            "locked": is_locked,
                            "tags": vec!["Hidden".to_string(), "SerializationAlias".to_string()],
                            "options": enum_options,
                        }),
                    );
                    seen.insert(
                        property_name.to_ascii_lowercase(),
                        (property_name.to_string(), false),
                    );
                    order += 1;
                }
            }
        }

        for (key, value) in set_props {
            if !properties_map.contains_key(key) {
                let prop_value = serde_json::to_value(value).unwrap_or(Value::Null);
                properties_map.insert(
                    key.clone(),
                    json!({
                        "type": "Custom",
                        "editor": "text",
                        "editable": true,
                        "category": "Default",
                        "categoryRank": crate::studio_catalog::category_rank("Default"),
                        "owner": Value::Null,
                        "order": order,
                        "readOnly": false,
                        "visible": false,
                        "custom": true,
                        "provenance": provenance,
                        "value": prop_value,
                        "edited": true,
                        "locked": false,
                        "tags": Vec::<String>::new()
                    }),
                );
                order += 1;
            }
        }

        // Sections in the order the panel draws them: category rank, then
        // category name (`createGeneralFilter`'s comparator). The webview
        // appends Tags and Attributes itself, so they are not listed here.
        let mut section_names: Vec<String> = Vec::new();
        let mut seen_sections: std::collections::HashSet<&str> = std::collections::HashSet::new();
        for info in properties_map.values() {
            if let Some(category) = info.get("category").and_then(Value::as_str) {
                if seen_sections.insert(category) {
                    section_names.push(category.to_string());
                }
            }
        }
        section_names.sort_by(|a, b| {
            crate::studio_catalog::category_rank(a)
                .cmp(&crate::studio_catalog::category_rank(b))
                .then_with(|| a.cmp(b))
        });
        let sections: Vec<Value> = section_names
            .into_iter()
            .map(|category| {
                json!({
                    "name": category,
                    "rank": crate::studio_catalog::category_rank(&category),
                })
            })
            .collect();

        let tab = match options.tab {
            SchemaTab::General => "General",
            SchemaTab::All => "All",
        };

        let needs = |editor: &str| {
            properties_map
                .values()
                .any(|info| info.get("editor").and_then(Value::as_str) == Some(editor))
        };

        let mut output = json!({
            "ClassName": class_name,
            "Tab": tab,
            "StudioVersion": catalog.studio_version.clone(),
            "Provenance": provenance,
            "Sections": sections,
            "Properties": properties_map
        });

        // Static option sets are emitted once per schema, not repeated on every
        // row: a `Part` has one BrickColor row but a class can have dozens.
        if needs("brick-color") {
            output["BrickColors"] = json!(crate::studio_catalog::brick_color_options()
                .into_iter()
                .map(|(name, color, value)| json!({
                    "name": name,
                    "color": color,
                    "value": value,
                }))
                .collect::<Vec<Value>>());
        }
        if needs("font") {
            output["FontWeights"] = json!(FONT_WEIGHTS);
            output["FontStyles"] = json!(FONT_STYLES);
        }
        if needs("tween-info") {
            output["EasingStyles"] = json!(crate::studio_catalog::EASING_STYLES);
            output["EasingDirections"] = json!(crate::studio_catalog::EASING_DIRECTIONS);
        }

        output
    }

    /// The most-derived declaration of `property_name` for a class.
    fn find_property_descriptor<'a>(
        db: &'a rbx_reflection::ReflectionDatabase,
        class_name: &str,
        property_name: &str,
    ) -> Option<&'a rbx_reflection::PropertyDescriptor<'a>> {
        let mut current = Some(class_name);
        while let Some(name) = current {
            let descriptor = db.classes.get(name)?;
            if let Some(property) = descriptor.properties.get(property_name) {
                return Some(property);
            }
            current = descriptor.superclass;
        }
        None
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

/// Convert a value for a catalogue-only property (one the bundled rbx-dom
/// database predates) using the same family model the schema publishes.
/// An enum property that rbx-dom's database does not describe, mapped through
/// the Studio catalogue's enum name.
fn catalogue_enum_variant(
    enum_name: Option<&str>,
    val: &serde_yaml::Value,
) -> Option<rbx_dom_weak::types::Variant> {
    use rbx_dom_weak::types::{Enum, Variant};

    match val {
        serde_yaml::Value::Number(number) => number
            .as_u64()
            .map(|value| Variant::Enum(Enum::from_u32(value as u32))),
        serde_yaml::Value::String(name) => {
            let enum_name = enum_name?;
            let db = get_database().ok()?;
            let descriptor = db.enums.get(enum_name)?;
            let ordinal = *descriptor.items.get(name.trim())?;
            Some(Variant::Enum(Enum::from_u32(ordinal)))
        }
        _ => None,
    }
}

fn catalogue_variant(
    kind: ValueKind,
    val: &serde_yaml::Value,
) -> Option<rbx_dom_weak::types::Variant> {
    use rbx_dom_weak::types::{
        CFrame, Color3, Color3uint8, Content, CustomPhysicalProperties, Matrix3, NumberRange,
        PhysicalProperties, Ray, Region3, Region3int16, UDim, UDim2, Variant, Vector2,
        Vector2int16, Vector3, Vector3int16,
    };

    let string_value = |val: &serde_yaml::Value| match val {
        serde_yaml::Value::String(value) => Some(value.clone()),
        _ => serde_json::to_string(val).ok(),
    };

    match kind {
        ValueKind::Boolean => Some(Variant::Bool(match val {
            serde_yaml::Value::Bool(value) => *value,
            serde_yaml::Value::String(value) => value.eq_ignore_ascii_case("true") || value == "1",
            _ => return None,
        })),
        ValueKind::Number => match val {
            serde_yaml::Value::Number(number) => number
                .as_i64()
                .map(Variant::Int64)
                .or_else(|| number.as_f64().map(Variant::Float64)),
            serde_yaml::Value::String(value) => value
                .parse::<i64>()
                .map(Variant::Int64)
                .or_else(|_| value.parse::<f64>().map(Variant::Float64))
                .ok(),
            _ => None,
        },
        ValueKind::String | ValueKind::ProtectedString => Some(Variant::String(string_value(val)?)),
        ValueKind::Content => Some(Variant::Content(Content::from(string_value(val)?))),
        ValueKind::Color3 => {
            let value = val.as_str()?;
            let (red, green, blue) = parse_color3_components(value).ok()?;
            Some(Variant::Color3(Color3::new(red, green, blue)))
        }
        ValueKind::Color3uint8 => {
            let value = val.as_str()?;
            let (red, green, blue) = parse_color3_bytes(value).ok()?;
            Some(Variant::Color3uint8(Color3uint8::new(red, green, blue)))
        }
        ValueKind::BrickColor => parse_brick_color_variant(val).map(Variant::BrickColor),
        ValueKind::Vector2 => {
            let nums = parse_number_seq(val)?;
            (nums.len() == 2).then(|| Variant::Vector2(Vector2::new(nums[0], nums[1])))
        }
        ValueKind::Vector2int16 => {
            let nums = parse_number_seq(val)?;
            (nums.len() == 2)
                .then(|| Variant::Vector2int16(Vector2int16::new(nums[0] as i16, nums[1] as i16)))
        }
        ValueKind::Vector3 => {
            let nums = parse_number_seq(val)?;
            (nums.len() == 3).then(|| Variant::Vector3(Vector3::new(nums[0], nums[1], nums[2])))
        }
        ValueKind::Vector3int16 => {
            let nums = parse_number_seq(val)?;
            (nums.len() == 3).then(|| {
                Variant::Vector3int16(Vector3int16::new(
                    nums[0] as i16,
                    nums[1] as i16,
                    nums[2] as i16,
                ))
            })
        }
        ValueKind::UDim => {
            let nums = parse_number_seq(val)?;
            (nums.len() == 2).then(|| Variant::UDim(UDim::new(nums[0], nums[1] as i32)))
        }
        ValueKind::UDim2 => {
            let nums = parse_number_seq(val)?;
            (nums.len() == 4).then(|| {
                Variant::UDim2(UDim2::new(
                    UDim::new(nums[0], nums[1] as i32),
                    UDim::new(nums[2], nums[3] as i32),
                ))
            })
        }
        ValueKind::CFrame | ValueKind::OptionalCFrame => {
            let is_optional = kind == ValueKind::OptionalCFrame;
            if is_optional && matches!(val, serde_yaml::Value::Null) {
                return Some(Variant::OptionalCFrame(None));
            }
            let nums = parse_number_seq(val)?;
            let cframe = match nums.len() {
                3 => CFrame::new(
                    Vector3::new(nums[0], nums[1], nums[2]),
                    Matrix3::new(
                        Vector3::new(1.0, 0.0, 0.0),
                        Vector3::new(0.0, 1.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                    ),
                ),
                12 => CFrame::new(
                    Vector3::new(nums[0], nums[1], nums[2]),
                    Matrix3::new(
                        Vector3::new(nums[3], nums[4], nums[5]),
                        Vector3::new(nums[6], nums[7], nums[8]),
                        Vector3::new(nums[9], nums[10], nums[11]),
                    ),
                ),
                _ => return None,
            };
            Some(if is_optional {
                Variant::OptionalCFrame(Some(cframe))
            } else {
                Variant::CFrame(cframe)
            })
        }
        ValueKind::Rect => {
            let nums = parse_number_seq(val)?;
            (nums.len() == 4).then(|| {
                Variant::Rect(rbx_dom_weak::types::Rect::new(
                    Vector2::new(nums[0], nums[1]),
                    Vector2::new(nums[2], nums[3]),
                ))
            })
        }
        ValueKind::Ray => {
            let nums = parse_number_seq(val)?;
            (nums.len() == 6).then(|| {
                Variant::Ray(Ray::new(
                    Vector3::new(nums[0], nums[1], nums[2]),
                    Vector3::new(nums[3], nums[4], nums[5]),
                ))
            })
        }
        ValueKind::Region3 => {
            let nums = parse_number_seq(val)?;
            (nums.len() == 6).then(|| {
                Variant::Region3(Region3::new(
                    Vector3::new(nums[0], nums[1], nums[2]),
                    Vector3::new(nums[3], nums[4], nums[5]),
                ))
            })
        }
        ValueKind::Region3int16 => {
            let nums = parse_number_seq(val)?;
            (nums.len() == 6).then(|| {
                Variant::Region3int16(Region3int16::new(
                    Vector3int16::new(nums[0] as i16, nums[1] as i16, nums[2] as i16),
                    Vector3int16::new(nums[3] as i16, nums[4] as i16, nums[5] as i16),
                ))
            })
        }
        ValueKind::NumberRange => {
            let nums = parse_number_seq(val)?;
            (nums.len() == 2).then(|| Variant::NumberRange(NumberRange::new(nums[0], nums[1])))
        }
        ValueKind::NumberSequence => {
            parse_number_sequence_variant(val).map(Variant::NumberSequence)
        }
        ValueKind::ColorSequence => parse_color_sequence_variant(val).map(Variant::ColorSequence),
        ValueKind::Faces => parse_faces_variant(val).map(Variant::Faces),
        ValueKind::Axes => parse_axes_variant(val).map(Variant::Axes),
        ValueKind::Font => parse_font_variant(val).map(Variant::Font),
        ValueKind::PhysicalProperties => {
            if let serde_yaml::Value::String(value) = val {
                if value.eq_ignore_ascii_case("default") {
                    return Some(Variant::PhysicalProperties(PhysicalProperties::Default));
                }
            }
            let nums = parse_number_seq(val)?;
            (nums.len() >= 5).then(|| {
                Variant::PhysicalProperties(
                    CustomPhysicalProperties::new(nums[0], nums[1], nums[2], nums[3], nums[4], 0.0)
                        .into(),
                )
            })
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

/// The `#RRGGBB` spelling of a BrickColor value, for classes whose canonical
/// colour is `Color`.
fn brick_color_hex(val: &serde_yaml::Value) -> Option<String> {
    let color = parse_brick_color_variant(val)?.to_color3uint8();
    Some(format!("#{:02X}{:02X}{:02X}", color.r, color.g, color.b))
}

/// The palette name whose RGB exactly matches `hex`, if any. This is how the
/// panel keeps Studio's BrickColor row in sync with the canonical `Color`.
fn brick_color_name_for_hex(hex: &str) -> Option<String> {
    let wanted = hex.trim().trim_start_matches('#');
    crate::studio_catalog::brick_color_options()
        .into_iter()
        .find(|(_, color, _)| color.trim_start_matches('#').eq_ignore_ascii_case(wanted))
        .map(|(name, _, _)| name)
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
    // Byte spellings first, so a six-digit hex keeps its exact bytes and an
    // integer triple keeps meaning 0..255.
    if let Ok((r, g, b)) = parse_color3_bytes(s) {
        return Ok((r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0));
    }
    // A raw float triple is a direct component value; it must be read before
    // the shared parser, which would otherwise round it into bytes.
    if s.contains(',') {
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
        return Err(());
    }
    // Everything else is the shared Color3 spelling table: three-digit hex and
    // named colours that the build path used to drop (`Color3: #FFF`). Reusing
    // `RobloxTypeParser` keeps one spelling table for the whole codebase.
    if let Ok(serde_yaml::Value::String(hex)) = crate::types::RobloxTypeParser::parse_color3(s) {
        if let Ok((r, g, b)) = parse_color3_bytes(&hex) {
            return Ok((r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0));
        }
    }
    Err(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::defaults::DefaultRegistry;

    #[test]
    fn opaque_defaults_read_as_values_not_dependency_dumps() {
        assert_eq!(
            parse_variant_debug_text("UniqueId(UniqueId { index: 0, time: 0, random: 0 })", None),
            json!("nil")
        );
        assert_eq!(
            parse_variant_debug_text(
                "UniqueId(UniqueId { index: 2, time: 16, random: 255 })",
                None
            ),
            json!("00000000000000ff0000001000000002")
        );
        assert_eq!(
            parse_variant_debug_text(
                "SecurityCapabilities(SecurityCapabilities { value: 0 })",
                None
            ),
            json!("None")
        );
        assert_eq!(
            parse_variant_debug_text(
                "SecurityCapabilities(SecurityCapabilities { value: 5 })",
                None
            ),
            json!("0x0000000000000005")
        );
        assert_eq!(
            parse_variant_debug_text("BinaryString(BinaryString { buffer: [1, 2, 171] })", None),
            json!("3 byte(s) · 01 02 AB")
        );
        assert_eq!(
            parse_variant_debug_text("SharedString(SharedString { data: None, hash: abc })", None),
            json!("")
        );
        assert_eq!(
            parse_variant_debug_text("MaterialColors(MaterialColors { inner: {} })", None),
            json!("Default")
        );
    }

    #[test]
    fn every_visible_default_is_free_of_dependency_field_names() {
        // The panel shows this string verbatim. A `Debug` dump leaking
        // `index: 0, time: 0` (or a byte array) is the bug this guards.
        const OPAQUE_PREFIXES: &[&str] = &[
            "UniqueId(",
            "SecurityCapabilities(",
            "MaterialColors(",
            "BinaryString(",
            "SharedString(",
            "NetAssetRef(",
        ];

        let catalog = crate::studio_catalog::StudioCatalog::bundled();
        let Ok(db) = get_database() else {
            return;
        };
        let mut checked = 0;
        for (class_name, class) in &catalog.classes {
            for row in &class.rows {
                let Some(descriptor) =
                    ReflectionEngine::find_property_descriptor(db, class_name, &row.name)
                else {
                    continue;
                };
                let Some(value) = ReflectionEngine::resolve_database_default_value(
                    class_name, &row.name, descriptor, db,
                ) else {
                    continue;
                };
                let Some(text) = value.as_str() else {
                    continue;
                };
                assert!(
                    !text.contains("{ ") && !text.contains("buffer: ["),
                    "{class_name}.{} still reads as a dependency dump: {text}",
                    row.name
                );
                assert!(
                    !OPAQUE_PREFIXES
                        .iter()
                        .any(|prefix| text.starts_with(prefix)),
                    "{class_name}.{} still returns the raw dump: {text}",
                    row.name
                );
                checked += 1;
            }
        }
        assert!(
            checked > 500,
            "expected the database to describe many defaults, checked {checked}"
        );
    }

    #[test]
    fn every_reflection_database_type_has_a_kind_and_an_editor() {
        let Ok(db) = get_database() else {
            return;
        };
        let mut seen = std::collections::BTreeSet::new();
        for class in db.classes.values() {
            for property in class.properties.values() {
                seen.insert(clean_type_name(&property.data_type));
            }
        }
        assert!(seen.len() > 20, "expected every value family, saw {seen:?}");
        for name in seen {
            // rbx-dom's internal pseudo-properties. Rovue keeps tags and
            // attributes in their own meta.yaml blocks, never as a property
            // value, and Studio's panel has no row for either.
            if matches!(name.as_str(), "Tags" | "Attributes") {
                continue;
            }
            let kind = crate::studio_catalog::ValueKind::from_types(&name, &name);
            assert_ne!(
                kind,
                crate::studio_catalog::ValueKind::Unknown,
                "reflection type {name} has no ValueKind"
            );
            assert!(!kind.editor().is_empty(), "{name} has no editor");
        }
    }

    #[test]
    fn numeric_enum_values_resolve_to_item_names() {
        assert_eq!(
            ReflectionEngine::enum_name_for("Part", "Shape").as_deref(),
            Some("PartType")
        );
        assert_eq!(
            ReflectionEngine::enum_item_name("PartType", 2).as_deref(),
            Some("Cylinder")
        );

        // A model stores the ordinal; the panel must show the name.
        let mut properties = BTreeMap::new();
        properties.insert("Shape".to_string(), serde_yaml::Value::Number(2.into()));
        properties.insert(
            "Material".to_string(),
            serde_yaml::Value::String("Plastic".to_string()),
        );
        let schema = ReflectionEngine::get_full_schema("Part", &properties, false);
        assert_eq!(schema["Properties"]["Shape"]["value"], "Cylinder");
        assert_eq!(schema["Properties"]["Material"]["value"], "Plastic");

        // And the build turns the name back into the ordinal.
        assert_eq!(
            catalogue_enum_variant(
                Some("PartType"),
                &serde_yaml::Value::String("Cylinder".into())
            ),
            Some(rbx_dom_weak::types::Variant::Enum(
                rbx_dom_weak::types::Enum::from_u32(2)
            ))
        );
    }

    #[test]
    fn every_enum_row_knows_its_enum() {
        let catalog = crate::studio_catalog::StudioCatalog::bundled();
        let Ok(db) = get_database() else {
            return;
        };
        for (class_name, entry) in &catalog.classes {
            for row in &entry.rows {
                if row.kind() != crate::studio_catalog::ValueKind::Enum {
                    continue;
                }
                assert!(
                    row.enum_name.is_some(),
                    "{class_name}.{} is an enum without an enum name",
                    row.name
                );
                // A descriptorless row is the case where only the catalogue can
                // answer; the build path relies on that answer.
                if ReflectionEngine::find_property_descriptor(db, class_name, &row.name).is_none() {
                    assert_eq!(
                        ReflectionEngine::enum_name_for(class_name, &row.name),
                        row.enum_name,
                        "{class_name}.{} lost its catalogue enum name",
                        row.name
                    );
                }
            }
        }
    }

    /// The class that actually declares `property` on `class_name`'s chain,
    /// which is where the audit counts the property.
    fn declaring_class<'a>(
        db: &'a rbx_reflection::ReflectionDatabase,
        class_name: &'a str,
        property: &str,
    ) -> &'a str {
        let mut current = Some(class_name);
        while let Some(name) = current {
            let Some(descriptor) = db.classes.get(name) else {
                break;
            };
            if descriptor.properties.contains_key(property) {
                return name;
            }
            current = descriptor.superclass;
        }
        panic!("{class_name}.{property} is not declared anywhere");
    }

    #[test]
    fn a_capture_on_a_subclass_covers_the_class_that_declares_the_property() {
        // The engine is asked about `Script`, but the database declares
        // `Enabled` further up the chain. Counting the capture only under the
        // instantiated class name is how a real capture ended up invisible in
        // the report.
        let db = get_database().expect("the bundled reflection database");
        let declaring = declaring_class(db, "Script", "Enabled");

        let mut capture = DefaultRegistry::with_origin(None, None);
        capture.insert("Script", "Enabled", json!(true));

        let pairs = ReflectionEngine::captured_pairs(db, Some(&capture));
        assert!(pairs.contains(&("Script".to_string(), "Enabled".to_string())));
        assert!(
            pairs.contains(&(declaring.to_string(), "Enabled".to_string())),
            "a captured Script.Enabled must answer for {declaring}.Enabled too"
        );
        assert!(
            !pairs.contains(&("Script".to_string(), "Archivable".to_string())),
            "only captured properties may be reported as known"
        );

        // And with no capture at all nothing is claimed to be known, so the
        // report stays honest when Studio has never answered.
        assert!(ReflectionEngine::captured_pairs(db, None).is_empty());
    }

    #[test]
    fn derived_and_read_only_properties_are_not_written_from_a_snapshot() {
        // Derived from the assembly: `part.Mass = 5` raises "Property is read
        // only" in Studio, so the engine's `Permits.Write` says no.
        assert!(!ReflectionEngine::is_writable_property("Part", "Mass"));
        // `Position` *is* settable in Studio (`part.Position = ...` works), so
        // it is writable — but it is a lossy view of `CFrame`, dropped as a
        // derived alias rather than as an unwritable property.
        assert!(ReflectionEngine::is_writable_property("Part", "Position"));
        assert!(ReflectionEngine::is_derived_alias_property(
            "Part", "Position"
        ));
        // The canonical form stays.
        assert!(ReflectionEngine::is_writable_property("Part", "CFrame"));
        // `Model.Scale` is not a member of `Model` in Studio 0.747 at all
        // (`Scale is not a valid member of Model`), so nothing can write it.
        assert!(!ReflectionEngine::is_writable_property("Model", "Scale"));

        // `BasePart.Rotation` duplicates the CFrame matrix...
        assert!(ReflectionEngine::is_derived_alias_property(
            "Part", "Rotation"
        ));
        assert!(ReflectionEngine::is_derived_alias_property(
            "Part",
            "Color3uint8"
        ));
        // ...while a decal's Rotation is a real, independent value.
        assert!(!ReflectionEngine::is_derived_alias_property(
            "Decal", "Rotation"
        ));
    }

    #[test]
    fn schema_sections_follow_the_studio_category_ranking() {
        let schema = ReflectionEngine::get_full_schema("TextLabel", &BTreeMap::new(), false);
        let sections: Vec<&str> = schema["Sections"]
            .as_array()
            .expect("sections array")
            .iter()
            .filter_map(|section| section["name"].as_str())
            .collect();
        assert_eq!(
            sections,
            vec![
                "Appearance",
                "Data",
                "Behavior",
                "Debugging",
                "Localization",
                "Permissions",
                "Selection",
                "State",
                "Text",
            ],
            "unknown categories share Default's rank and then sort by name"
        );

        // Rows carry a global order, so the webview can rebuild the exact
        // sequence without relying on JSON object insertion order.
        let properties = schema["Properties"].as_object().expect("properties");
        let mut ordered: Vec<(u64, &str)> = properties
            .iter()
            .map(|(name, info)| (info["order"].as_u64().expect("order"), name.as_str()))
            .collect();
        ordered.sort();
        let ranks: Vec<u64> = ordered
            .iter()
            .map(|(_, name)| properties[*name]["categoryRank"].as_u64().unwrap())
            .collect();
        assert!(ranks.windows(2).all(|pair| pair[0] <= pair[1]));
    }

    #[test]
    fn catalogue_answers_class_and_property_validity() {
        // `ExplorerIconContent` did not exist in the bundled 0.728 database;
        // without the catalogue `rovue set`/`check` would reject a property the
        // Studio panel shows.
        let properties = ReflectionEngine::get_valid_properties_for_class("Folder");
        assert!(
            properties.contains("ExplorerIconContent"),
            "the catalogue must validate engine-only properties: {properties:?}"
        );
        assert!(ReflectionEngine::is_valid_class_name("Folder"));
        assert!(!ReflectionEngine::is_valid_class_name("NotAClass"));
        assert_eq!(
            ReflectionEngine::get_property_type("Folder", "ExplorerIconContent").as_deref(),
            Some("ContentId"),
            "set must parse an engine-only value with the catalogue's type"
        );
    }

    #[test]
    fn engine_only_properties_reach_the_schema() {
        let schema = ReflectionEngine::get_full_schema("Folder", &BTreeMap::new(), false);
        let icon = &schema["Properties"]["ExplorerIconContent"];
        assert_eq!(icon["type"], "ContentId");
        assert_eq!(icon["editor"], "content");
        assert_eq!(icon["visible"], true);
        assert_eq!(icon["category"], "Appearance");
    }

    #[test]
    fn stored_hidden_rows_keep_their_catalogue_identity() {
        // `FormFactor` is stored by the importer but Studio's General tab
        // hides it. It must come back as Studio's real row (Part category,
        // enum editor, Hidden tag), not as a generic custom `Default` textbox.
        let mut props = BTreeMap::new();
        props.insert(
            "FormFactor".to_string(),
            serde_yaml::Value::String("Symmetric".to_string()),
        );
        let schema = ReflectionEngine::get_full_schema("Part", &props, false);
        let row = &schema["Properties"]["FormFactor"];
        assert_eq!(row["category"], "Part");
        assert_eq!(row["editor"], "enum");
        assert_eq!(row["visible"], false);
        assert!(
            row.get("custom").is_none(),
            "a known catalogue row must not become a custom row: {row}"
        );
        let tags = row["tags"].as_array().expect("tags array");
        assert!(
            tags.iter().any(|tag| tag == "Hidden"),
            "the row is still hidden: {tags:?}"
        );
        assert_eq!(row["value"], "Symmetric");
    }

    #[test]
    fn catalogue_tags_override_stale_database_tags() {
        // rbx-dom marks TextColor Deprecated and Hidden; Studio 0.747 still
        // lists it in the Text section, so the schema must not call it hidden
        // or deprecated.
        let schema = ReflectionEngine::get_full_schema("TextLabel", &BTreeMap::new(), false);
        let text_color = &schema["Properties"]["TextColor"];
        assert_eq!(text_color["visible"], true);
        let tags = text_color["tags"].as_array().expect("tags array");
        assert!(!tags.iter().any(|tag| tag == "Deprecated"));
        assert!(!tags.iter().any(|tag| tag == "Hidden"));

        // The reverse direction: a row Studio greys out is read-only even when
        // the database has no `ReadOnly` tag for it.
        let part = ReflectionEngine::get_full_schema("Part", &BTreeMap::new(), false);
        assert_eq!(part["Properties"]["Mass"]["readOnly"], true);
        assert_eq!(part["Properties"]["Position"]["readOnly"], false);
    }

    #[test]
    fn every_catalogue_type_maps_to_a_real_editor() {
        // Spot-check one row per family that used to fall back to a plain text
        // box. If a new Studio type appears, the catalogue test above fails
        // first; this one proves the schema actually forwards the editor.
        let cases = [
            ("Beam", "Transparency", "number-sequence"),
            ("Beam", "Color", "color-sequence"),
            ("ImageLabel", "SliceCenter", "rect"),
            ("RayValue", "Value", "ray"),
            ("Part", "BrickColor", "brick-color"),
            ("BubbleChatConfiguration", "FontFace", "font"),
            ("ArcHandles", "Axes", "axes"),
            ("Handles", "Faces", "faces"),
            (
                "BasePart",
                "CustomPhysicalProperties",
                "physical-properties",
            ),
            ("AudioEmitter", "DistanceAttenuationBounds", "number-range"),
            ("UICorner", "CornerRadius", "udim"),
            ("TextChatMessage", "Timestamp", "date-time"),
            ("Tween", "TweenInfo", "tween-info"),
        ];

        for (class_name, property_name, editor) in cases {
            let schema = ReflectionEngine::get_full_schema(class_name, &BTreeMap::new(), false);
            let descriptor = &schema["Properties"][property_name];
            assert_eq!(
                descriptor["editor"], editor,
                "{class_name}.{property_name} should use the {editor} editor: {descriptor}"
            );
        }
    }

    #[test]
    fn families_without_a_disk_representation_are_read_only() {
        for (class_name, property_name, kind_name) in [
            ("TextChatMessage", "Timestamp", "DateTime"),
            ("Tween", "TweenInfo", "TweenInfo"),
            ("Path2D", "SelectedControlPointData", "Path2DControlPoint"),
            ("PackageLink", "SerializedDefaultAttributes", "BinaryString"),
        ] {
            let schema = ReflectionEngine::get_full_schema(class_name, &BTreeMap::new(), false);
            let descriptor = &schema["Properties"][property_name];
            assert_eq!(descriptor["type"], kind_name);
            assert_eq!(
                descriptor["readOnly"], true,
                "{class_name}.{property_name} must not look editable"
            );
            assert_eq!(descriptor["roundTrippable"], false);
            assert!(
                descriptor["readOnlyReason"]
                    .as_str()
                    .is_some_and(|reason| reason.contains("cannot store")),
                "the reason should say why: {descriptor}"
            );
            assert!(
                !ReflectionEngine::serializable_properties_map()
                    .get(class_name)
                    .is_some_and(|properties| properties.iter().any(|name| name == property_name)),
                "{class_name}.{property_name} must not be captured"
            );
        }
    }

    #[test]
    fn brick_color_palette_is_emitted_once_per_schema() {
        let schema = ReflectionEngine::get_full_schema("Part", &BTreeMap::new(), false);
        let colors = schema["BrickColors"]
            .as_array()
            .expect("Part has a BrickColor row");
        assert!(colors.len() > 100);
        assert!(colors
            .iter()
            .any(|entry| entry["name"] == "Medium stone grey"));
        assert!(colors.iter().all(|entry| entry["color"]
            .as_str()
            .is_some_and(|color| color.starts_with('#'))));

        // A class without a BrickColor row does not pay for the palette.
        let folder = ReflectionEngine::get_full_schema("Folder", &BTreeMap::new(), false);
        assert!(folder.get("BrickColors").is_none());
    }

    #[test]
    fn storage_refusal_explains_both_kinds_of_exclusion() {
        assert_eq!(ReflectionEngine::storage_refusal("Part", "Color"), None);

        let denied = ReflectionEngine::storage_refusal("Script", "Source")
            .expect("Studio removes the Source row");
        assert!(denied.contains("removed"), "{denied}");

        let unrepresentable = ReflectionEngine::storage_refusal("Tween", "TweenInfo")
            .expect("TweenInfo has no rbx-dom representation");
        assert!(unrepresentable.contains("TweenInfo"), "{unrepresentable}");
        assert!(
            unrepresentable.contains("cannot store"),
            "{unrepresentable}"
        );
    }

    #[test]
    fn blacklisted_rows_are_not_writable() {
        assert!(!ReflectionEngine::is_writable_property(
            "Instance",
            "SecurityCapabilities"
        ));
        assert!(!ReflectionEngine::is_writable_property("Script", "Source"));
        assert!(!ReflectionEngine::is_writable_property("Part", "Mass"));
        assert!(ReflectionEngine::is_writable_property("Part", "Color"));
    }

    #[test]
    fn brick_color_row_follows_the_canonical_color() {
        let mut properties = BTreeMap::new();
        properties.insert(
            "Color".to_string(),
            serde_yaml::Value::String("#FF0000".to_string()),
        );
        let schema = ReflectionEngine::get_full_schema("Part", &properties, false);
        assert_eq!(schema["Properties"]["BrickColor"]["value"], "Really red");
    }

    #[test]
    fn brick_color_writes_the_canonical_color_on_a_basepart() {
        let mut properties = BTreeMap::new();
        let key = ReflectionEngine::upsert_property(
            "Part",
            &mut properties,
            "BrickColor",
            serde_yaml::Value::String("Really red".to_string()),
            false,
        )
        .expect("BrickColor is a valid Part property");
        assert_eq!(key, "Color");
        assert_eq!(
            properties.get("Color").and_then(|v| v.as_str()),
            Some("#FF0000")
        );
        assert!(!properties.contains_key("BrickColor"));
    }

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
        assert!(
            part_props.contains(&"Position".to_string()),
            "Position is visible in Studio, so it must receive a captured default"
        );
        assert!(
            !part_props.contains(&"UniqueId".to_string()),
            "UniqueId is readable in the panel but must never be serialized"
        );
        assert!(
            part_props.contains(&"Mass".to_string()),
            "Mass is capturable even though is_writable_property keeps it out of meta.yaml"
        );

        // A 0.747 engine property the bundled 0.728 database does not know:
        // the catalogue still has to put it in the capture map.
        let folder_props = map.get("Folder").expect("Folder class should exist");
        assert!(
            folder_props.contains(&"ExplorerIconContent".to_string()),
            "the catalogue must carry engine-only properties: {folder_props:?}"
        );

        // The two rows Studio never shows on a script.
        let script_props = map.get("Script").expect("Script class should exist");
        assert!(!script_props.contains(&"Source".to_string()));
        assert!(!script_props.contains(&"Disabled".to_string()));
        assert!(script_props.contains(&"Enabled".to_string()));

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

    #[test]
    fn a_default_captured_on_a_superclass_is_recognized_for_a_subclass() {
        // `Color` is declared on `BasePart`, while a capture is keyed by the
        // class the engine instantiated. A `Part` instance must still see the
        // superclass's captured default as its own, or the write path would
        // restate it on every instance.
        let mut capture = DefaultRegistry::with_origin(None, None);
        capture.insert("BasePart", "Color", json!("#A3A2A5"));

        assert!(
            ReflectionEngine::is_captured_default_in(
                "Part",
                "Color",
                &json!("#A3A2A5"),
                Some(&capture)
            ),
            "a BasePart default must answer for a Part instance"
        );
        assert!(
            !ReflectionEngine::is_captured_default_in(
                "Part",
                "Color",
                &json!("#FFFFFF"),
                Some(&capture)
            ),
            "a value that is not the captured default stays"
        );
        assert!(
            !ReflectionEngine::is_captured_default_in("Part", "Color", &json!("#A3A2A5"), None),
            "with no capture nothing is a default"
        );
    }

    #[test]
    fn archivable_true_is_a_builtin_default_even_without_a_capture() {
        // The ownership bit is `true` on every fresh instance, and the public
        // dump does not describe it; a capture that omits the row must not make
        // `Archivable: true` survive in every file.
        assert!(ReflectionEngine::is_captured_default_in(
            "Part",
            "Archivable",
            &json!(true),
            None
        ));
        assert!(ReflectionEngine::is_captured_default_in(
            "Model",
            "archivable",
            &json!(true),
            None
        ));
        assert!(
            !ReflectionEngine::is_captured_default_in("Part", "Archivable", &json!(false), None),
            "a chosen `false` is not the default and must stay"
        );

        let yaml = |text: &str| serde_yaml::from_str::<serde_yaml::Value>(text).unwrap();
        assert!(ReflectionEngine::is_captured_default_yaml_in(
            "Part",
            "Archivable",
            &yaml("true"),
            None
        ));
        assert!(!ReflectionEngine::is_captured_default_yaml_in(
            "Part",
            "Archivable",
            &yaml("false"),
            None
        ));
    }

    #[test]
    fn unique_id_is_a_locked_empty_row_with_a_none_hint() {
        // There is no value to extract: scripts cannot read it and the
        // serializer writes a zeroed id. The panel shows a locked empty row
        // with a hint, and nothing about it can reach a `meta.yaml`.
        let schema = ReflectionEngine::get_full_schema("Part", &BTreeMap::new(), false);
        let unique = &schema["Properties"]["UniqueId"];

        assert_eq!(unique["value"], json!(""));
        assert_eq!(unique["readOnly"], json!(true));
        assert_eq!(unique["editable"], json!(false));
        assert_eq!(unique["emptyHint"], json!("None"));
        assert_eq!(unique["defaultKnown"], json!(false));
        assert_eq!(unique["editor"], json!("opaque"));
        assert!(
            unique["readOnlyReason"]
                .as_str()
                .is_some_and(|reason| reason.contains("UniqueId")),
            "the row must explain why it is locked: {unique}"
        );
    }

    #[test]
    fn a_yaml_value_compares_to_its_captured_default_by_value_not_spelling() {
        let mut capture = DefaultRegistry::with_origin(None, None);
        capture.insert("Part", "Anchored", json!(false));
        capture.insert("Part", "Size", json!("4, 1, 2"));
        capture.insert("Part", "Material", json!("Plastic"));
        capture.insert("Part", "Color", json!("#A3A2A5"));
        capture.insert("Part", "Transparency", json!(0));

        let yaml = |text: &str| serde_yaml::from_str::<serde_yaml::Value>(text).unwrap();

        // The canonical spelling, a hand-edited spelling and the JSON-number
        // spelling of the same values all match.
        assert!(ReflectionEngine::is_captured_default_yaml_in(
            "Part",
            "Anchored",
            &yaml("false"),
            Some(&capture)
        ));
        assert!(ReflectionEngine::is_captured_default_yaml_in(
            "Part",
            "Size",
            &yaml("\"4,1,2\""),
            Some(&capture)
        ));
        assert!(ReflectionEngine::is_captured_default_yaml_in(
            "Part",
            "Material",
            &yaml("Plastic"),
            Some(&capture)
        ));
        assert!(ReflectionEngine::is_captured_default_yaml_in(
            "Part",
            "Color",
            &yaml("\"#a3a2a5\""),
            Some(&capture)
        ));
        assert!(ReflectionEngine::is_captured_default_yaml_in(
            "Part",
            "Transparency",
            &yaml("0.0"),
            Some(&capture)
        ));

        // A real value is not a default, and no capture means no answer.
        assert!(!ReflectionEngine::is_captured_default_yaml_in(
            "Part",
            "Anchored",
            &yaml("true"),
            Some(&capture)
        ));
        assert!(!ReflectionEngine::is_captured_default_yaml_in(
            "Part",
            "Anchored",
            &yaml("false"),
            None
        ));
    }

    #[test]
    fn protected_properties_apply_to_subclasses_but_not_stranger_classes() {
        // `Instance` entries walk the superclass chain: every instance owns
        // `UniqueId`, even though the database declares it on `Instance`.
        assert!(
            ReflectionEngine::is_protected_property("Part", "UniqueId"),
            "an Instance-level protected property must cover a Part"
        );
        assert!(
            ReflectionEngine::is_protected_property("Model", "UniqueId"),
            "an Instance-level protected property must cover a Model"
        );
        // `Archivable` is a *built-in default* rather than a protected row, so
        // its default value must be removable everywhere.
        assert!(!ReflectionEngine::is_protected_property(
            "Part",
            "Archivable"
        ));
        assert!(!ReflectionEngine::is_protected_property(
            "Model",
            "Archivable"
        ));
        // Exact-class entries stay exact: a `Lighting` property is not a
        // `Part` property merely because the name matches.
        assert!(ReflectionEngine::is_protected_property(
            "Lighting",
            "Brightness"
        ));
        assert!(
            !ReflectionEngine::is_protected_property("Part", "Brightness"),
            "a Lighting property is not protected on Part"
        );
        assert!(ReflectionEngine::is_protected_property("Model", "Scale"));
        assert!(!ReflectionEngine::is_protected_property("Part", "Scale"));
    }

    #[test]
    fn the_protected_list_is_separate_from_never_treated_as_default() {
        // `never_treated_as_default` names structural source-of-truth
        // properties; the protected list is a compatibility list. Keeping them
        // separate is the point, so neither should imply the other.
        assert!(ReflectionEngine::never_treated_as_default("Source"));
        assert!(
            !ReflectionEngine::is_protected_property("Script", "Source"),
            "the compatibility list must not re-declare a never-default property"
        );
        assert!(ReflectionEngine::is_protected_property(
            "Model",
            "WorldPivotData"
        ));
        assert!(!ReflectionEngine::never_treated_as_default(
            "WorldPivotData"
        ));
    }

    #[test]
    fn protected_properties_map_is_pre_expanded_and_serializable_only() {
        let map = ReflectionEngine::protected_properties_map();
        assert!(
            map.values()
                .all(|props| !props.iter().any(|property| property == "Archivable")),
            "Archivable is a built-in default, never a protected row"
        );
        // `Model.Scale` / `Model.WorldPivotData` are protected (see the
        // predicate test) but the database marks them read-only/hidden, so they
        // are correctly *not* advertised: the handshake map is restricted to the
        // properties it already serializes.
        assert!(
            !map.get("Model").is_some_and(|props| props
                .iter()
                .any(|property| property == "Scale" || property == "WorldPivotData")),
            "a non-serializable protected property must not reach the handshake"
        );
        assert!(
            map.get("Lighting")
                .is_some_and(|props| props.contains(&"Brightness".to_string())),
            "Lighting.Brightness must be advertised"
        );
        // `UniqueId` is filtered out of the serialized property map, so it is
        // never advertised even though it is protected.
        assert!(
            map.values()
                .all(|props| !props.iter().any(|property| property == "UniqueId")),
            "the handshake map must be restricted to serialized properties"
        );
    }

    #[test]
    fn default_values_equal_ignores_integer_float_spelling() {
        assert!(default_values_equal(&json!(1), &json!(1.0)));
        assert!(default_values_equal(&json!(1.5), &json!(1.5)));
        assert!(!default_values_equal(&json!(1), &json!(2)));
        assert!(!default_values_equal(&json!(true), &json!(1)));
    }

    #[test]
    fn property_to_variant_accepts_short_hex_and_named_colors() {
        use rbx_dom_weak::types::{Color3, Variant};

        let yaml = |text: &str| serde_yaml::Value::String(text.to_string());

        // `#FFF` used to vanish from a build; it must expand to white.
        assert_eq!(
            ReflectionEngine::property_to_variant("Part", "Color", &yaml("#FFF")),
            Some(Variant::Color3(Color3::new(1.0, 1.0, 1.0)))
        );

        // A named colour resolves through the shared spelling table.
        assert_eq!(
            ReflectionEngine::property_to_variant("Part", "Color", &yaml("maroon")),
            Some(Variant::Color3(Color3::new(128.0_f32 / 255.0, 0.0, 0.0,)))
        );

        // A six-digit hex is unchanged.
        assert_eq!(
            ReflectionEngine::property_to_variant("Part", "Color", &yaml("#800000")),
            Some(Variant::Color3(Color3::new(128.0_f32 / 255.0, 0.0, 0.0,)))
        );

        // A float triple keeps its exact components rather than being rounded
        // into bytes.
        assert_eq!(
            ReflectionEngine::property_to_variant("Part", "Color", &yaml("0.5, 0.25, 0.125")),
            Some(Variant::Color3(Color3::new(0.5, 0.25, 0.125)))
        );
    }
}

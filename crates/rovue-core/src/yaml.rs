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

    /// The Roblox name when it differs from the directory name.
    ///
    /// Roblox allows two siblings with the same name and names containing
    /// characters a filesystem cannot hold. The directory is therefore a
    /// storage key, not the source of truth: duplicates become `Foo (1)` and
    /// `Foo (2)` on disk and both keep `Name: Foo` here. An absent value means
    /// the directory name is the instance name, which keeps every existing
    /// project unchanged.
    #[serde(rename = "Name", default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,

    #[serde(
        rename = "Properties",
        default,
        skip_serializing_if = "BTreeMap::is_empty"
    )]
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
            name: None,
            properties: BTreeMap::new(),
            attributes: None,
            tags: None,
        }
    }

    pub fn load_from_file(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Err(RovueError::InvalidMetaFile(path.display().to_string()));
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
        let mut name = None;
        let mut properties = BTreeMap::new();
        let mut attributes = None;
        let mut tags = None;

        if let serde_yaml::Value::Mapping(map) = raw_val {
            for (k, v) in map {
                let key_str = k.as_str().unwrap_or_default();
                match key_str {
                    "ClassName" => {
                        if let Some(s) = v.as_str() {
                            class_name = s.to_string();
                        }
                    }
                    "Name" => {
                        if let Some(s) = v.as_str() {
                            if !s.is_empty() {
                                name = Some(s.to_string());
                            }
                        }
                    }
                    "Properties" => {
                        if let serde_yaml::Value::Mapping(p_map) = v {
                            for (pk, pv) in p_map {
                                if let Some(pk_str) = pk.as_str() {
                                    properties.insert(pk_str.to_string(), normalize_value(pv));
                                }
                            }
                        }
                    }
                    "Attributes" => {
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
                    "Tags" => {
                        if let serde_yaml::Value::Sequence(seq) = v {
                            let tag_list = seq
                                .into_iter()
                                .filter_map(|t| t.as_str().map(|s| s.to_string()))
                                .collect();
                            tags = Some(tag_list);
                        }
                    }
                    other => {
                        // A top-level key that is not one of the known keys is
                        // a typo (`Propertes:`), and folding it into `properties`
                        // would silently turn it into a real property. Refuse
                        // it instead so the mistake surfaces.
                        return Err(RovueError::Generic(format!(
                            "Unknown top-level key '{other}' in meta.yaml. Expected ClassName, Name, Properties, Attributes or Tags."
                        )));
                    }
                }
            }
        }

        let mut canonical_properties = properties;
        let property_keys: Vec<String> = canonical_properties.keys().cloned().collect();
        for key in property_keys {
            let canonical_key =
                crate::reflection::ReflectionEngine::canonicalize_property_name(&class_name, &key);
            if canonical_key != key {
                if let Some(value) = canonical_properties.remove(&key) {
                    canonical_properties.entry(canonical_key).or_insert(value);
                }
            }
        }

        Ok(Self {
            class_name,
            name,
            properties: canonical_properties,
            attributes,
            tags,
        })
    }

    pub fn to_string(&self) -> Result<String> {
        let mut out = String::new();
        out.push_str(&format!(
            "ClassName: {}\n",
            quote_yaml_scalar(&self.class_name)
        ));

        if let Some(ref name) = self.name {
            out.push_str(&format!("Name: {}\n", quote_yaml_scalar(name)));
        }

        if let Some(ref tags) = self.tags {
            if !tags.is_empty() {
                out.push_str("Tags:\n");
                for tag in tags {
                    out.push_str(&format!("  - {}\n", quote_yaml_scalar(tag)));
                }
            }
        }

        if !self.properties.is_empty() {
            out.push_str("Properties:\n");
            for (k, v) in &self.properties {
                let trimmed = format_yaml_value(v)?;
                if trimmed.contains('\n') {
                    out.push_str(&format!("  {}:\n", quote_yaml_scalar(k)));
                    for line in trimmed.lines() {
                        out.push_str(&format!("    {}\n", line));
                    }
                } else {
                    out.push_str(&format!("  {}: {}\n", quote_yaml_scalar(k), trimmed));
                }
            }
        }

        if let Some(ref attrs) = self.attributes {
            if !attrs.is_empty() {
                out.push_str("Attributes:\n");
                for (k, v) in attrs {
                    let trimmed = format_yaml_value(v)?;
                    if trimmed.contains('\n') {
                        out.push_str(&format!("  {}:\n", quote_yaml_scalar(k)));
                        for line in trimmed.lines() {
                            out.push_str(&format!("    {}\n", line));
                        }
                    } else {
                        out.push_str(&format!("  {}: {}\n", quote_yaml_scalar(k), trimmed));
                    }
                }
            }
        }

        Ok(out)
    }

    /// Serializes with the line ending the file already uses.
    ///
    /// A formatter that always writes LF turns a CRLF checkout into a whole-file
    /// diff, so `rovue fmt --check` would never pass on one.
    pub fn to_string_with_eol(&self, crlf: bool) -> Result<String> {
        let content = self.to_string()?;
        Ok(if crlf {
            content.replace('\n', "\r\n")
        } else {
            content
        })
    }

    pub fn save_atomic(&self, path: &Path) -> Result<()> {
        self.save_atomic_with_eol(path, false)
    }

    pub fn save_atomic_with_eol(&self, path: &Path, crlf: bool) -> Result<()> {
        let content = self.to_string_with_eol(crlf)?;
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

fn format_yaml_value(value: &serde_yaml::Value) -> Result<String> {
    match value {
        serde_yaml::Value::Sequence(items) => {
            let rendered = items
                .iter()
                .map(format_yaml_value)
                .collect::<Result<Vec<_>>>()?;
            Ok(format!("[{}]", rendered.join(", ")))
        }
        _ => Ok(serde_yaml::to_string(value)?.trim_end().to_string()),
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

/// Quote a key, tag or class name only when writing it as a YAML plain scalar
/// would change what it means.
///
/// A name like `a:b`, `#x`, `- x`, `yes` or `123` is a valid Roblox identifier
/// but an unsafe plain scalar: unquoted it would be read back as a nested
/// mapping, a comment, a sequence, a boolean or a number.
fn quote_yaml_scalar(value: &str) -> String {
    if is_plain_safe(value) {
        value.to_string()
    } else {
        format!("\"{}\"", escape_double_quoted(value))
    }
}

fn escape_double_quoted(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            control if control.is_control() => {
                out.push_str(&format!("\\u{:04X}", u32::from(control)));
            }
            plain => out.push(plain),
        }
    }
    out
}

fn is_plain_safe(value: &str) -> bool {
    if value.is_empty() || value.trim() != value {
        return false;
    }
    if value.chars().any(char::is_control) {
        return false;
    }
    // Words that YAML reads as a different type.
    if matches!(
        value.to_ascii_lowercase().as_str(),
        "null" | "~" | "true" | "false" | "yes" | "no" | "on" | "off"
    ) {
        return false;
    }
    // A scalar that parses as a number would come back as one.
    if value.parse::<f64>().is_ok() {
        return false;
    }
    let mut chars = value.chars();
    let first = chars.next().expect("non-empty checked above");
    if "!&*?|>@`\"'%#,[{}]".contains(first) {
        return false;
    }
    // `-`, `:` and `?` only introduce a sequence/mapping when followed by a
    // space or standing alone.
    if matches!(first, '-' | ':' | '?') && matches!(chars.next(), None | Some(' ')) {
        return false;
    }
    // `: ` starts a mapping value, ` #` starts a comment, a trailing `:` is a
    // key marker.
    if value.contains(": ") || value.ends_with(':') || value.contains(" #") {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostile_keys_names_and_tags_round_trip() {
        let mut meta = MetaFile::new("Folder");
        meta.properties.insert(
            "Config:Value".to_string(),
            serde_yaml::Value::String("true".to_string()),
        );
        meta.properties
            .insert("#comment".to_string(), serde_yaml::Value::Bool(true));
        meta.properties
            .insert("- dash".to_string(), serde_yaml::Value::Number(1.into()));
        meta.properties
            .insert("123".to_string(), serde_yaml::Value::Bool(false));
        meta.properties
            .insert("a: b".to_string(), serde_yaml::Value::Bool(true));
        meta.attributes = Some(
            [(
                "a:b".to_string(),
                serde_yaml::Value::String("x:y".to_string()),
            )]
            .into_iter()
            .collect(),
        );
        meta.tags = Some(vec![
            "Tag:One".to_string(),
            "#hashtag".to_string(),
            "- leading".to_string(),
        ]);

        let yaml = meta.to_string().expect("serialize");
        let parsed = MetaFile::parse(&yaml).expect("reparse");
        assert_eq!(parsed, meta, "round trip lost a name:\n{yaml}");
    }

    #[test]
    fn a_name_that_differs_from_the_folder_round_trips() {
        let mut meta = MetaFile::new("Part");
        meta.name = Some("Street (2)".to_string());
        let yaml = meta.to_string().unwrap();
        assert!(yaml.contains("Name: Street (2)"), "{yaml}");
        assert_eq!(MetaFile::parse(&yaml).unwrap(), meta);
    }

    #[test]
    fn ordinary_names_stay_unquoted() {
        let mut meta = MetaFile::new("Part");
        meta.properties
            .insert("Anchored".to_string(), serde_yaml::Value::Bool(true));
        meta.tags = Some(vec!["Legacy".to_string()]);
        let yaml = meta.to_string().unwrap();
        assert!(yaml.contains("  Anchored: true"), "{yaml}");
        assert!(yaml.contains("  - Legacy"), "{yaml}");
        assert!(
            !yaml.contains('"'),
            "sane names must not be quoted:\n{yaml}"
        );
    }

    #[test]
    fn an_unknown_top_level_key_is_an_error() {
        let error = MetaFile::parse("ClassName: Folder\nPropertes:\n  Anchored: true\n")
            .expect_err("a typo must not be folded into properties");
        assert!(error.to_string().contains("Propertes"), "{error}");
    }
}

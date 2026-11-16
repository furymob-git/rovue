//! Machine-readable schemas.
//!
//! The editor consumes these instead of hardcoding a key list, so a key added
//! here is completed and validated everywhere the moment this binary ships.

use crate::reflection::{ReflectionEngine, SchemaOptions, SchemaTab};
use crate::Result;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// JSON Schema for `rovue.yaml`.
///
/// Deliberately declarative: the VS Code extension injects it with
/// `# yaml-language-server: $schema=…` (or registers it with the YAML
/// extension), which is what makes completion and validation work even when our
/// own provider is not running.
pub fn config_schema() -> Value {
    json!({
        "$schema": "http://json-schema.org/draft-07/schema#",
        "$id": "https://rovue.dev/schema/v1/rovue.schema.json",
        "title": "Rovue project configuration",
        "description": "Maps a disk directory tree onto a Roblox DataModel subtree.",
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "$schema": {
                "type": "string",
                "examples": ["https://rovue.dev/schema/v1/rovue.schema.json"],
                "description": "JSON Schema URL. Accepted so the generated header, an editor, or a shared config never trips the unknown-key diagnostic."
            },
            "name": {
                "type": "string",
                "description": "Project name shown in the Studio plugin. Defaults to the folder holding rovue.yaml."
            },
            "version": {
                "type": "string",
                "default": "0.0.0",
                "description": "Free-form project version, forwarded in the plugin handshake."
            },
            "root": {
                "type": "string",
                "default": "src",
                "description": "Default disk root for rules that do not set their own src."
            },
            "port": {
                "type": "integer",
                "default": 7683,
                "minimum": 1,
                "maximum": 65535,
                "description": "Port of the sync server."
            },
            "place_id": {
                "type": "integer",
                "default": 0,
                "description": "Place id the project belongs to. 0 accepts any place."
            },
            "mode": {
                "type": "string",
                "default": "bidirectional",
                "enum": ["bidirectional", "toStudio", "toDisk", "manual"],
                "description": "Default sync direction for every subtree that does not override it."
            },
            "priority": {
                "type": "string",
                "default": "ask",
                "enum": ["ask", "disk", "studio"],
                "description": "Who wins a conflict when both sides changed."
            },
            "sync_roots": {
                "type": "boolean",
                "default": true,
                "description": "Sync rule containers themselves, not only their children."
            },
            "reconcile": {
                "type": "boolean",
                "default": true,
                "description": "Allow the Studio reconciliation modal for conflicts."
            },
            "depth": {
                "$ref": "#/definitions/depth"
            },
            "models": {
                "$ref": "#/definitions/modelsSetting"
            },
            "watch": {
                "type": "object",
                "additionalProperties": false,
                "description": "Watcher behaviour.",
                "properties": {
                    "debounce": {
                        "type": ["string", "integer"],
                        "default": "120ms",
                        "description": "How long a burst of writes on one path is collapsed before Rovue decides. Accepts 120ms, 2s, 1m or a number of milliseconds."
                    },
                    "ignore": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Patterns that are invisible to Rovue: never watched, never mapped, never reported. Matched against the path relative to the project root; a leading ! negates a previous pattern."
                    }
                }
            },
            "defaults": {
                "type": "object",
                "additionalProperties": false,
                "description": "What to do with properties that only restate the engine's captured default.",
                "properties": {
                    "strip": {
                        "type": "boolean",
                        "default": true,
                        "description": "Remove default-valued properties when a meta.yaml is saved in the editor or an explicit cleanup runs. Only a capture taken from Studio can prove a value is a default."
                    },
                    "onSync": {
                        "type": "boolean",
                        "default": true,
                        "description": "Run the cleanup at serve startup and around push/pull."
                    }
                }
            },
            "tree": {
                "description": "The sync tree: one entry per disk directory and Roblox subtree.",
                "oneOf": [
                    { "type": "array", "items": { "$ref": "#/definitions/treeRule" } },
                    { "$ref": "#/definitions/treeRule" }
                ]
            },
            "rules": {
                "description": "Per-path overrides, applied in order after the tree entry matched. The last match wins.",
                "oneOf": [
                    { "type": "array", "items": { "$ref": "#/definitions/pathRule" } },
                    { "$ref": "#/definitions/pathRule" }
                ]
            }
        },
        "definitions": {
            "glob": {
                "type": "string",
                "description": "Workspace-relative glob: * (one segment), ** (any depth), ? , {a,b}, [abc]. A leading ! negates."
            },
            "mode": {
                "type": "string",
                "enum": ["bidirectional", "toStudio", "toDisk", "manual"],
                "description": "Direction: bidirectional, disk to Studio only (toStudio), Studio to disk only (toDisk), or manual (only explicit push/pull)."
            },
            "ownership": {
                "type": "string",
                "enum": ["shared", "disk", "studio", "vendor"],
                "description": "Who may write: shared (both), disk (Studio may not overwrite the files), studio (disk may not overwrite Studio), vendor (like disk, for third-party files)."
            },
            "priority": {
                "type": "string",
                "enum": ["ask", "disk", "studio"],
                "description": "Who wins a conflict when both sides changed: ask (open the reconciliation modal), disk, or studio."
            },
            "depth": {
                "oneOf": [
                    { "type": "integer", "minimum": 0, "examples": [0, 1] },
                    { "type": "string", "enum": ["all"] }
                ],
                "description": "How many descendant levels a rule manages. 0 is the instance itself, 1 its direct children, and `all` (the default) the whole subtree. Counted from the rule's source; a path rule counts from the literal prefix of its glob. Model-backed instances are atomic and are never split by depth."
            },
            "modelFormat": {
                "type": "string",
                "enum": ["rbxm", "rbxmx"],
                "default": "rbxm",
                "description": "New model files use this format; an existing pack.rbxm or pack.rbxmx keeps its own extension. rbxm is compact and opaque, rbxmx is text and reviewable."
            },
            "modelWrite": {
                "type": "string",
                "enum": ["live", "onPull", "never"],
                "default": "live",
                "description": "When Studio changes below a model-backed instance are written back: live (debounced), onPull (only an explicit pull or mode: toDisk), never (the model is a read-only source for Studio)."
            },
            "modelsConfig": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "format": { "$ref": "#/definitions/modelFormat" },
                    "write": { "$ref": "#/definitions/modelWrite" }
                }
            },
            "modelsSetting": {
                "oneOf": [
                    { "type": "boolean", "description": "false refuses model files in this scope; true enables them with the defaults." },
                    { "$ref": "#/definitions/modelFormat" },
                    { "$ref": "#/definitions/modelsConfig" }
                ],
                "description": "Model storage policy: false, a format (`rbxm` or `rbxmx`), or a `{ format, write }` block."
            },
            "ignore": {
                "oneOf": [
                    { "type": "boolean", "description": "true excludes everything this entry matches." },
                    { "type": "string", "description": "One pattern excluded inside this entry." },
                    {
                        "type": "array",
                        "items": { "$ref": "#/definitions/glob" },
                        "description": "Patterns excluded inside this entry."
                    }
                ]
            },
            "treeRule": {
                "type": "object",
                "additionalProperties": false,
                "required": ["target"],
                "properties": {
                    "name": {
                        "type": "string",
                        "description": "Label used by diagnostics and by rovue.local.yaml merges."
                    },
                    "src": {
                        "type": "string",
                        "description": "Disk directory, relative to the project root. Omit it to map the project root itself (default src)."
                    },
                    "target": {
                        "type": "string",
                        "description": "Roblox subtree such as game.ReplicatedStorage.Shared."
                    },
                    "mode": { "$ref": "#/definitions/mode" },
                    "ownership": { "$ref": "#/definitions/ownership" },
                    "ignore": { "$ref": "#/definitions/ignore" },
                    "depth": { "$ref": "#/definitions/depth" },
                    "models": { "$ref": "#/definitions/modelsSetting" },
                    "priority": { "$ref": "#/definitions/priority" }
                }
            },
            "pathRule": {
                "type": "object",
                "additionalProperties": false,
                "required": ["match"],
                "properties": {
                    "match": { "$ref": "#/definitions/glob" },
                    "mode": { "$ref": "#/definitions/mode" },
                    "ownership": { "$ref": "#/definitions/ownership" },
                    "ignore": { "$ref": "#/definitions/ignore" },
                    "depth": { "$ref": "#/definitions/depth" },
                    "models": { "$ref": "#/definitions/modelsSetting" },
                    "priority": { "$ref": "#/definitions/priority" }
                }
            }
        }
    })
}

/// JSON Schema for the `meta.yaml` of one class, straight from the reflection
/// database.
///
/// The same function answers `rovue get --schema` and the editor's completion,
/// so the two can never disagree about what a class accepts.
pub fn meta_schema(class_name: &str) -> Result<Value> {
    let full = ReflectionEngine::get_full_schema_for_path(
        class_name,
        &BTreeMap::new(),
        SchemaOptions {
            tab: SchemaTab::All,
            include_hidden: true,
            include_aliases: false,
        },
        None,
        None,
    );
    let raw = full.get("Properties").and_then(Value::as_object);

    let mut properties = serde_json::Map::new();
    if let Some(raw) = raw {
        for (name, info) in raw {
            let tags: Vec<&str> = info
                .get("tags")
                .and_then(Value::as_array)
                .map(|tags| tags.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            // `readOnly` comes from the Studio catalogue, so the editor greys
            // out exactly what Studio refuses to edit, without a second copy of
            // that knowledge anywhere. `hidden` is the catalogue's own answer
            // too: the API dump calls `Position` hidden, Studio does not.
            properties.insert(
                name.clone(),
                json!({
                    "type": info.get("type").cloned().unwrap_or(Value::Null),
                    "value": info.get("value").cloned().unwrap_or(Value::Null),
                    // False means "nobody told us what this property defaults
                    // to", which is not the same as "it defaults to null": the
                    // editor must not offer an invented value as the default.
                    "defaultKnown": info
                        .get("defaultKnown")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    "readOnly": info
                        .get("readOnly")
                        .or_else(|| info.get("locked"))
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    "editor": info.get("editor").cloned().unwrap_or(Value::Null),
                    "emptyHint": info.get("emptyHint").cloned().unwrap_or(Value::Null),
                    "roundTrippable": info
                        .get("roundTrippable")
                        .and_then(Value::as_bool)
                        .unwrap_or(true),
                    "deprecated": tags.contains(&"Deprecated"),
                    "hidden": info
                        .get("visible")
                        .and_then(Value::as_bool)
                        .map(|visible| !visible)
                        .unwrap_or_else(|| {
                            tags.contains(&"Hidden") || tags.contains(&"NotBrowsable")
                        }),
                    "category": info.get("category").cloned().unwrap_or(Value::Null),
                }),
            );
        }
    }

    Ok(json!({
        "className": class_name,
        "properties": properties,
        "classes": ReflectionEngine::get_creatable_classes()?,
        "attributes": "free",
        "tags": Vec::<String>::new(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_schema_is_a_valid_object_schema() {
        let schema = config_schema();
        assert_eq!(schema["$schema"], "http://json-schema.org/draft-07/schema#");
        assert_eq!(schema["type"], "object");
        // Every key we document has to be present, or completion silently loses it.
        for key in [
            "$schema",
            "name",
            "version",
            "root",
            "port",
            "place_id",
            "mode",
            "priority",
            "sync_roots",
            "reconcile",
            "depth",
            "models",
            "watch",
            "defaults",
            "tree",
            "rules",
        ] {
            assert!(
                schema["properties"].get(key).is_some(),
                "missing key {key} in the schema"
            );
        }
        assert_eq!(
            schema["definitions"]["treeRule"]["required"],
            serde_json::json!(["target"]),
            "src is optional: omitting it maps the project root"
        );
        assert_eq!(schema["definitions"]["ownership"]["enum"][0], "shared");
        assert_eq!(
            schema["definitions"]["modelFormat"]["default"], "rbxm",
            "new model files default to the compact format"
        );
        assert!(
            schema["definitions"]["treeRule"]["properties"]
                .get("models")
                .is_some(),
            "tree entries must complete `models`"
        );
        assert!(
            schema["properties"]["tree"]["oneOf"]
                .as_array()
                .is_some_and(|variants| variants.len() == 2),
            "a lone tree entry is as valid as a list"
        );
    }

    #[test]
    fn meta_schema_exposes_a_real_class() {
        let schema = meta_schema("Part").expect("reflection database");
        assert_eq!(schema["className"], "Part");
        assert_eq!(schema["properties"]["Anchored"]["type"], "boolean");
        assert_eq!(schema["properties"]["Anchored"]["readOnly"], false);
        assert!(schema["classes"]
            .as_array()
            .is_some_and(|classes| classes.iter().any(|class| class == "Folder")));
    }
}

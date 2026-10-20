use crate::dom::RovueDom;
use crate::parser::ProjectParser;
use crate::reflection::ReflectionEngine;
use crate::{Result, RovueError};
use rbx_dom_weak::types::{Attributes, Ref, Tags, Variant};
use rbx_dom_weak::{InstanceBuilder, WeakDom};
use serde_yaml::Value as YamlValue;
use std::collections::HashMap;
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

/// The property name rbx-dom uses for the serialized attribute map.
const ATTRIBUTES_PROPERTY: &str = "Attributes";
/// The property name rbx-dom uses for the instance's tag list.
const TAGS_PROPERTY: &str = "Tags";

/// One `meta.yaml` attribute value as an rbx-dom `Variant`.
///
/// Attributes carry no class descriptor to consult, and a value published by
/// Studio is a plain JSON scalar, so the mapping is deliberately small: a
/// boolean, a number, or a string. Anything else is left out rather than
/// guessed at, which keeps a malformed attribute from aborting the build.
fn attribute_value_to_variant(value: &YamlValue) -> Option<Variant> {
    match value {
        YamlValue::Bool(flag) => Some(Variant::Bool(*flag)),
        YamlValue::Number(number) => number.as_f64().map(Variant::Float64),
        YamlValue::String(text) => Some(Variant::String(text.clone())),
        _ => None,
    }
}

fn attributes_variant(attributes: &std::collections::BTreeMap<String, YamlValue>) -> Variant {
    let mut map = Attributes::new();
    for (name, value) in attributes {
        if let Some(variant) = attribute_value_to_variant(value) {
            map.insert(name.clone(), variant);
        }
    }
    Variant::Attributes(map)
}

/// Apply a node's attributes and tags to a builder.
///
/// Both are serialized as ordinary rbx-dom properties (`Attributes` and
/// `Tags`), which is what rbx-dom's own binary and XML writers expect.
fn with_attributes_and_tags(
    mut builder: InstanceBuilder,
    node: &crate::dom::RovueNode,
) -> InstanceBuilder {
    if let Some(attributes) = node.attributes.as_ref() {
        if !attributes.is_empty() {
            builder = builder.with_property(ATTRIBUTES_PROPERTY, attributes_variant(attributes));
        }
    }
    if let Some(tags) = node.tags.as_ref() {
        if !tags.is_empty() {
            builder = builder.with_property(TAGS_PROPERTY, Variant::Tags(Tags::from(tags.clone())));
        }
    }
    builder
}

/// Apply a node's attributes and tags to an already-inserted instance.
fn apply_attributes_and_tags(instance: &mut rbx_dom_weak::Instance, node: &crate::dom::RovueNode) {
    if let Some(attributes) = node.attributes.as_ref() {
        if !attributes.is_empty() {
            instance
                .properties
                .insert(ATTRIBUTES_PROPERTY.into(), attributes_variant(attributes));
        }
    }
    if let Some(tags) = node.tags.as_ref() {
        if !tags.is_empty() {
            instance.properties.insert(
                TAGS_PROPERTY.into(),
                Variant::Tags(Tags::from(tags.clone())),
            );
        }
    }
}

pub struct ProjectBuilder;

impl ProjectBuilder {
    pub fn build(
        source_dir: &Path,
        output_file: &Path,
        is_place: bool,
        use_xml: bool,
    ) -> Result<()> {
        Self::build_with_root_name(source_dir, output_file, is_place, use_xml, None)
    }

    pub fn build_with_root_name(
        source_dir: &Path,
        output_file: &Path,
        is_place: bool,
        use_xml: bool,
        root_name: Option<&str>,
    ) -> Result<()> {
        let parsed_dom = ProjectParser::parse_directory(source_dir)?;

        let (weak_dom, root_refs) = if is_place {
            Self::build_place_dom(&parsed_dom, source_dir)?
        } else {
            Self::build_model_dom(&parsed_dom, source_dir, output_file, root_name)?
        };

        if let Some(parent) = output_file.parent() {
            if !parent.as_os_str().is_empty() && !parent.exists() {
                std::fs::create_dir_all(parent)?;
            }
        }

        let file = File::create(output_file)?;
        let mut writer = BufWriter::new(file);

        let ext = output_file
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("");

        let format_xml =
            use_xml || ext.eq_ignore_ascii_case("rbxlx") || ext.eq_ignore_ascii_case("rbxmx");

        if format_xml {
            rbx_xml::to_writer_default(&mut writer, &weak_dom, &root_refs)
                .map_err(|e| RovueError::BuildError(format!("XML export error: {:?}", e)))?;
        } else {
            rbx_binary::to_writer(&mut writer, &weak_dom, &root_refs)
                .map_err(|e| RovueError::BuildError(format!("Binary export error: {:?}", e)))?;
        }

        Ok(())
    }

    fn build_place_dom(
        parsed_dom: &RovueDom,
        source_dir: &Path,
    ) -> Result<(WeakDom, Vec<rbx_dom_weak::types::Ref>)> {
        let root_builder = InstanceBuilder::new("DataModel");
        let mut weak_dom = WeakDom::new(root_builder);
        let data_model_ref = weak_dom.root_ref();

        let standard_services = [
            ("Workspace", "Workspace"),
            ("Players", "Players"),
            ("Lighting", "Lighting"),
            ("MaterialService", "MaterialService"),
            ("ReplicatedFirst", "ReplicatedFirst"),
            ("ReplicatedStorage", "ReplicatedStorage"),
            ("ServerScriptService", "ServerScriptService"),
            ("ServerStorage", "ServerStorage"),
            ("StarterGui", "StarterGui"),
            ("StarterPack", "StarterPack"),
            ("StarterPlayer", "StarterPlayer"),
            ("Teams", "Teams"),
            ("SoundService", "SoundService"),
            ("TextChatService", "TextChatService"),
            ("Chat", "Chat"),
            ("LocalizationService", "LocalizationService"),
            ("TestService", "TestService"),
            ("VoiceChatService", "VoiceChatService"),
            ("HttpService", "HttpService"),
            ("JointsService", "JointsService"),
        ];

        let mut service_refs = HashMap::new();
        for (service_name, class_name) in standard_services {
            let builder = InstanceBuilder::new(class_name).with_name(service_name);
            let r = weak_dom.insert(data_model_ref, builder);
            service_refs.insert(service_name.to_string(), r);
        }

        if let Some(&starter_player_ref) = service_refs.get("StarterPlayer") {
            let sps =
                InstanceBuilder::new("StarterPlayerScripts").with_name("StarterPlayerScripts");
            let sps_ref = weak_dom.insert(starter_player_ref, sps);
            service_refs.insert("StarterPlayerScripts".to_string(), sps_ref);

            let scs = InstanceBuilder::new("StarterCharacterScripts")
                .with_name("StarterCharacterScripts");
            let scs_ref = weak_dom.insert(starter_player_ref, scs);
            service_refs.insert("StarterCharacterScripts".to_string(), scs_ref);
        }

        let default_target = service_refs
            .get("ReplicatedStorage")
            .copied()
            .unwrap_or(data_model_ref);
        let mut path_refs = HashMap::new();

        Self::populate_dom_children(
            parsed_dom,
            source_dir,
            &mut weak_dom,
            data_model_ref,
            &service_refs,
            default_target,
            &mut path_refs,
        )?;
        Self::apply_instance_references(parsed_dom, source_dir, &mut weak_dom, &path_refs)?;

        let children = weak_dom
            .get_by_ref(data_model_ref)
            .map(|inst| inst.children().to_vec())
            .unwrap_or_default();

        Ok((weak_dom, children))
    }

    fn build_model_dom(
        parsed_dom: &RovueDom,
        source_dir: &Path,
        output_file: &Path,
        root_name: Option<&str>,
    ) -> Result<(WeakDom, Vec<rbx_dom_weak::types::Ref>)> {
        let container_name = root_name
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .or_else(|| source_dir.file_name().and_then(|s| s.to_str()))
            .or_else(|| output_file.file_stem().and_then(|s| s.to_str()))
            .unwrap_or("Model");

        let root_builder = InstanceBuilder::new("Folder").with_name(container_name);
        let mut weak_dom = WeakDom::new(root_builder);
        let root_ref = weak_dom.root_ref();

        let dummy_services = HashMap::new();
        let mut path_refs = HashMap::new();

        Self::populate_dom_children(
            parsed_dom,
            source_dir,
            &mut weak_dom,
            root_ref,
            &dummy_services,
            root_ref,
            &mut path_refs,
        )?;
        Self::apply_instance_references(parsed_dom, source_dir, &mut weak_dom, &path_refs)?;

        let children = weak_dom
            .get_by_ref(root_ref)
            .map(|inst| inst.children().to_vec())
            .unwrap_or_default();
        if children.len() == 1 {
            Ok((weak_dom, vec![children[0]]))
        } else {
            Ok((weak_dom, vec![root_ref]))
        }
    }

    fn populate_dom_children(
        parsed_dom: &RovueDom,
        current_dir: &Path,
        weak_dom: &mut WeakDom,
        parent_ref: rbx_dom_weak::types::Ref,
        services: &HashMap<String, rbx_dom_weak::types::Ref>,
        default_target: rbx_dom_weak::types::Ref,
        path_refs: &mut HashMap<std::path::PathBuf, Ref>,
    ) -> Result<()> {
        if let Ok(entries) = std::fs::read_dir(current_dir) {
            for entry in entries.filter_map(|e| e.ok()) {
                let p = entry.path();
                if !p.is_dir() {
                    continue;
                }
                let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                if name.starts_with('.') {
                    continue;
                }

                if let Some(node) = parsed_dom.get_node(&p) {
                    let is_data_model_root = parent_ref == weak_dom.root_ref();
                    let is_starter_player_root = Some(&parent_ref) == services.get("StarterPlayer");

                    let matched_service_ref = if is_data_model_root {
                        services
                            .get(&node.name)
                            .or_else(|| services.get(&node.class_name))
                            .or_else(|| {
                                if node.name.eq_ignore_ascii_case("server") {
                                    services.get("ServerScriptService")
                                } else if node.name.eq_ignore_ascii_case("client") {
                                    services.get("StarterPlayerScripts")
                                } else if node.name.eq_ignore_ascii_case("shared") {
                                    services.get("ReplicatedStorage")
                                } else {
                                    None
                                }
                            })
                            .copied()
                    } else if is_starter_player_root {
                        services
                            .get(&node.name)
                            .or_else(|| services.get(&node.class_name))
                            .copied()
                    } else {
                        None
                    };

                    if let Some(svc_ref) = matched_service_ref {
                        if let Some(service_inst) = weak_dom.get_by_ref_mut(svc_ref) {
                            for (prop_name, prop_val) in &node.properties {
                                if prop_name.eq_ignore_ascii_case("Name")
                                    || prop_name.eq_ignore_ascii_case("ClassName")
                                {
                                    continue;
                                }
                                if let Some(variant) = ReflectionEngine::property_to_variant(
                                    &service_inst.class,
                                    prop_name,
                                    prop_val,
                                ) {
                                    service_inst
                                        .properties
                                        .insert(prop_name.as_str().into(), variant);
                                }
                            }
                            apply_attributes_and_tags(service_inst, node);
                        }

                        path_refs.insert(Self::canonical_path(&p), svc_ref);
                        Self::populate_dom_children(
                            parsed_dom, &p, weak_dom, svc_ref, services, svc_ref, path_refs,
                        )?;
                        continue;
                    }

                    let instance_parent = if is_data_model_root {
                        default_target
                    } else {
                        parent_ref
                    };

                    let mut builder = InstanceBuilder::new(&node.class_name).with_name(&node.name);

                    if let Some(ref source) = node.script_content {
                        builder = builder.with_property("Source", Variant::String(source.clone()));
                    }

                    for (prop_name, prop_val) in &node.properties {
                        if prop_name.eq_ignore_ascii_case("Name")
                            || prop_name.eq_ignore_ascii_case("ClassName")
                        {
                            continue;
                        }
                        if let Some(variant) = ReflectionEngine::property_to_variant(
                            &node.class_name,
                            prop_name,
                            prop_val,
                        ) {
                            builder = builder.with_property(prop_name, variant);
                        }
                    }

                    builder = with_attributes_and_tags(builder, node);

                    let new_ref = weak_dom.insert(instance_parent, builder);
                    path_refs.insert(Self::canonical_path(&p), new_ref);

                    Self::populate_dom_children(
                        parsed_dom, &p, weak_dom, new_ref, services, new_ref, path_refs,
                    )?;
                }
            }
        }
        Ok(())
    }

    fn apply_instance_references(
        parsed_dom: &RovueDom,
        source_dir: &Path,
        weak_dom: &mut WeakDom,
        path_refs: &HashMap<std::path::PathBuf, Ref>,
    ) -> Result<()> {
        let workspace_root = source_dir.parent().unwrap_or_else(|| Path::new("."));
        for (node_path, node) in &parsed_dom.nodes {
            let Some(&node_ref) = path_refs.get(&Self::canonical_path(node_path)) else {
                continue;
            };
            for (property, value) in &node.properties {
                if ReflectionEngine::get_property_type(&node.class_name, property).as_deref()
                    != Some("Instance")
                {
                    continue;
                }
                let YamlValue::String(reference) = value else {
                    continue;
                };
                let target_ref = if reference.trim().is_empty() {
                    Ref::none()
                } else {
                    let workspace_path = Self::canonical_path(&workspace_root.join(reference));
                    let source_path = Self::canonical_path(&source_dir.join(reference));
                    path_refs
                        .get(&workspace_path)
                        .or_else(|| path_refs.get(&source_path))
                        .copied()
                        .ok_or_else(|| {
                            RovueError::BuildError(format!(
                                "Instance property '{}' on '{}' references unknown path '{}'",
                                property,
                                node_path.display(),
                                reference
                            ))
                        })?
                };
                if let Some(instance) = weak_dom.get_by_ref_mut(node_ref) {
                    instance
                        .properties
                        .insert(property.as_str().into(), Variant::Ref(target_ref));
                }
            }
        }
        Ok(())
    }

    fn canonical_path(path: &Path) -> std::path::PathBuf {
        std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn test_place_builder_merges_workspace_and_services_without_duplicates() {
        let temp = tempdir().unwrap();
        let src = temp.path().join("src");
        let ws = src.join("Workspace");
        let part = ws.join("Baseplate");
        let rs = src.join("ReplicatedStorage");
        let module = rs.join("SharedModule");

        fs::create_dir_all(&part).unwrap();
        fs::write(part.join("meta.yaml"), "ClassName: Part\n").unwrap();
        fs::create_dir_all(&module).unwrap();
        fs::write(module.join("init.luau"), "return {}\n").unwrap();

        let parsed_dom = ProjectParser::parse_directory(&src).unwrap();
        let (weak_dom, _root_refs) = ProjectBuilder::build_place_dom(&parsed_dom, &src).unwrap();

        let data_model = weak_dom.get_by_ref(weak_dom.root_ref()).unwrap();
        let service_children: Vec<_> = data_model
            .children()
            .iter()
            .filter_map(|&r| weak_dom.get_by_ref(r))
            .collect();

        // Exactly one Workspace service under DataModel
        let ws_instances: Vec<_> = service_children
            .iter()
            .filter(|i| i.name == "Workspace")
            .collect();
        assert_eq!(
            ws_instances.len(),
            1,
            "There should be exactly 1 Workspace in DataModel"
        );

        let workspace_instance = ws_instances[0];
        assert_eq!(workspace_instance.class, "Workspace");

        // Workspace should directly contain Baseplate, NOT another Workspace!
        let ws_children: Vec<_> = workspace_instance
            .children()
            .iter()
            .filter_map(|&r| weak_dom.get_by_ref(r))
            .collect();
        assert_eq!(ws_children.len(), 1);
        assert_eq!(ws_children[0].name, "Baseplate");
        assert_eq!(ws_children[0].class, "Part");

        // ReplicatedStorage should directly contain SharedModule
        let rs_instances: Vec<_> = service_children
            .iter()
            .filter(|i| i.name == "ReplicatedStorage")
            .collect();
        assert_eq!(rs_instances.len(), 1);
        let rs_children: Vec<_> = rs_instances[0]
            .children()
            .iter()
            .filter_map(|&r| weak_dom.get_by_ref(r))
            .collect();
        assert_eq!(rs_children.len(), 1);
        assert_eq!(rs_children[0].name, "SharedModule");

        // Players service should exist under DataModel, and never be inside ReplicatedStorage
        let players_instances: Vec<_> = service_children
            .iter()
            .filter(|i| i.name == "Players")
            .collect();
        assert_eq!(
            players_instances.len(),
            1,
            "There should be exactly 1 Players service in DataModel"
        );
        assert_eq!(players_instances[0].class, "Players");
    }
}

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

        let (mut weak_dom, root_refs) = if is_place {
            Self::build_place_dom(&parsed_dom, source_dir)?
        } else {
            Self::build_model_dom(&parsed_dom, source_dir, output_file, root_name)?
        };

        Self::write_dom(&mut weak_dom, &root_refs, output_file, use_xml)
    }

    /// Build from a project's `tree:` rules instead of from directory names.
    ///
    /// Rojo mounts a directory wherever the project says, so `rovue build` has
    /// to read the same rules the sync engine reads. Without that, a project
    /// whose `src` maps to `game.ReplicatedStorage.Shared` would build a
    /// `src` instance in `ReplicatedStorage` and disagree with Studio.
    ///
    /// Callers keep using [`Self::build_with_root_name`] for projects without
    /// explicit rules, so the pre-v1 directory convention is untouched.
    pub fn build_with_config(
        config: &crate::config::RovueConfig,
        project_dir: &Path,
        output_file: &Path,
        is_place: bool,
        use_xml: bool,
        root_name: Option<&str>,
    ) -> Result<()> {
        let rules: Vec<crate::config::TreeRule> = config
            .effective_tree_rules()
            .into_iter()
            // `ignore: true` means "not part of the project": building it would
            // produce instances Studio can never receive.
            .filter(|rule| !rule.ignore.is_excluded())
            .collect();

        let mut sources: Vec<std::path::PathBuf> = rules
            .iter()
            .map(|rule| project_dir.join(&rule.src))
            .filter(|dir| dir.is_dir())
            .collect();
        sources.sort();
        sources.dedup();

        let parsed_dom =
            ProjectParser::parse_sync_sources_with(&sources, Some(config), Some(project_dir))?;
        let mut path_refs = HashMap::new();

        let (mut weak_dom, root_refs) = if is_place {
            let (mut weak_dom, mut service_refs, data_model_ref, _) = Self::create_place_skeleton();

            for rule in &rules {
                let dir = project_dir.join(&rule.src);
                if !dir.is_dir() {
                    continue;
                }
                Self::mount_rule(
                    &parsed_dom,
                    &dir,
                    &rule.target,
                    &mut weak_dom,
                    data_model_ref,
                    true,
                    &mut service_refs,
                    &mut path_refs,
                )?;
            }

            let children = weak_dom
                .get_by_ref(data_model_ref)
                .map(|instance| instance.children().to_vec())
                .unwrap_or_default();
            (weak_dom, children)
        } else if rules.len() == 1 {
            let rule = &rules[0];
            let dir = project_dir.join(&rule.src);
            let container_name = Self::model_container_name(root_name, rule, &dir, output_file);

            // The rule names the container, but the source folder's own
            // `meta.yaml` still owns its class, properties, attributes and
            // tags: without this, everything set directly in `src/meta.yaml`
            // is silently dropped from the built model.
            let node = dir.is_dir().then(|| parsed_dom.get_node(&dir)).flatten();
            let mut builder = InstanceBuilder::new(
                node.map(|node| node.class_name.as_str())
                    .unwrap_or("Folder"),
            )
            .with_name(container_name.as_str());
            if let Some(node) = node {
                if let Some(source) = node.script_content.as_ref() {
                    builder = builder.with_property("Source", Variant::String(source.clone()));
                }
                for (property, value) in &node.properties {
                    if property.eq_ignore_ascii_case("Name")
                        || property.eq_ignore_ascii_case("ClassName")
                    {
                        continue;
                    }
                    if let Some(variant) =
                        ReflectionEngine::property_to_variant(&node.class_name, property, value)
                    {
                        builder = builder.with_property(property, variant);
                    }
                }
                builder = with_attributes_and_tags(builder, node);
            }

            let mut weak_dom = WeakDom::new(builder);
            let root_ref = weak_dom.root_ref();

            if dir.is_dir() {
                if let Some(packed) = parsed_dom.models.get(&dir) {
                    let name = packed.root_name();
                    Self::insert_packed_model(&mut weak_dom, packed, root_ref, &name);
                } else {
                    Self::populate_dom_children(
                        &parsed_dom,
                        &dir,
                        &mut weak_dom,
                        root_ref,
                        &HashMap::new(),
                        root_ref,
                        &mut path_refs,
                    )?;
                }
            }

            let children = weak_dom
                .get_by_ref(root_ref)
                .map(|instance| instance.children().to_vec())
                .unwrap_or_default();
            let roots = if children.len() == 1 {
                vec![children[0]]
            } else {
                vec![root_ref]
            };
            (weak_dom, roots)
        } else {
            let container_name = root_name
                .map(str::to_string)
                .unwrap_or_else(|| config.project_name(project_dir));
            let mut weak_dom =
                WeakDom::new(InstanceBuilder::new("Folder").with_name(container_name.as_str()));
            let root_ref = weak_dom.root_ref();
            let mut services = HashMap::new();

            for rule in &rules {
                let dir = project_dir.join(&rule.src);
                if !dir.is_dir() {
                    continue;
                }
                Self::mount_rule(
                    &parsed_dom,
                    &dir,
                    &rule.target,
                    &mut weak_dom,
                    root_ref,
                    false,
                    &mut services,
                    &mut path_refs,
                )?;
            }

            let children = weak_dom
                .get_by_ref(root_ref)
                .map(|instance| instance.children().to_vec())
                .unwrap_or_default();
            let roots = if children.len() == 1 {
                vec![children[0]]
            } else {
                vec![root_ref]
            };
            (weak_dom, roots)
        };

        if !is_place {
            Self::apply_instance_references(&parsed_dom, project_dir, &mut weak_dom, &path_refs)?;
        }

        Self::write_dom(&mut weak_dom, &root_refs, output_file, use_xml)
    }

    fn model_container_name(
        root_name: Option<&str>,
        rule: &crate::config::TreeRule,
        dir: &Path,
        output_file: &Path,
    ) -> String {
        root_name
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .or_else(|| {
                rule.name
                    .as_deref()
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(str::to_string)
            })
            .or_else(|| {
                crate::config::normalize_roblox_path(&rule.target)
                    .rsplit('/')
                    .find(|segment| !segment.is_empty())
                    .map(str::to_string)
            })
            .or_else(|| {
                dir.file_name()
                    .map(|name| name.to_string_lossy().to_string())
            })
            .or_else(|| {
                output_file
                    .file_stem()
                    .map(|name| name.to_string_lossy().to_string())
            })
            .unwrap_or_else(|| "Model".to_string())
    }

    /// Mount one rule source at its target, creating the containers in between.
    #[allow(clippy::too_many_arguments)]
    fn mount_rule(
        parsed_dom: &RovueDom,
        dir: &Path,
        target: &str,
        weak_dom: &mut WeakDom,
        root_ref: Ref,
        is_place: bool,
        services: &mut HashMap<String, Ref>,
        path_refs: &mut HashMap<std::path::PathBuf, Ref>,
    ) -> Result<()> {
        let segments = Self::target_segments(target);

        // `target: game` puts the source's children directly under the root.
        if segments.is_empty() {
            if let Some(packed) = parsed_dom.models.get(dir) {
                let name = packed.root_name();
                let new_ref = Self::insert_packed_model(weak_dom, packed, root_ref, &name);
                path_refs.insert(Self::canonical_path(dir), new_ref);
                return Ok(());
            }
            return Self::populate_dom_children(
                parsed_dom, dir, weak_dom, root_ref, services, root_ref, path_refs,
            );
        }

        let mut parent = root_ref;
        for (index, segment) in segments[..segments.len() - 1].iter().enumerate() {
            let class_name = if is_place && index == 0 {
                segment.clone()
            } else {
                "Folder".to_string()
            };
            parent = Self::ensure_child(weak_dom, parent, segment, &class_name);
        }

        let leaf = segments.last().expect("segments is not empty").clone();

        // The rule source is itself a packed model: the target names the
        // instance, and the file carries everything below it.
        if let Some(packed) = parsed_dom.models.get(dir) {
            let new_ref = Self::insert_packed_model(weak_dom, packed, parent, &leaf);
            path_refs.insert(Self::canonical_path(dir), new_ref);
            return Ok(());
        }

        let existing = Self::find_child(weak_dom, parent, &leaf);

        let leaf_ref = match existing {
            // The mirror layout mounts each service onto the service the
            // skeleton already created; creating a second `Workspace` would
            // produce an unreachable duplicate.
            Some(existing_ref) => {
                if let Some(node) = parsed_dom.get_node(dir) {
                    if let Some(instance) = weak_dom.get_by_ref_mut(existing_ref) {
                        for (property, value) in &node.properties {
                            if property.eq_ignore_ascii_case("Name")
                                || property.eq_ignore_ascii_case("ClassName")
                            {
                                continue;
                            }
                            if let Some(variant) = ReflectionEngine::property_to_variant(
                                &instance.class,
                                property,
                                value,
                            ) {
                                instance
                                    .properties
                                    .insert(property.as_str().into(), variant);
                            }
                        }
                        apply_attributes_and_tags(instance, node);
                    }
                }
                path_refs.insert(Self::canonical_path(dir), existing_ref);
                existing_ref
            }
            None => {
                let node = parsed_dom.get_node(dir);
                let class_name = node
                    .map(|node| node.class_name.clone())
                    .unwrap_or_else(|| "Folder".to_string());
                let mut builder = InstanceBuilder::new(&class_name).with_name(leaf.as_str());

                if let Some(node) = node {
                    if let Some(source) = node.script_content.as_ref() {
                        builder = builder.with_property("Source", Variant::String(source.clone()));
                    }
                    for (property, value) in &node.properties {
                        if property.eq_ignore_ascii_case("Name")
                            || property.eq_ignore_ascii_case("ClassName")
                        {
                            continue;
                        }
                        if let Some(variant) =
                            ReflectionEngine::property_to_variant(&node.class_name, property, value)
                        {
                            builder = builder.with_property(property, variant);
                        }
                    }
                    builder = with_attributes_and_tags(builder, node);
                }

                let new_ref = weak_dom.insert(parent, builder);
                path_refs.insert(Self::canonical_path(dir), new_ref);
                new_ref
            }
        };

        Self::populate_dom_children(
            parsed_dom, dir, weak_dom, leaf_ref, services, leaf_ref, path_refs,
        )
    }

    fn target_segments(target: &str) -> Vec<String> {
        let normalized = crate::config::normalize_roblox_path(target);
        if normalized.is_empty()
            || normalized.eq_ignore_ascii_case("game")
            || normalized.eq_ignore_ascii_case("DataModel")
        {
            return Vec::new();
        }
        normalized
            .split('/')
            .filter(|segment| !segment.is_empty())
            .map(str::to_string)
            .collect()
    }

    fn find_child(weak_dom: &WeakDom, parent: Ref, name: &str) -> Option<Ref> {
        let instance = weak_dom.get_by_ref(parent)?;
        instance
            .children()
            .iter()
            .find(|child| {
                weak_dom
                    .get_by_ref(**child)
                    .is_some_and(|child| child.name == name)
            })
            .copied()
    }

    /// Write one instance directory as a packed model.
    ///
    /// The root folder keeps its on-disk name, which is also the instance name
    /// in the DataModel. `depth` keeps only that many descendant levels (`0`
    /// writes the instance alone).
    pub fn pack_instance(
        source_dir: &Path,
        output_file: &Path,
        config: &crate::config::RovueConfig,
        project_root: &Path,
        depth: Option<u32>,
        use_xml: bool,
    ) -> Result<()> {
        // Packing is explicit and its own depth flag is the only limit: a
        // project-wide `depth` describes syncing, not what the user asked to
        // capture in a file.
        let mut config = config.clone();
        config.depth = None;
        for rule in config.tree.get_or_insert_with(Vec::new) {
            rule.depth = None;
        }
        for rule in &mut config.rules {
            rule.depth = None;
        }
        let parsed_dom = ProjectParser::parse_sync_sources_with(
            std::slice::from_ref(&source_dir.to_path_buf()),
            Some(&config),
            Some(project_root),
        )?;
        let node = parsed_dom.get_node(source_dir).ok_or_else(|| {
            RovueError::BuildError(format!(
                "'{}' is not an instance directory",
                source_dir.display()
            ))
        })?;

        let mut builder = InstanceBuilder::new(&node.class_name).with_name(&node.name);
        if let Some(source) = node.script_content.as_ref() {
            builder = builder.with_property("Source", Variant::String(source.clone()));
        }
        for (property, value) in &node.properties {
            if property.eq_ignore_ascii_case("Name") || property.eq_ignore_ascii_case("ClassName") {
                continue;
            }
            if let Some(variant) =
                ReflectionEngine::property_to_variant(&node.class_name, property, value)
            {
                builder = builder.with_property(property, variant);
            }
        }
        builder = with_attributes_and_tags(builder, node);

        let mut weak_dom = WeakDom::new(builder);
        let root_ref = weak_dom.root_ref();
        let mut path_refs = HashMap::new();
        Self::populate_dom_children(
            &parsed_dom,
            source_dir,
            &mut weak_dom,
            root_ref,
            &HashMap::new(),
            root_ref,
            &mut path_refs,
        )?;
        Self::apply_instance_references(&parsed_dom, source_dir, &mut weak_dom, &path_refs)?;

        if let Some(depth) = depth {
            Self::prune_depth(&mut weak_dom, root_ref, depth);
        }

        Self::write_dom(&mut weak_dom, &[root_ref], output_file, use_xml)
    }

    fn prune_depth(weak_dom: &mut WeakDom, referent: Ref, remaining: u32) {
        let children = weak_dom
            .get_by_ref(referent)
            .map(|instance| instance.children().to_vec())
            .unwrap_or_default();
        if remaining == 0 {
            for child in children {
                weak_dom.destroy(child);
            }
        } else {
            for child in children {
                Self::prune_depth(weak_dom, child, remaining - 1);
            }
        }
    }

    fn ensure_child(weak_dom: &mut WeakDom, parent: Ref, name: &str, class_name: &str) -> Ref {
        if let Some(existing) = Self::find_child(weak_dom, parent, name) {
            return existing;
        }
        weak_dom.insert(parent, InstanceBuilder::new(class_name).with_name(name))
    }

    fn write_dom(
        weak_dom: &mut WeakDom,
        root_refs: &[Ref],
        output_file: &Path,
        use_xml: bool,
    ) -> Result<()> {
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
            rbx_xml::to_writer_default(&mut writer, weak_dom, root_refs)
                .map_err(|e| RovueError::BuildError(format!("XML export error: {:?}", e)))?;
        } else {
            crate::model_file::resolve_unserializable_migrations(weak_dom);
            rbx_binary::to_writer(&mut writer, weak_dom, root_refs)
                .map_err(|e| RovueError::BuildError(format!("Binary export error: {:?}", e)))?;
        }

        Ok(())
    }

    fn build_place_dom(
        parsed_dom: &RovueDom,
        source_dir: &Path,
    ) -> Result<(WeakDom, Vec<rbx_dom_weak::types::Ref>)> {
        let (mut weak_dom, service_refs, data_model_ref, default_target) =
            Self::create_place_skeleton();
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

    /// A DataModel with the standard services every place has.
    ///
    /// Split out of [`Self::build_place_dom`] so the tree-aware build can mount
    /// rule sources onto the same services instead of creating a second set.
    #[allow(clippy::type_complexity)]
    fn create_place_skeleton() -> (WeakDom, HashMap<String, Ref>, Ref, Ref) {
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

        (weak_dom, service_refs, data_model_ref, default_target)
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

                // A packed folder is one atomic instance: graft the decoded
                // subtree, which preserves every variant, reference, attribute
                // and tag the file carries. There are no child directories to
                // walk, by design.
                if let Some(packed) = parsed_dom.models.get(&p) {
                    let instance_parent = if parent_ref == weak_dom.root_ref() {
                        default_target
                    } else {
                        parent_ref
                    };
                    let instance_name = parsed_dom
                        .get_node(&p)
                        .map(|node| node.name.clone())
                        .unwrap_or_else(|| packed.root_name());
                    let new_ref = Self::insert_packed_model(
                        weak_dom,
                        packed,
                        instance_parent,
                        &instance_name,
                    );
                    path_refs.insert(Self::canonical_path(&p), new_ref);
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

            // Model files are instances too. Rojo names them after the file and
            // takes the class from the model's root, which is how a Tarmac build
            // reaches the place without being converted to a Rovue directory.
            let instance_parent = if parent_ref == weak_dom.root_ref() {
                default_target
            } else {
                parent_ref
            };

            let mut models: Vec<std::path::PathBuf> = std::fs::read_dir(current_dir)
                .into_iter()
                .flatten()
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.path())
                .filter(|path| {
                    path.is_file()
                        && !crate::model_file::is_packed_file(path)
                        && (Self::is_model_file(path) || crate::json_model::is_json_model(path))
                })
                .collect();
            models.sort();

            for model in models {
                if crate::json_model::is_json_model(&model) {
                    Self::insert_json_model(weak_dom, &model, instance_parent)?;
                } else {
                    Self::insert_model_file(weak_dom, &model, instance_parent)?;
                }
            }
        }
        Ok(())
    }

    fn is_model_file(path: &Path) -> bool {
        path.extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                extension.eq_ignore_ascii_case("rbxm") || extension.eq_ignore_ascii_case("rbxmx")
            })
    }

    /// Insert a `*.model.json` as an instance named after the file.
    fn insert_json_model(weak_dom: &mut WeakDom, path: &Path, parent_ref: Ref) -> Result<()> {
        let node = crate::json_model::read_json_model(path)?;
        let name = crate::json_model::instance_name(path);
        Self::insert_json_model_node(weak_dom, &node, name.as_str(), parent_ref)
    }

    fn insert_json_model_node(
        weak_dom: &mut WeakDom,
        node: &crate::json_model::JsonModelNode,
        name: &str,
        parent_ref: Ref,
    ) -> Result<()> {
        let mut builder = InstanceBuilder::new(&node.class_name).with_name(name);
        for (property, value) in &node.properties {
            if let Some(variant) =
                ReflectionEngine::property_to_variant(&node.class_name, property, value)
            {
                builder = builder.with_property(property.as_str(), variant);
            }
        }
        if !node.attributes.is_empty() {
            builder =
                builder.with_property(ATTRIBUTES_PROPERTY, attributes_variant(&node.attributes));
        }

        let new_ref = weak_dom.insert(parent_ref, builder);
        for child in &node.children {
            Self::insert_json_model_node(weak_dom, child, child.effective_name(), new_ref)?;
        }
        Ok(())
    }

    /// Insert a `.rbxm`/`.rbxmx` file as an instance named after the file.
    fn insert_model_file(weak_dom: &mut WeakDom, path: &Path, parent_ref: Ref) -> Result<()> {
        let file = File::open(path)?;
        let reader = std::io::BufReader::new(file);
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();

        let source = match extension.as_str() {
            "rbxm" => rbx_binary::from_reader(reader).map_err(|error| format!("{error:?}")),
            "rbxmx" => rbx_xml::from_reader_default(reader).map_err(|error| format!("{error:?}")),
            other => Err(format!("unsupported model format '{other}'")),
        }
        .map_err(|error| {
            RovueError::BuildError(format!(
                "could not read model '{}': {}",
                path.display(),
                error
            ))
        })?;

        let file_stem = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_string())
            .unwrap_or_else(|| "Model".to_string());

        let roots: Vec<Ref> = source
            .get_by_ref(source.root_ref())
            .map(|instance| instance.children().to_vec())
            .unwrap_or_default();

        for (index, root) in roots.into_iter().enumerate() {
            // A single-root model is named after the file; extra roots keep the
            // name they carry, like Rojo does for multi-root snapshots.
            let name = if index == 0 {
                Some(file_stem.as_str())
            } else {
                None
            };
            Self::insert_instance_tree(weak_dom, &source, root, parent_ref, name)?;
        }

        Ok(())
    }

    /// Graft a decoded packed model into the build, preserving references
    /// between the instances of the same file.
    fn insert_packed_model(
        weak_dom: &mut WeakDom,
        packed: &crate::model_file::PackedModel,
        parent_ref: Ref,
        name: &str,
    ) -> Ref {
        let new_ref = packed.dom.clone_into_external(packed.root_ref, weak_dom);
        weak_dom.transfer_within(new_ref, parent_ref);
        if let Some(instance) = weak_dom.get_by_ref_mut(new_ref) {
            instance.name = name.to_string();
        }
        new_ref
    }

    fn insert_instance_tree(
        weak_dom: &mut WeakDom,
        source: &WeakDom,
        source_ref: Ref,
        parent_ref: Ref,
        name_override: Option<&str>,
    ) -> Result<()> {
        let Some(instance) = source.get_by_ref(source_ref) else {
            return Ok(());
        };

        let name = name_override.unwrap_or(instance.name.as_str());
        let mut builder = InstanceBuilder::new(instance.class).with_name(name);
        for (property, value) in &instance.properties {
            builder = builder.with_property(*property, value.clone());
        }

        let new_ref = weak_dom.insert(parent_ref, builder);
        for child in instance.children().to_vec() {
            Self::insert_instance_tree(weak_dom, source, child, new_ref, None)?;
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
    fn pack_and_unpack_round_trip_an_instance_tree() {
        use crate::config::{ModelFormat, RovueConfig};
        use crate::model_file::PackedModel;
        use crate::model_import::InstanceWriter;

        let temp = tempdir().unwrap();
        let root = temp.path();
        let dir = root.join("src/Tool");
        fs::create_dir_all(dir.join("Grip")).unwrap();
        fs::write(
            dir.join("meta.yaml"),
            "ClassName: Part\nProperties:\n  Anchored: true\n",
        )
        .unwrap();
        fs::write(dir.join("Grip/meta.yaml"), "ClassName: Part\n").unwrap();

        let config = RovueConfig::minimal_project(Some("Pack"));
        let file = dir.join("pack.rbxm");
        ProjectBuilder::pack_instance(&dir, &file, &config, root, None, false).unwrap();

        let packed = PackedModel::read(&dir, file, ModelFormat::Rbxm).unwrap();
        let instance = packed.dom.get_by_ref(packed.root_ref).unwrap();
        assert_eq!(instance.class, "Part");
        assert_eq!(
            instance.properties.get(&rbx_dom_weak::ustr("Anchored")),
            Some(&rbx_dom_weak::types::Variant::Bool(true))
        );
        assert_eq!(instance.children().len(), 1);

        let out = root.join("unpacked/Tool");
        fs::create_dir_all(&out).unwrap();
        let mut writer = InstanceWriter::new(&packed.dom, root);
        writer.plan_mount(packed.root_ref, &out);
        writer.plan_children(packed.root_ref, &out).unwrap();
        let report = writer.commit().unwrap();

        assert!(report.instances >= 2, "root and child were written");
        assert!(out.join("meta.yaml").is_file());
        assert!(out.join("Grip/meta.yaml").is_file());
    }

    #[test]
    fn a_pack_file_is_not_a_second_instance() {
        let temp = tempdir().unwrap();
        let root = temp.path();
        let dir = root.join("src/Tool");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("pack.rbxm"), b"not a real model").unwrap();

        // Without a readable model the parser reports the error, but the
        // builder must never invent a `pack` instance from the file name.
        let parsed = ProjectParser::parse_directory(&root.join("src"));
        assert!(
            parsed.is_err(),
            "an unreadable pack is an error, not an instance"
        );
    }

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

    fn tree_project(
        config: &str,
        files: &[(&str, &str)],
    ) -> (tempfile::TempDir, crate::config::RovueConfig) {
        let temp = tempdir().unwrap();
        fs::write(temp.path().join("rovue.yaml"), config).unwrap();
        for (relative, contents) in files {
            let path = temp.path().join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(path, contents).unwrap();
        }
        let config: crate::config::RovueConfig = serde_yaml::from_str(config).unwrap();
        (temp, config)
    }

    #[test]
    fn a_tree_rule_mounts_the_source_at_its_target_in_a_place() {
        let (temp, config) = tree_project(
            "name: Demo\ntree:\n  - src: src\n    target: game.ReplicatedStorage.Shared\n",
            &[
                ("src/meta.yaml", "ClassName: Folder\n"),
                ("src/Thing/meta.yaml", "ClassName: ModuleScript\n"),
                ("src/Thing/init.luau", "return 1\n"),
            ],
        );

        let output = temp.path().join("place.rbxlx");
        ProjectBuilder::build_with_config(&config, temp.path(), &output, true, true, None)
            .expect("place builds");

        let weak_dom = rbx_xml::from_reader_default(std::fs::File::open(&output).unwrap())
            .expect("place reads back");
        let data_model = weak_dom.get_by_ref(weak_dom.root_ref()).unwrap();
        let storage = data_model
            .children()
            .iter()
            .filter_map(|&r| weak_dom.get_by_ref(r))
            .find(|instance| instance.name == "ReplicatedStorage")
            .expect("ReplicatedStorage service");

        let shared = storage
            .children()
            .iter()
            .filter_map(|&r| weak_dom.get_by_ref(r))
            .find(|instance| instance.name == "Shared")
            .expect("mounted folder");
        assert_eq!(shared.class, "Folder");

        let thing = shared
            .children()
            .iter()
            .filter_map(|&r| weak_dom.get_by_ref(r))
            .find(|instance| instance.name == "Thing")
            .expect("child of the mount");
        assert_eq!(thing.class, "ModuleScript");
    }

    #[test]
    fn a_tree_rule_does_not_duplicate_an_existing_service() {
        let (temp, config) = tree_project(
            "name: Demo\ntree:\n  - src: src\n    target: game.Workspace\n",
            &[
                ("src/meta.yaml", "ClassName: Workspace\n"),
                ("src/Baseplate/meta.yaml", "ClassName: Part\n"),
            ],
        );

        let output = temp.path().join("place.rbxlx");
        ProjectBuilder::build_with_config(&config, temp.path(), &output, true, true, None)
            .expect("place builds");

        let weak_dom = rbx_xml::from_reader_default(std::fs::File::open(&output).unwrap())
            .expect("place reads back");
        let data_model = weak_dom.get_by_ref(weak_dom.root_ref()).unwrap();
        let workspaces: Vec<_> = data_model
            .children()
            .iter()
            .filter_map(|&r| weak_dom.get_by_ref(r))
            .filter(|instance| instance.name == "Workspace")
            .collect();
        assert_eq!(workspaces.len(), 1, "the service must not be duplicated");
        assert!(workspaces[0]
            .children()
            .iter()
            .filter_map(|&r| weak_dom.get_by_ref(r))
            .any(|instance| instance.name == "Baseplate"));
    }

    #[test]
    fn a_model_build_honours_the_target_name() {
        let (temp, config) = tree_project(
            "name: Demo\ntree:\n  - src: src\n    target: game.ReplicatedStorage.Shared\n",
            &[
                ("src/meta.yaml", "ClassName: Folder\n"),
                ("src/A/meta.yaml", "ClassName: Folder\n"),
                ("src/B/meta.yaml", "ClassName: Folder\n"),
            ],
        );

        let output = temp.path().join("model.rbxmx");
        ProjectBuilder::build_with_config(&config, temp.path(), &output, false, true, None)
            .expect("model builds");

        let weak_dom = rbx_xml::from_reader_default(std::fs::File::open(&output).unwrap())
            .expect("model reads back");
        let root = weak_dom.get_by_ref(weak_dom.root_ref()).unwrap();
        let children: Vec<_> = root
            .children()
            .iter()
            .filter_map(|&r| weak_dom.get_by_ref(r))
            .collect();
        assert_eq!(children.len(), 1);
        assert_eq!(children[0].name, "Shared");
        assert_eq!(children[0].children().len(), 2);
    }

    #[test]
    fn a_model_rule_keeps_the_source_folders_attributes_and_tags() {
        let (temp, config) = tree_project(
            "name: Demo\ntree:\n  - name: Plugin\n    src: src\n    target: game.Workspace.Nodeal\n",
            &[
                (
                    "src/meta.yaml",
                    "ClassName: Folder\nAttributes:\n  Name: Nodeal\nTags:\n  - Nodeal:Root\n",
                ),
                ("src/A/meta.yaml", "ClassName: Folder\n"),
                ("src/B/meta.yaml", "ClassName: Folder\n"),
            ],
        );

        let output = temp.path().join("model.rbxmx");
        ProjectBuilder::build_with_config(&config, temp.path(), &output, false, true, None)
            .expect("model builds");

        let weak_dom = rbx_xml::from_reader_default(std::fs::File::open(&output).unwrap())
            .expect("model reads back");
        let root = weak_dom.get_by_ref(weak_dom.root_ref()).unwrap();
        let plugin = root
            .children()
            .iter()
            .filter_map(|&referent| weak_dom.get_by_ref(referent))
            .find(|instance| instance.name == "Plugin")
            .expect("the rule names the container");

        match plugin.properties.get(&rbx_dom_weak::ustr("Tags")) {
            Some(Variant::Tags(tags)) => {
                let names: Vec<&str> = tags.iter().collect();
                assert_eq!(names, vec!["Nodeal:Root"], "tags must reach the model root");
            }
            other => panic!("expected Tags, got {other:?}"),
        }

        match plugin.properties.get(&rbx_dom_weak::ustr("Attributes")) {
            Some(Variant::Attributes(attributes)) => {
                let value = match attributes.get("Name") {
                    Some(Variant::String(value)) => value.as_bytes().to_vec(),
                    Some(Variant::BinaryString(value)) => value.clone().into(),
                    other => panic!("expected a string attribute, got {other:?}"),
                };
                assert_eq!(value, b"Nodeal", "attributes must reach the model root");
            }
            other => panic!("expected Attributes, got {other:?}"),
        }
    }

    #[test]
    fn a_model_file_becomes_an_instance_named_after_the_file() {
        let temp = tempdir().unwrap();
        let src = temp.path().join("src");
        let storage = src.join("ReplicatedStorage");
        fs::create_dir_all(&storage).unwrap();
        fs::write(storage.join("meta.yaml"), "ClassName: ReplicatedStorage\n").unwrap();

        // A Tarmac-style asset: the file carries the instance it produces.
        let mut model = WeakDom::new(InstanceBuilder::new("Folder").with_name("Asset"));
        let folder = model.insert(
            model.root_ref(),
            InstanceBuilder::new("Folder").with_name("Generated"),
        );
        let part = model.insert(folder, InstanceBuilder::new("Part").with_name("Brick"));
        assert!(model.get_by_ref(part).is_some());
        let mut bytes = Vec::new();
        rbx_binary::to_writer(&mut bytes, &model, &[folder]).unwrap();
        fs::write(storage.join("Asset.rbxm"), bytes).unwrap();

        let parsed_dom = ProjectParser::parse_directory(&src).unwrap();
        let (weak_dom, _roots) = ProjectBuilder::build_place_dom(&parsed_dom, &src).unwrap();

        let data_model = weak_dom.get_by_ref(weak_dom.root_ref()).unwrap();
        let storage = data_model
            .children()
            .iter()
            .filter_map(|&r| weak_dom.get_by_ref(r))
            .find(|instance| instance.name == "ReplicatedStorage")
            .expect("ReplicatedStorage");

        let asset = storage
            .children()
            .iter()
            .filter_map(|&r| weak_dom.get_by_ref(r))
            .find(|instance| instance.name == "Asset")
            .expect("model file instance");
        assert_eq!(asset.class, "Folder");

        let child = asset
            .children()
            .iter()
            .filter_map(|&r| weak_dom.get_by_ref(r))
            .find(|instance| instance.name == "Brick")
            .expect("model contents");
        assert_eq!(child.class, "Part");
    }

    #[test]
    fn a_json_model_file_builds_its_class_properties_and_children() {
        let temp = tempdir().unwrap();
        let src = temp.path().join("src");
        let storage = src.join("ReplicatedStorage");
        fs::create_dir_all(&storage).unwrap();
        fs::write(storage.join("meta.yaml"), "ClassName: ReplicatedStorage\n").unwrap();
        fs::write(
            storage.join("Widget.model.json"),
            r#"{
              "ClassName": "Part",
              "Properties": { "Size": [4, 2, 1] },
              "Children": [
                { "Name": "Handle", "ClassName": "Part" },
                { "ClassName": "Folder" }
              ]
            }"#,
        )
        .unwrap();

        let parsed_dom = ProjectParser::parse_directory(&src).unwrap();
        let (weak_dom, _roots) = ProjectBuilder::build_place_dom(&parsed_dom, &src).unwrap();

        let data_model = weak_dom.get_by_ref(weak_dom.root_ref()).unwrap();
        let storage = data_model
            .children()
            .iter()
            .filter_map(|&r| weak_dom.get_by_ref(r))
            .find(|instance| instance.name == "ReplicatedStorage")
            .expect("ReplicatedStorage");
        let widget = storage
            .children()
            .iter()
            .filter_map(|&r| weak_dom.get_by_ref(r))
            .find(|instance| instance.name == "Widget")
            .expect("Widget.model.json becomes Widget");

        assert_eq!(widget.class, "Part");
        assert_eq!(
            widget.properties.get(&rbx_dom_weak::ustr("Size")),
            Some(&Variant::Vector3(rbx_dom_weak::types::Vector3::new(
                4.0, 2.0, 1.0
            )))
        );

        let children: Vec<(&str, &str)> = widget
            .children()
            .iter()
            .filter_map(|&r| weak_dom.get_by_ref(r))
            .map(|instance| (instance.name.as_str(), instance.class.as_str()))
            .collect();
        assert!(children.contains(&("Handle", "Part")), "{children:?}");
        assert!(
            children.contains(&("Folder", "Folder")),
            "a child name defaults to its class: {children:?}"
        );
    }

    #[test]
    fn a_plugin_script_builds_with_the_plugin_run_context() {
        let temp = tempdir().unwrap();
        let src = temp.path().join("src");
        let entry = src.join("ServerScriptService").join("Entry");
        fs::create_dir_all(&entry).unwrap();
        fs::write(entry.join("init.plugin.luau"), "return nil\n").unwrap();

        let parsed_dom = ProjectParser::parse_directory(&src).unwrap();
        let (weak_dom, _roots) = ProjectBuilder::build_place_dom(&parsed_dom, &src).unwrap();

        let data_model = weak_dom.get_by_ref(weak_dom.root_ref()).unwrap();
        let service = data_model
            .children()
            .iter()
            .filter_map(|&r| weak_dom.get_by_ref(r))
            .find(|instance| instance.name == "ServerScriptService")
            .expect("ServerScriptService");
        let entry = service
            .children()
            .iter()
            .filter_map(|&r| weak_dom.get_by_ref(r))
            .find(|instance| instance.name == "Entry")
            .expect("plugin entry point");

        assert_eq!(entry.class, "Script");
        // `RunContext` is an enum; the builder maps the meta string through the
        // reflection engine, so assert the observable outcome rather than the
        // internal key spelling.
        assert!(
            entry
                .properties
                .keys()
                .any(|key| key.as_str().eq_ignore_ascii_case("RunContext")),
            "RunContext must reach the instance: {:?}",
            entry.properties.keys().collect::<Vec<_>>()
        );
    }
}

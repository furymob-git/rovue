use crate::naming::{
    apply_directory_renames, directory_entries, name_override, normalize_tree, unique_storage_name,
};
use crate::reflection::ReflectionEngine;
use crate::yaml::MetaFile;
use crate::{Result, RovueError};
use rbx_dom_weak::types::{
    Attributes, Axes, CFrame, Color3, Faces, Font, PhysicalProperties, Ref, Tags, UDim, UDim2,
    Variant,
};
use rbx_dom_weak::{Instance, WeakDom};
use serde::{Deserialize, Serialize};
use serde_yaml::Value as YamlValue;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct ModelImportOptions {
    pub source: PathBuf,
    /// Existing instance directory that receives the model's root instances.
    pub output_dir: PathBuf,
    /// Project directory used to spell `Instance` property references.
    pub project_root: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModelImportWarning {
    pub path: PathBuf,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModelImportReport {
    pub status: String,
    pub source: PathBuf,
    pub output: PathBuf,
    pub imported_instances: usize,
    pub imported_scripts: usize,
    pub warnings: Vec<ModelImportWarning>,
}

#[derive(Debug, Clone)]
struct PlannedInstance {
    referent: Ref,
    directory: PathBuf,
}

/// Import a `.rbxm` or `.rbxmx` model below an existing Rovue instance.
///
/// The model's top-level instances become children of `output_dir`. Properties
/// are written to `meta.yaml`, scripts become `init.luau`, and references
/// between imported instances are rewritten as project-relative paths.
pub fn import_model(options: &ModelImportOptions) -> Result<ModelImportReport> {
    let source = normalize_existing_file(&options.source)?;
    let output_dir = normalize_output_path(&options.output_dir);
    let project_root = normalize_output_path(&options.project_root);

    let dom = read_model(&source)?;
    let root_children: Vec<Ref> = dom.root().children().to_vec();
    if root_children.is_empty() {
        return Err(RovueError::Generic(format!(
            "Model '{}' contains no instances",
            source.display()
        )));
    }

    let mut planned = Vec::new();
    let mut ref_paths = HashMap::new();
    let mut warnings = Vec::new();
    // Root instances are inserted next to existing siblings. Seeding the set
    // with what is already there gives the import a collision-free provisional
    // folder; normalization then numbers the whole duplicate group symmetrically.
    let mut used_roots = directory_entries(&output_dir);
    for root_ref in root_children {
        plan_instance(
            &dom,
            root_ref,
            &output_dir,
            &mut used_roots,
            &mut ref_paths,
            &mut planned,
        )?;
    }

    for node in &planned {
        if node.directory.exists() {
            return Err(RovueError::Generic(format!(
                "Cannot insert model: '{}' already exists",
                node.directory.display()
            )));
        }
    }

    // Create the planned directories with a minimal meta file first. Normalizing
    // needs every imported name, including duplicates inside the model, before
    // it can allocate `Foo (1)` / `Foo (2)` globally for a parent. The real meta
    // is written afterwards so references use the final paths.
    for node in &planned {
        let instance = dom.get_by_ref(node.referent).ok_or_else(|| {
            RovueError::Generic(format!(
                "Model references missing instance {}",
                node.referent
            ))
        })?;
        fs::create_dir_all(&node.directory)?;
        let mut placeholder = MetaFile::new(&instance.class);
        if !instance.name.is_empty() {
            placeholder.name = Some(instance.name.clone());
        }
        placeholder.save_atomic(&node.directory.join("meta.yaml"))?;
    }

    let renames = normalize_tree(&output_dir)?;
    for node in &mut planned {
        node.directory = apply_directory_renames(&node.directory, &renames);
    }
    for path in ref_paths.values_mut() {
        *path = apply_directory_renames(path, &renames);
    }

    // Build every meta file after normalization and the full path map exist, so
    // references to any imported instance resolve to its final directory.
    let mut imported_scripts = 0;
    for node in &planned {
        let instance = dom.get_by_ref(node.referent).ok_or_else(|| {
            RovueError::Generic(format!(
                "Model references missing instance {}",
                node.referent
            ))
        })?;
        let (source, mut meta) = build_meta(
            instance,
            node.referent,
            &project_root,
            &ref_paths,
            &mut warnings,
        );
        let directory_name = node
            .directory
            .file_name()
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !instance.name.is_empty() {
            meta.name = name_override(&instance.name, &directory_name);
        }
        meta.save_atomic(&node.directory.join("meta.yaml"))?;
        if let Some(source) = source {
            fs::write(node.directory.join("init.luau"), source)?;
            imported_scripts += 1;
        }
    }

    Ok(ModelImportReport {
        status: "success".to_string(),
        source,
        output: output_dir,
        imported_instances: count_instances(&dom),
        imported_scripts,
        warnings,
    })
}

fn read_model(path: &Path) -> Result<WeakDom> {
    let file = File::open(path)?;
    let reader = BufReader::new(file);
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();

    let dom = match extension.as_str() {
        "rbxmx" => rbx_xml::from_reader_default(reader)
            .map_err(|error| RovueError::Generic(format!("XML model decode error: {error}")))?,
        "rbxm" => rbx_binary::from_reader(reader)
            .map_err(|error| RovueError::Generic(format!("Binary model decode error: {error}")))?,
        _ => {
            return Err(RovueError::Generic(format!(
                "Unsupported model format '{}'; expected .rbxm or .rbxmx",
                path.display()
            )))
        }
    };
    Ok(dom)
}

#[allow(clippy::too_many_arguments)]
fn plan_instance(
    dom: &WeakDom,
    referent: Ref,
    parent_dir: &Path,
    used_names: &mut HashSet<String>,
    ref_paths: &mut HashMap<Ref, PathBuf>,
    planned: &mut Vec<PlannedInstance>,
) -> Result<()> {
    let instance = dom.get_by_ref(referent).ok_or_else(|| {
        RovueError::Generic(format!("Model references missing instance {referent}"))
    })?;
    let name = unique_storage_name(&instance.name, &instance.class, used_names);
    let directory = parent_dir.join(&name);
    ref_paths.insert(referent, directory.clone());

    let mut child_names = HashSet::new();
    for &child_ref in instance.children() {
        plan_instance(
            dom,
            child_ref,
            &directory,
            &mut child_names,
            ref_paths,
            planned,
        )?;
    }

    planned.push(PlannedInstance {
        referent,
        directory,
    });
    Ok(())
}

fn build_meta(
    instance: &Instance,
    referent: Ref,
    project_root: &Path,
    ref_paths: &HashMap<Ref, PathBuf>,
    warnings: &mut Vec<ModelImportWarning>,
) -> (Option<String>, MetaFile) {
    let mut meta = MetaFile::new(&instance.class);
    let mut source = None;

    for (key, value) in &instance.properties {
        if key.eq_ignore_ascii_case("Name")
            || key.eq_ignore_ascii_case("ClassName")
            || key.eq_ignore_ascii_case("Parent")
        {
            continue;
        }

        if key.eq_ignore_ascii_case("Source") {
            if is_script_class(&instance.class) {
                if let Variant::String(text) = value {
                    source = Some(text.clone());
                    continue;
                }
            }
            warnings.push(warning_for(
                ref_paths,
                referent,
                format!("Property '{key}' cannot be represented as a Rovue script"),
            ));
            continue;
        }

        if key.eq_ignore_ascii_case("Tags") {
            if let Variant::Tags(tags) = value {
                let tags = tags_to_vec(tags);
                if !tags.is_empty() {
                    meta.tags = Some(tags);
                }
            }
            continue;
        }

        if key.eq_ignore_ascii_case("Attributes") {
            if let Variant::Attributes(attributes) = value {
                if let Some(converted) = attributes_to_yaml(attributes) {
                    meta.attributes = Some(converted);
                }
            }
            continue;
        }

        // Roblox's runtime identity is not part of the editable instance state.
        if key.eq_ignore_ascii_case("UniqueId") || key.eq_ignore_ascii_case("ScriptGuid") {
            continue;
        }

        let canonical = ReflectionEngine::canonicalize_property_name(&instance.class, key);
        // A model stores enums as ordinals (rbx-types has no enum names on the
        // value). A project stores the item name, so the panel can select it and
        // a hand edit stays readable; the build maps it back.
        let converted = match variant_to_yaml(value, project_root, ref_paths) {
            Some(YamlValue::Number(number)) if matches!(value, Variant::Enum(_)) => number
                .as_u64()
                .and_then(|ordinal| {
                    ReflectionEngine::enum_name_for(&instance.class, key)
                        .and_then(|name| ReflectionEngine::enum_item_name(&name, ordinal as u32))
                })
                .map(YamlValue::String)
                .or(Some(YamlValue::Number(number))),
            other => other,
        };
        match converted {
            Some(yaml) => {
                meta.properties.insert(canonical, yaml);
            }
            None => warnings.push(warning_for(
                ref_paths,
                referent,
                format!(
                    "Property '{key}' ({:?}) is not representable in meta.yaml",
                    value.ty()
                ),
            )),
        }
    }

    (source, meta)
}

fn variant_to_yaml(
    value: &Variant,
    project_root: &Path,
    ref_paths: &HashMap<Ref, PathBuf>,
) -> Option<YamlValue> {
    match value {
        Variant::Bool(value) => Some(YamlValue::Bool(*value)),
        Variant::String(value) => Some(YamlValue::String(value.clone())),
        Variant::Int32(value) => Some(number_i64(*value as i64)),
        Variant::Int64(value) => Some(number_i64(*value)),
        Variant::Float32(value) => Some(number_f32(*value)),
        Variant::Float64(value) => Some(number_f64(*value)),
        Variant::Enum(value) => Some(number_i64(value.to_u32() as i64)),
        Variant::Color3(value) => Some(YamlValue::String(color_to_hex(*value))),
        Variant::Color3uint8(value) => Some(YamlValue::String(color_uint8_to_hex(*value))),
        Variant::BrickColor(value) => Some(YamlValue::String(value.to_string())),
        Variant::Vector2(value) => Some(sequence_f32(&[value.x, value.y])),
        Variant::Vector2int16(value) => Some(sequence_i32(&[value.x as i32, value.y as i32])),
        Variant::Vector3(value) => Some(sequence_f32(&[value.x, value.y, value.z])),
        Variant::Vector3int16(value) => Some(sequence_i32(&[
            value.x as i32,
            value.y as i32,
            value.z as i32,
        ])),
        Variant::UDim(value) => Some(sequence_udim(*value)),
        Variant::UDim2(value) => Some(sequence_udim2(*value)),
        Variant::NumberRange(value) => Some(sequence_f32(&[value.min, value.max])),
        Variant::Rect(value) => Some(sequence_f32(&[
            value.min.x,
            value.min.y,
            value.max.x,
            value.max.y,
        ])),
        Variant::Ray(value) => Some(sequence_f32(&[
            value.origin.x,
            value.origin.y,
            value.origin.z,
            value.direction.x,
            value.direction.y,
            value.direction.z,
        ])),
        Variant::Region3(value) => Some(sequence_f32(&[
            value.min.x,
            value.min.y,
            value.min.z,
            value.max.x,
            value.max.y,
            value.max.z,
        ])),
        Variant::Region3int16(value) => Some(sequence_i32(&[
            value.min.x as i32,
            value.min.y as i32,
            value.min.z as i32,
            value.max.x as i32,
            value.max.y as i32,
            value.max.z as i32,
        ])),
        Variant::CFrame(value) => Some(cframe_to_yaml(*value)),
        Variant::OptionalCFrame(value) => match value {
            Some(cframe) => Some(cframe_to_yaml(*cframe)),
            None => Some(YamlValue::Null),
        },
        Variant::NumberSequence(value) => Some(YamlValue::Sequence(
            value
                .keypoints
                .iter()
                .map(|keypoint| sequence_f32(&[keypoint.time, keypoint.value, keypoint.envelope]))
                .collect(),
        )),
        Variant::ColorSequence(value) => Some(YamlValue::Sequence(
            value
                .keypoints
                .iter()
                .map(|keypoint| {
                    YamlValue::Sequence(vec![
                        number_f32(keypoint.time),
                        YamlValue::String(color_to_hex(keypoint.color)),
                    ])
                })
                .collect(),
        )),
        Variant::Faces(value) => Some(flags_to_yaml(faces_names(*value))),
        Variant::Axes(value) => Some(flags_to_yaml(axes_names(*value))),
        Variant::Font(value) => Some(YamlValue::String(font_to_string(value))),
        Variant::PhysicalProperties(value) => Some(physical_properties_to_yaml(*value)),
        Variant::Content(value) => {
            let content: &str = value.as_ref();
            Some(YamlValue::String(content.to_string()))
        }
        Variant::Ref(value) => ref_to_yaml(*value, project_root, ref_paths),
        Variant::Tags(_) | Variant::Attributes(_) | Variant::UniqueId(_) => None,
        Variant::BinaryString(_) | Variant::SharedString(_) => None,
        Variant::MaterialColors(_) | Variant::SecurityCapabilities(_) => None,
        _ => None,
    }
}

fn ref_to_yaml(
    value: Ref,
    project_root: &Path,
    ref_paths: &HashMap<Ref, PathBuf>,
) -> Option<YamlValue> {
    if value.is_none() {
        return Some(YamlValue::String(String::new()));
    }
    let target = ref_paths.get(&value)?;
    let relative = target.strip_prefix(project_root).ok()?;
    let path = relative
        .components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/");
    Some(YamlValue::String(path))
}

fn cframe_to_yaml(value: CFrame) -> YamlValue {
    sequence_f32(&[
        value.position.x,
        value.position.y,
        value.position.z,
        value.orientation.x.x,
        value.orientation.x.y,
        value.orientation.x.z,
        value.orientation.y.x,
        value.orientation.y.y,
        value.orientation.y.z,
        value.orientation.z.x,
        value.orientation.z.y,
        value.orientation.z.z,
    ])
}

fn physical_properties_to_yaml(value: PhysicalProperties) -> YamlValue {
    match value {
        PhysicalProperties::Default => YamlValue::String("default".to_string()),
        PhysicalProperties::Custom(custom) => sequence_f32(&[
            custom.density,
            custom.friction,
            custom.elasticity,
            custom.friction_weight,
            custom.elasticity_weight,
        ]),
    }
}

fn font_to_string(value: &Font) -> String {
    // `property_to_variant` reads the family, weight and style as a
    // comma-separated triple (for example `SourceSansPro, Bold, Normal`).
    format!("{}, {:?}, {:?}", value.family, value.weight, value.style)
}

fn attributes_to_yaml(attributes: &Attributes) -> Option<BTreeMap<String, YamlValue>> {
    let mut converted = BTreeMap::new();
    for (name, value) in attributes.iter() {
        let yaml = match value {
            Variant::Bool(value) => Some(YamlValue::Bool(*value)),
            Variant::String(value) => Some(YamlValue::String(value.clone())),
            Variant::Int32(value) => Some(number_i64(*value as i64)),
            Variant::Int64(value) => Some(number_i64(*value)),
            Variant::Float32(value) => Some(number_f32(*value)),
            Variant::Float64(value) => Some(number_f64(*value)),
            _ => None,
        };
        if let Some(yaml) = yaml {
            converted.insert(name.clone(), yaml);
        }
    }
    if converted.is_empty() {
        None
    } else {
        Some(converted)
    }
}

fn tags_to_vec(tags: &Tags) -> Vec<String> {
    tags.iter().map(ToOwned::to_owned).collect()
}

fn faces_names(value: Faces) -> Vec<String> {
    [
        ("Right", Faces::RIGHT),
        ("Top", Faces::TOP),
        ("Back", Faces::BACK),
        ("Left", Faces::LEFT),
        ("Bottom", Faces::BOTTOM),
        ("Front", Faces::FRONT),
    ]
    .into_iter()
    .filter(|(_, flag)| value.contains(*flag))
    .map(|(name, _)| name.to_string())
    .collect()
}

fn axes_names(value: Axes) -> Vec<String> {
    [("X", Axes::X), ("Y", Axes::Y), ("Z", Axes::Z)]
        .into_iter()
        .filter(|(_, flag)| value.contains(*flag))
        .map(|(name, _)| name.to_string())
        .collect()
}

fn flags_to_yaml(names: Vec<String>) -> YamlValue {
    YamlValue::Sequence(names.into_iter().map(YamlValue::String).collect())
}

fn sequence_f32(values: &[f32]) -> YamlValue {
    YamlValue::Sequence(values.iter().map(|value| number_f32(*value)).collect())
}

fn sequence_i32(values: &[i32]) -> YamlValue {
    YamlValue::Sequence(
        values
            .iter()
            .map(|value| number_i64(*value as i64))
            .collect(),
    )
}

fn sequence_udim(value: UDim) -> YamlValue {
    YamlValue::Sequence(vec![
        number_f32(value.scale),
        number_i64(value.offset as i64),
    ])
}

fn sequence_udim2(value: UDim2) -> YamlValue {
    YamlValue::Sequence(vec![
        number_f32(value.x.scale),
        number_i64(value.x.offset as i64),
        number_f32(value.y.scale),
        number_i64(value.y.offset as i64),
    ])
}

fn number_i64(value: i64) -> YamlValue {
    YamlValue::Number(serde_yaml::Number::from(value))
}

fn number_f32(value: f32) -> YamlValue {
    number_f64(value as f64)
}

fn number_f64(value: f64) -> YamlValue {
    if value.is_finite() {
        YamlValue::Number(serde_yaml::Number::from(value))
    } else {
        YamlValue::String(value.to_string())
    }
}

fn color_to_hex(value: Color3) -> String {
    let bytes = rbx_dom_weak::types::Color3uint8::from(value);
    color_uint8_to_hex(bytes)
}

fn color_uint8_to_hex(value: rbx_dom_weak::types::Color3uint8) -> String {
    format!("#{:02X}{:02X}{:02X}", value.r, value.g, value.b)
}

fn is_script_class(class_name: &str) -> bool {
    matches!(class_name, "Script" | "LocalScript" | "ModuleScript")
}

fn warning_for(
    ref_paths: &HashMap<Ref, PathBuf>,
    referent: Ref,
    reason: String,
) -> ModelImportWarning {
    ModelImportWarning {
        path: ref_paths
            .get(&referent)
            .cloned()
            .unwrap_or_else(|| PathBuf::from(".")),
        reason,
    }
}

fn count_instances(dom: &WeakDom) -> usize {
    dom.descendants().skip(1).count()
}

fn normalize_existing_file(path: &Path) -> Result<PathBuf> {
    let canonical = fs::canonicalize(path).map_err(|error| {
        RovueError::Generic(format!("Cannot read model '{}': {error}", path.display()))
    })?;
    if !canonical.is_file() {
        return Err(RovueError::Generic(format!(
            "Model path '{}' is not a file",
            canonical.display()
        )));
    }
    Ok(canonical)
}

fn normalize_output_path(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbx_dom_weak::InstanceBuilder;
    use std::io::BufWriter;
    use tempfile::tempdir;

    fn sample_dom() -> WeakDom {
        let mut dom = WeakDom::new(InstanceBuilder::new("DataModel"));
        let root = dom.root_ref();
        let folder = dom.insert(
            root,
            InstanceBuilder::new("Folder")
                .with_name("Imported")
                .with_property("Archivable", false),
        );
        dom.insert(
            folder,
            InstanceBuilder::new("Part")
                .with_name("Brick")
                .with_property("Anchored", true)
                .with_property("Size", rbx_dom_weak::types::Vector3::new(4.0, 1.0, 2.0)),
        );
        dom.insert(
            folder,
            InstanceBuilder::new("ModuleScript")
                .with_name("Hello")
                .with_property("Source", Variant::String("return 1\n".to_string())),
        );
        dom
    }

    fn write_binary(path: &Path, dom: &WeakDom) {
        let refs = dom.root().children().to_vec();
        let file = File::create(path).unwrap();
        rbx_binary::to_writer(BufWriter::new(file), dom, &refs).unwrap();
    }

    #[test]
    fn imports_binary_model_and_preserves_properties_and_scripts() {
        let temp = tempdir().unwrap();
        let model = temp.path().join("model.rbxm");
        write_binary(&model, &sample_dom());
        let output = temp.path().join("project/src/Target");
        fs::create_dir_all(&output).unwrap();

        let report = import_model(&ModelImportOptions {
            source: model,
            output_dir: output.clone(),
            project_root: temp.path().join("project"),
        })
        .unwrap();

        assert_eq!(report.imported_instances, 3);
        assert_eq!(report.imported_scripts, 1);
        let folder_meta = fs::read_to_string(output.join("Imported/meta.yaml")).unwrap();
        assert!(folder_meta.contains("Archivable: false"));
        let part_meta = fs::read_to_string(output.join("Imported/Brick/meta.yaml")).unwrap();
        assert!(part_meta.contains("Size: [4.0, 1.0, 2.0]"));
        assert!(part_meta.contains("Anchored: true"));
        assert_eq!(
            fs::read_to_string(output.join("Imported/Hello/init.luau")).unwrap(),
            "return 1\n"
        );
    }

    #[test]
    fn imports_xml_model() {
        let temp = tempdir().unwrap();
        let model = temp.path().join("model.rbxmx");
        let dom = sample_dom();
        let refs = dom.root().children().to_vec();
        let file = File::create(&model).unwrap();
        rbx_xml::to_writer_default(BufWriter::new(file), &dom, &refs).unwrap();
        let output = temp.path().join("out");
        fs::create_dir_all(&output).unwrap();

        import_model(&ModelImportOptions {
            source: model,
            output_dir: output.clone(),
            project_root: temp.path().to_path_buf(),
        })
        .unwrap();

        assert!(output.join("Imported/Brick/meta.yaml").exists());
    }

    #[test]
    fn duplicate_and_unsafe_names_keep_their_roblox_name() {
        let temp = tempdir().unwrap();
        let mut dom = WeakDom::new(InstanceBuilder::new("DataModel"));
        let root = dom.root_ref();
        let holder = dom.insert(root, InstanceBuilder::new("Folder").with_name("Holder"));
        dom.insert(holder, InstanceBuilder::new("Part").with_name("Twin"));
        dom.insert(holder, InstanceBuilder::new("Part").with_name("Twin"));
        dom.insert(holder, InstanceBuilder::new("Part").with_name("A/B"));

        let model = temp.path().join("duplicates.rbxm");
        write_binary(&model, &dom);
        let output = temp.path().join("project/src/Target");
        fs::create_dir_all(&output).unwrap();

        let report = import_model(&ModelImportOptions {
            source: model,
            output_dir: output.clone(),
            project_root: temp.path().join("project"),
        })
        .unwrap();

        assert!(
            report.warnings.is_empty(),
            "names are representable, warnings were: {:?}",
            report.warnings
        );
        for name in ["Twin (1)", "Twin (2)"] {
            let meta =
                fs::read_to_string(output.join("Holder").join(name).join("meta.yaml")).unwrap();
            assert!(meta.contains("Name: Twin"), "{name} meta was:\n{meta}");
        }
        let unsafe_name = fs::read_to_string(output.join("Holder/A_B/meta.yaml")).unwrap();
        assert!(
            unsafe_name.contains("Name: A/B"),
            "unsafe name was not preserved:\n{unsafe_name}"
        );

        let parsed = crate::parser::ProjectParser::parse_directory(&output).unwrap();
        let mut names: Vec<String> = parsed
            .nodes
            .values()
            .filter(|node| node.class_name == "Part")
            .map(|node| node.name.clone())
            .collect();
        names.sort();
        assert_eq!(names, vec!["A/B", "Twin", "Twin"]);
    }

    #[test]
    fn an_existing_sibling_gets_a_storage_alias_instead_of_a_collision() {
        let temp = tempdir().unwrap();
        let mut dom = WeakDom::new(InstanceBuilder::new("DataModel"));
        dom.insert(
            dom.root_ref(),
            InstanceBuilder::new("Part").with_name("Brick"),
        );
        let model = temp.path().join("brick.rbxm");
        write_binary(&model, &dom);
        let output = temp.path().join("project/src/Target");
        fs::create_dir_all(output.join("Brick")).unwrap();
        fs::write(output.join("Brick/meta.yaml"), "ClassName: Part\n").unwrap();

        import_model(&ModelImportOptions {
            source: model,
            output_dir: output.clone(),
            project_root: temp.path().join("project"),
        })
        .unwrap();

        for name in ["Brick (1)", "Brick (2)"] {
            let meta = fs::read_to_string(output.join(name).join("meta.yaml")).unwrap();
            assert!(meta.contains("Name: Brick"), "{name} meta was:\n{meta}");
        }
    }

    #[test]
    fn references_use_the_final_duplicate_directory() {
        let temp = tempdir().unwrap();
        let mut dom = WeakDom::new(InstanceBuilder::new("DataModel"));
        let root = dom.root_ref();
        let target = dom.insert(root, InstanceBuilder::new("Part").with_name("Target"));
        dom.insert(root, InstanceBuilder::new("Part").with_name("Target"));
        dom.insert(
            root,
            InstanceBuilder::new("Folder")
                .with_name("Holder")
                .with_property("PrimaryPart", Variant::Ref(target)),
        );
        let model = temp.path().join("duplicate-refs.rbxm");
        write_binary(&model, &dom);
        let output = temp.path().join("project/src/Target");
        fs::create_dir_all(&output).unwrap();

        import_model(&ModelImportOptions {
            source: model,
            output_dir: output.clone(),
            project_root: temp.path().join("project"),
        })
        .unwrap();

        let meta = fs::read_to_string(output.join("Holder/meta.yaml")).unwrap();
        assert!(
            meta.contains("PrimaryPart: src/Target/Target (1)"),
            "reference kept a provisional path:\n{meta}"
        );
        for name in ["Target (1)", "Target (2)"] {
            assert!(output.join(name).join("meta.yaml").exists(), "{name}");
        }
    }

    #[test]
    fn writes_instance_references_as_project_relative_paths() {
        let temp = tempdir().unwrap();
        let mut dom = WeakDom::new(InstanceBuilder::new("DataModel"));
        let root = dom.root_ref();
        let target = dom.insert(root, InstanceBuilder::new("Part").with_name("Target"));
        dom.insert(
            root,
            InstanceBuilder::new("Folder")
                .with_name("Holder")
                .with_property("PrimaryPart", Variant::Ref(target)),
        );
        let model = temp.path().join("refs.rbxm");
        write_binary(&model, &dom);
        let output = temp.path().join("project/src/Target");
        fs::create_dir_all(&output).unwrap();

        import_model(&ModelImportOptions {
            source: model,
            output_dir: output.clone(),
            project_root: temp.path().join("project"),
        })
        .unwrap();

        let meta = fs::read_to_string(output.join("Holder/meta.yaml")).unwrap();
        assert!(
            meta.contains("PrimaryPart: src/Target/Target"),
            "meta was:\n{meta}"
        );
    }
}

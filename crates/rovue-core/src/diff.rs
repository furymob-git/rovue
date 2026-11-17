use crate::config::{Direction, ModelWrite, PolicyMatch, RovueConfig, Scope};
use crate::dom::RovueDom;
use crate::sync::SyncEngine;
use crate::yaml::MetaFile;
use crate::{Result, RovueError};
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;
use tracing::{info, warn};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StudioInstanceSnapshot {
    pub path: String,
    #[serde(rename = "ClassName")]
    pub class_name: String,
    #[serde(rename = "Properties", default)]
    pub properties: Option<BTreeMap<String, JsonValue>>,
    #[serde(rename = "Attributes", default)]
    pub attributes: Option<BTreeMap<String, JsonValue>>,
    #[serde(rename = "Tags", default)]
    pub tags: Option<Vec<String>>,
    #[serde(rename = "ScriptContent", default)]
    pub script_content: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiffItemReport {
    pub path: String,
    pub class_name: String,
    pub diff_type: String, // "ADDED_IN_STUDIO", "ADDED_ON_DISK", "MODIFIED", "DELETED"
    pub details: String,
    pub studio_source: Option<String>,
    pub disk_source: Option<String>,
}

pub struct DiffEngine;

impl DiffEngine {
    pub fn compute_diff(
        disk_dom: &RovueDom,
        studio_snapshot: &[StudioInstanceSnapshot],
        watch_dir: &Path,
        config: &RovueConfig,
    ) -> Vec<DiffItemReport> {
        let mut diffs = Vec::new();

        // Build normalized map of disk instances: roblox_path -> (node_path, RovueNode)
        let mut disk_by_roblox_path = HashMap::new();
        for (node_path, node) in &disk_dom.nodes {
            let rbx_path = SyncEngine::map_path_to_roblox(node_path, watch_dir, config);
            let norm_path = normalize_roblox_path(&rbx_path);
            // A directory that has no Roblox counterpart (it lives outside the
            // watch directory) is not an instance the diff can talk about.
            if !is_ignored_roblox_path(&norm_path) && SyncEngine::is_valid_roblox_path(&norm_path) {
                disk_by_roblox_path.insert(norm_path, (node_path, node));
            }
        }

        // Build normalized map of Studio instances: norm_path -> StudioInstanceSnapshot
        let mut studio_by_norm_path = HashMap::new();
        for item in studio_snapshot {
            let norm_path = normalize_roblox_path(&item.path);
            // Studio can already hold junk this project never owned (a Folder
            // chain named after a disk path, for instance). It is not an instance
            // the diff can resolve to disk, so it is not reported as a change.
            // Paths beyond a rule's `depth` are equally not part of the project:
            // reporting them would let the reconciliation window write outside
            // the policy.
            if !is_ignored_roblox_path(&norm_path)
                && SyncEngine::is_valid_roblox_path(&norm_path)
                && path_is_in_sync_scope(&item.path, config)
            {
                studio_by_norm_path.insert(norm_path, item);
            }
        }

        let mut all_paths: HashSet<String> = HashSet::new();
        for k in disk_by_roblox_path.keys() {
            all_paths.insert(k.clone());
        }
        for k in studio_by_norm_path.keys() {
            all_paths.insert(k.clone());
        }

        let mut sorted_paths: Vec<String> = all_paths.into_iter().collect();
        sorted_paths.sort();

        for path in sorted_paths {
            let disk_item = disk_by_roblox_path.get(&path);
            let studio_item = studio_by_norm_path.get(&path);

            match (disk_item, studio_item) {
                (Some((_node_path, disk_node)), None) => {
                    // Exists on disk, not in Studio
                    diffs.push(DiffItemReport {
                        path: path.clone(),
                        class_name: disk_node.class_name.clone(),
                        diff_type: "ADDED_ON_DISK".to_string(),
                        // The row already shows the class name, and the plugin's
                        // diff list shows the side in its filter chips. Keep the
                        // second line about what the choice will do.
                        details: "Only on disk · push will create it in Studio".to_string(),
                        studio_source: None,
                        disk_source: disk_node.script_content.clone(),
                    });
                }
                (None, Some(studio_inst)) => {
                    // Exists in Studio, not on disk
                    diffs.push(DiffItemReport {
                        path: path.clone(),
                        class_name: studio_inst.class_name.clone(),
                        diff_type: "ADDED_IN_STUDIO".to_string(),
                        details: "Only in Studio · pull will create it on disk".to_string(),
                        studio_source: studio_inst.script_content.clone(),
                        disk_source: None,
                    });
                }
                (Some((_node_path, disk_node)), Some(studio_inst)) => {
                    // Exists in both: compare class, script content, or properties
                    let mut differences = Vec::new();

                    if disk_node.class_name != studio_inst.class_name {
                        differences.push(format!(
                            "Class mismatch: Disk is '{}', Studio is '{}'",
                            disk_node.class_name, studio_inst.class_name
                        ));
                    }

                    let disk_script = disk_node.script_content.as_deref().unwrap_or("").trim();
                    let studio_script = studio_inst.script_content.as_deref().unwrap_or("").trim();

                    if (disk_node.script_content.is_some() || studio_inst.script_content.is_some())
                        && disk_script != studio_script
                    {
                        differences.push("Script source differs".to_string());
                    }

                    if tags_differ(disk_node.tags.as_ref(), studio_inst.tags.as_ref()) {
                        differences.push("Tags differ".to_string());
                    }

                    if attributes_differ(
                        disk_node.attributes.as_ref(),
                        studio_inst.attributes.as_ref(),
                    ) {
                        differences.push("Attributes differ".to_string());
                    }

                    if !differences.is_empty() {
                        diffs.push(DiffItemReport {
                            path: path.clone(),
                            class_name: studio_inst.class_name.clone(),
                            diff_type: "MODIFIED".to_string(),
                            details: differences.join(" · "),
                            studio_source: studio_inst.script_content.clone(),
                            disk_source: disk_node.script_content.clone(),
                        });
                    }
                }
                (None, None) => {}
            }
        }

        diffs
    }

    pub fn apply_studio_snapshot_to_disk(
        studio_snapshot: &[StudioInstanceSnapshot],
        watch_dir: &Path,
        config: &RovueConfig,
        sync_engine: Option<&SyncEngine>,
    ) -> Result<()> {
        use indicatif::{ProgressBar, ProgressStyle};

        let total = studio_snapshot.len() as u64;
        let pb = if total > 0 {
            let pb = ProgressBar::new(total);
            pb.set_style(
                ProgressStyle::default_bar()
                    .template(
                        "{prefix:.cyan.bold} [{bar:30.cyan/blue}] {pos}/{len} ({percent}%) {msg}",
                    )
                    .unwrap_or_else(|_| ProgressStyle::default_bar())
                    .progress_chars("━╾─"),
            );
            pb.set_prefix("[sync:disk]");
            Some(pb)
        } else {
            None
        };

        // Two Studio instances can share a name (Roblox allows it), and a disk
        // directory cannot: both would land in the same folder and the last one
        // written would silently win. Refuse the whole snapshot instead of
        // dropping one of them without telling anyone.
        let mut claimed_dirs: std::collections::BTreeMap<std::path::PathBuf, String> =
            std::collections::BTreeMap::new();
        for item in studio_snapshot {
            if !path_is_in_sync_scope(&item.path, config)
                || !allows_studio_to_disk(&item.path, config)
            {
                continue;
            }
            let disk_dir = SyncEngine::map_roblox_to_disk(&item.path, watch_dir, config);
            if let Some(existing) = claimed_dirs.insert(disk_dir.clone(), item.path.clone()) {
                if existing != item.path {
                    return Err(RovueError::Generic(format!(
                        "Studio has two instances named {:?} and {:?} under the same parent; \
                         disk cannot hold both in {:?}. Rename one of them and pull again.",
                        existing, item.path, disk_dir
                    )));
                }
            }
        }

        // A Studio snapshot describes the whole DataModel, but a project only
        // owns the subtrees its sync rules target. Writing anything else lands
        // next to the project files and the next push then tries to recreate
        // services inside the project tree.
        let mut outside_scope: Vec<String> = Vec::new();
        let mut had_failure = false;
        // Every path this batch writes, so the whole batch can be guarded once
        // it is written.
        let mut touched: Vec<std::path::PathBuf> = Vec::new();

        // Packed models are one file, not a directory tree: group their Studio
        // instances by model root and rewrite each file once. Going through the
        // per-instance writer would create a folder named after the model, which
        // the next parse would treat as a plain Folder and never reconcile with
        // the file.
        let mut model_groups: BTreeMap<
            std::path::PathBuf,
            (
                crate::model_file::ModelFileLocation,
                crate::config::ModelsConfig,
                Vec<&StudioInstanceSnapshot>,
            ),
        > = BTreeMap::new();
        for item in studio_snapshot {
            if !path_is_in_sync_scope(&item.path, config)
                || !allows_studio_to_disk(&item.path, config)
            {
                continue;
            }
            let disk_dir = SyncEngine::map_roblox_to_disk(&item.path, watch_dir, config);
            if let Some((location, models)) =
                crate::model_file::location_for(watch_dir, config, &disk_dir)
            {
                model_groups
                    .entry(location.root_dir.clone())
                    .or_insert_with(|| (location, models, Vec::new()))
                    .2
                    .push(item);
            }
        }

        for (root_dir, (location, models, items)) in model_groups {
            if models.write == ModelWrite::Never {
                warn!(
                    "Skipping pull into '{}': its model policy is `write: never` (RV036).",
                    location.file.display()
                );
                continue;
            }
            if let Some(engine) = sync_engine {
                engine.lock_path(&root_dir);
                engine.lock_path(&location.file);
            }
            if let Err(error) = write_model_snapshot(&location, &items, watch_dir, config) {
                warn!(
                    "Failed to update packed model '{}': {error}",
                    location.file.display()
                );
                had_failure = true;
                continue;
            }
            if let Some(engine) = sync_engine {
                engine.lock_path(&root_dir);
                engine.lock_path(&location.file);
                touched.push(location.file.clone());
            }
        }

        for item in studio_snapshot {
            if !path_is_in_sync_scope(&item.path, config) {
                outside_scope.push(item.path.clone());
                continue;
            }
            // Ownership and direction: a disk-owned or Studio-owned subtree is
            // not written from a snapshot, whatever the snapshot contains.
            if !allows_studio_to_disk(&item.path, config) {
                outside_scope.push(item.path.clone());
                continue;
            }

            if let Some(ref pb) = pb {
                pb.set_message(item.path.clone());
            }

            let disk_dir = SyncEngine::map_roblox_to_disk(&item.path, watch_dir, config);

            // Handled by the model pre-pass above.
            if crate::model_file::location_for(watch_dir, config, &disk_dir).is_some() {
                continue;
            }

            let meta_path = disk_dir.join("meta.yaml");
            let script_path = disk_dir.join("init.luau");

            if let Some(engine) = sync_engine {
                engine.lock_path(&disk_dir);
                engine.lock_path(&meta_path);
                engine.lock_path(&script_path);
            }

            if let Err(e) = fs::create_dir_all(&disk_dir) {
                warn!("Failed to create directory {:?}: {}", disk_dir, e);
                had_failure = true;
                continue;
            }

            // Convert json properties to serde_yaml properties.
            //
            // A value equal to the class default is left out: a new instance
            // already holds it, so writing it would only restate the engine and
            // turn every file into a full property dump. `is_captured_default`
            // answers that question from a capture and from nothing else — the
            // reflection table publishes no engine default (Roblox's own API
            // dump carries `Default` on function parameters only), so a value
            // must never drop out of a project because a stale table guessed
            // wrong.
            let mut yaml_properties = BTreeMap::new();
            if let Some(ref props) = item.properties {
                let mut mapped_props = serde_json::Map::new();
                for (k, v) in props {
                    // A derived member is not a value the project owns: `Mass`
                    // changes with the assembly, `BasePart.Rotation` is a
                    // decomposition of `CFrame`. Writing them would restate the
                    // engine and contradict the canonical property beside them.
                    if !crate::reflection::ReflectionEngine::is_writable_property(
                        &item.class_name,
                        k,
                    ) || crate::reflection::ReflectionEngine::is_derived_alias_property(
                        &item.class_name,
                        k,
                    ) {
                        continue;
                    }
                    // A protected property is excluded from the default rule
                    // entirely: a capture (or a stale database) that happens to
                    // agree with a divergent default must never be what makes it
                    // leave the file.
                    if !crate::reflection::ReflectionEngine::never_treated_as_default(k)
                        && !crate::reflection::ReflectionEngine::is_protected_property(
                            &item.class_name,
                            k,
                        )
                        && crate::reflection::ReflectionEngine::is_captured_default(
                            &item.class_name,
                            k,
                            v,
                        )
                    {
                        continue;
                    }
                    mapped_props.insert(k.clone(), v.clone());
                }
                SyncEngine::map_instance_properties_to_workspace(
                    &mut mapped_props,
                    &item.class_name,
                    watch_dir,
                    config,
                );
                for (k, v) in mapped_props {
                    let (normalized_key, normalized_value) =
                        crate::reflection::ReflectionEngine::normalize_script_property(
                            &item.class_name,
                            &k,
                            &v,
                        );
                    if let Ok(yaml_val) = serde_yaml::to_value(normalized_value) {
                        let canonical_key =
                            crate::reflection::ReflectionEngine::canonicalize_property_name(
                                &item.class_name,
                                &normalized_key,
                            );
                        yaml_properties.insert(canonical_key, yaml_val);
                    }
                }
            }

            let mut yaml_attributes = None;
            if let Some(ref attrs) = item.attributes {
                let mut attr_map = BTreeMap::new();
                for (k, v) in attrs {
                    // Studio stamps its own bookkeeping onto services (load
                    // migration flags and friends). They describe the place
                    // Studio opened, not the project, so they never belong in
                    // its files.
                    if k.to_ascii_lowercase().starts_with("rbx_") {
                        continue;
                    }
                    if let Ok(yaml_val) = serde_yaml::to_value(v) {
                        attr_map.insert(k.clone(), yaml_val);
                    }
                }
                if !attr_map.is_empty() {
                    yaml_attributes = Some(attr_map);
                }
            }

            let meta = MetaFile {
                class_name: item.class_name.clone(),
                name: None,
                properties: yaml_properties,
                attributes: yaml_attributes,
                tags: item.tags.clone(),
            };

            if let Err(e) = meta.save_atomic(&meta_path) {
                warn!("Failed to save metadata to {:?}: {}", meta_path, e);
                had_failure = true;
                continue;
            }

            if let Some(ref source) = item.script_content {
                if let Err(e) = fs::write(&script_path, source) {
                    warn!("Failed to save script to {:?}: {}", script_path, e);
                    had_failure = true;
                }
            }

            if let Some(engine) = sync_engine {
                engine.lock_path(&disk_dir);
                engine.lock_path(&meta_path);
                engine.lock_path(&script_path);
                touched.push(disk_dir.clone());
                touched.push(meta_path.clone());
                touched.push(script_path.clone());
            }

            if let Some(ref pb) = pb {
                pb.inc(1);
            }
        }

        // The batch is guarded once more now that it is written. The guard
        // taken per file covers the write itself, but a write of many files
        // can take longer than the guard's window, and the watcher only
        // reports those files once the whole batch is on disk.
        if let Some(engine) = sync_engine {
            for path in &touched {
                engine.lock_path(path);
            }
        }

        SyncEngine::report_skipped_paths("Studio", &outside_scope);

        if let Err(e) =
            remove_instances_missing_from_snapshot(studio_snapshot, watch_dir, config, sync_engine)
        {
            warn!("Failed to prune stale disk instances: {}", e);
            had_failure = true;
        }

        if let Some(pb) = pb {
            pb.finish_and_clear();
        }

        if had_failure {
            return Err(RovueError::Generic(
                "Failed to apply Studio snapshot to disk".to_string(),
            ));
        }
        Ok(())
    }
}

/// Write the Studio state of one packed model back to its file.
///
/// The existing file is the base: properties Studio did not send (or that this
/// side cannot represent) stay as they are. That is deliberately conservative —
/// a pull must never turn a working model into a lossy one. New Studio instances
/// under the model are created; existing ones are updated in place.
fn write_model_snapshot(
    location: &crate::model_file::ModelFileLocation,
    items: &[&StudioInstanceSnapshot],
    watch_dir: &Path,
    config: &RovueConfig,
) -> Result<()> {
    let mut packed = crate::model_file::PackedModel::read(
        &location.root_dir,
        location.file.clone(),
        location.format,
    )?;

    for item in items {
        let disk_path = SyncEngine::map_roblox_to_disk(&item.path, watch_dir, config);
        let referent = crate::model_file::ensure_instance(
            &mut packed.dom,
            packed.root_ref,
            &location.root_dir,
            &disk_path,
            &item.class_name,
        );
        crate::model_file::apply_studio_state(
            &mut packed.dom,
            referent,
            &item.class_name,
            item.properties.as_ref(),
            &[],
            item.attributes.as_ref(),
            &[],
            item.tags.as_deref(),
            item.script_content.as_deref(),
        );
    }

    let root_name = location
        .root_dir
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| crate::model_file::MODEL_STEM.to_string());
    if let Some(root) = packed.dom.get_by_ref_mut(packed.root_ref) {
        root.name = root_name;
    }

    let roots = packed.dom.root().children().to_vec();
    crate::model_file::write_dom(&mut packed.dom, &roots, &location.file)
}

/// Pull is authoritative for instances that Studio reported. Directories that
/// live inside a sync rule but were absent from the snapshot no longer exist in
/// Studio, so they are removed from disk as well. The watch root and rule
/// containers are never deleted.
fn remove_instances_missing_from_snapshot(
    studio_snapshot: &[StudioInstanceSnapshot],
    watch_dir: &Path,
    config: &RovueConfig,
    sync_engine: Option<&SyncEngine>,
) -> Result<()> {
    if studio_snapshot.is_empty() {
        return Ok(());
    }

    let scoped_paths: HashSet<String> = studio_snapshot
        .iter()
        .map(|item| normalize_roblox_path(&item.path))
        .collect();

    // A snapshot only describes the rule targets it actually mentions. When it
    // drops a chunk, or the place only loaded part of the project, pruning every
    // unmentioned directory would wipe the rest of the project from disk. So a
    // target is only pruned when the snapshot proves it looked inside it.
    let mut prune_everywhere = false;
    let mut covered_targets: Vec<String> = Vec::new();
    for rule in config.effective_tree_rules() {
        let target = normalize_roblox_path(&rule.target);
        let target = target.trim_matches('/');
        if target.is_empty() || target == "game" || target == "DataModel" {
            // The project mirrors the whole DataModel: the snapshot covers it.
            prune_everywhere = true;
            break;
        }
        if scoped_paths
            .iter()
            .any(|path| path == target || path.starts_with(&format!("{target}/")))
        {
            covered_targets.push(target.to_string());
        }
    }

    if !prune_everywhere && covered_targets.is_empty() {
        info!(
            "Snapshot mentions none of the project's sync targets ({} instance(s)); keeping disk instances",
            studio_snapshot.len()
        );
        return Ok(());
    }

    let mut stale: Vec<std::path::PathBuf> = Vec::new();
    for entry in walkdir::WalkDir::new(watch_dir)
        .into_iter()
        .filter_map(|entry| entry.ok())
    {
        let path = entry.path();
        if !entry.file_type().is_dir() || path == watch_dir {
            continue;
        }
        if !path.join("meta.yaml").exists() {
            continue;
        }
        let roblox_path =
            normalize_roblox_path(&SyncEngine::map_path_to_roblox(path, watch_dir, config));
        if is_ignored_roblox_path(&roblox_path) {
            continue;
        }
        if !path_is_inside_sync_scope(&roblox_path, config)
            || !allows_studio_to_disk(&roblox_path, config)
        {
            continue;
        }
        if !prune_everywhere
            && !covered_targets.iter().any(|target| {
                roblox_path == *target || roblox_path.starts_with(&format!("{target}/"))
            })
        {
            continue;
        }
        if !scoped_paths.contains(&roblox_path) {
            stale.push(path.to_path_buf());
        }
    }

    // Remove descendants before ancestors so a parent removal never hides a
    // nested stale directory.
    stale.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
    let mut had_failure = false;
    for path in stale {
        // A removal lock is taken before the delete so a watcher event that
        // arrives immediately cannot slip through the gap; it records no
        // fingerprint, so it still matches the files that are now gone. A push
        // must never delete from Studio what it just deleted from the disk.
        if let Some(engine) = sync_engine {
            engine.lock_removal(&path);
            engine.lock_removal(&path.join("meta.yaml"));
            engine.lock_removal(&path.join("init.luau"));
        }
        if let Err(error) = fs::remove_dir_all(&path) {
            warn!("Failed to remove stale disk instance {:?}: {}", path, error);
            had_failure = true;
            continue;
        }
        // Sliding the window after the delete covers the watcher's delivery
        // latency on a busy machine, without relying on the remove itself
        // being instantaneous.
        if let Some(engine) = sync_engine {
            engine.lock_removal(&path);
            engine.lock_removal(&path.join("meta.yaml"));
            engine.lock_removal(&path.join("init.luau"));
        }
        info!(
            "Removed disk instance {:?} that no longer exists in Studio",
            path
        );
    }
    if had_failure {
        return Err(RovueError::Generic(
            "Failed to remove one or more stale disk instances".to_string(),
        ));
    }
    Ok(())
}

/// Resolve the sync policy for a Roblox path, refusing strings that are not
/// Roblox paths at all.
///
/// A payload can carry a filesystem path where a DataModel path is expected — a
/// bare `C:/Users/...`, or a rule target followed by an absolute Windows path.
/// No rule can own something that is not an instance, so answering `None` stops
/// every caller from creating, writing or deleting anything, whichever
/// direction the payload came from.
fn scoped_policy(roblox_path: &str, config: &RovueConfig) -> Option<PolicyMatch> {
    let normalized = normalize_roblox_path(roblox_path);
    if !SyncEngine::is_valid_roblox_path(&normalized) {
        return None;
    }
    Some(config.policy_for_roblox_path(&normalized))
}

/// Write-side counterpart of [`path_is_inside_sync_scope`].
///
/// The rule container itself is a real instance (`game/Workspace/Rovue` maps to
/// the project root), so it counts as in scope here.
///
/// `map_roblox_to_disk` falls back to mirroring any Studio path under the watch
/// directory. That is how a pull of a scoped project once copied the entire
/// place (Terrain, Camera, every map part) into `src/`, which the next push then
/// tried to recreate as services inside the project tree. Only write what a rule
/// actually owns.
pub(crate) fn path_is_in_sync_scope(roblox_path: &str, config: &RovueConfig) -> bool {
    let Some(policy) = scoped_policy(roblox_path, config) else {
        return false;
    };
    if policy.is_ignored() {
        return false;
    }
    // A rule target is in scope, and so is everything under a rule that owns the
    // whole DataModel. Without any rule the project mirrors its watch directory.
    !matches!(policy.scope, Scope::Unowned)
}

fn path_is_inside_sync_scope(roblox_path: &str, config: &RovueConfig) -> bool {
    let Some(policy) = scoped_policy(roblox_path, config) else {
        return false;
    };
    if policy.is_ignored() {
        return false;
    }
    // Equal to the rule container is not itself an instance to delete.
    policy.is_inside_rule()
}

/// May a Studio value be written to disk here?
///
/// `mode: toStudio` and `ownership: disk|vendor` refuse this direction, which is
/// the whole point of writing the policy next to the rule instead of in a doc.
pub(crate) fn allows_studio_to_disk(roblox_path: &str, config: &RovueConfig) -> bool {
    scoped_policy(roblox_path, config).is_some_and(|policy| policy.allows(Direction::StudioToDisk))
}

/// May a disk value be written to Studio here?
///
/// `mode: toDisk` and `ownership: studio` refuse this direction.
pub(crate) fn allows_disk_to_studio(roblox_path: &str, config: &RovueConfig) -> bool {
    scoped_policy(roblox_path, config).is_some_and(|policy| policy.allows(Direction::DiskToStudio))
}

fn tags_differ(disk: Option<&Vec<String>>, studio: Option<&Vec<String>>) -> bool {
    let mut disk_tags = disk.cloned().unwrap_or_default();
    let mut studio_tags = studio.cloned().unwrap_or_default();
    disk_tags.sort();
    disk_tags.dedup();
    studio_tags.sort();
    studio_tags.dedup();
    disk_tags != studio_tags
}

/// Compare attributes that are representable as plain scalars on both sides.
/// Structured attribute values are produced differently by Studio and disk, so
/// comparing them would report false differences on every run.
fn attributes_differ(
    disk: Option<&BTreeMap<String, serde_yaml::Value>>,
    studio: Option<&BTreeMap<String, JsonValue>>,
) -> bool {
    let empty = BTreeMap::new();
    let disk = disk.unwrap_or(&empty);
    let studio_empty = BTreeMap::new();
    let studio = studio.unwrap_or(&studio_empty);
    let mut keys: Vec<&String> = disk.keys().chain(studio.keys()).collect();
    keys.sort();
    keys.dedup();
    for key in keys {
        let disk_value = disk.get(key).and_then(yaml_scalar_string);
        let studio_value = studio.get(key).and_then(json_scalar_string);
        if disk_value != studio_value {
            return true;
        }
    }
    false
}

fn yaml_scalar_string(value: &serde_yaml::Value) -> Option<String> {
    match value {
        serde_yaml::Value::Bool(value) => Some(value.to_string()),
        serde_yaml::Value::Number(value) => Some(value.to_string()),
        serde_yaml::Value::String(value) => Some(value.trim().to_string()),
        _ => None,
    }
}

fn json_scalar_string(value: &JsonValue) -> Option<String> {
    match value {
        JsonValue::Bool(value) => Some(value.to_string()),
        JsonValue::Number(value) => Some(value.to_string()),
        JsonValue::String(value) => Some(value.trim().to_string()),
        _ => None,
    }
}

pub(crate) fn normalize_roblox_path(path_str: &str) -> String {
    let s = path_str.trim().replace(['\\', '.'], "/");
    let clean = s
        .trim_start_matches("game/")
        .trim_start_matches("DataModel/")
        .trim_matches('/')
        .to_string();
    clean
}

pub(crate) fn is_ignored_roblox_path(norm_path: &str) -> bool {
    const IGNORED_PREFIXES: &[&str] = &["Workspace/Camera"];

    for ignored in IGNORED_PREFIXES {
        if norm_path == *ignored || norm_path.starts_with(&format!("{}/", ignored)) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dom::RovueNode;
    use std::path::PathBuf;

    /// Serializes the tests that depend on the process working directory: one
    /// of them changes it, and `cargo test` runs tests in parallel threads of
    /// the same process, so an unguarded neighbour sees `src` resolve into a
    /// temp dir and reports a spurious diff.
    static CWD_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn test_diff_engine_detects_added_in_studio_and_modified() {
        let _cwd = CWD_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let config = RovueConfig::default_project(Some("DiffTest"));
        let mut dom = RovueDom::new();
        dom.nodes.insert(
            PathBuf::from("src/Workspace/ExistingScript"),
            RovueNode {
                name: "ExistingScript".to_string(),
                path: PathBuf::from("src/Workspace/ExistingScript"),
                class_name: "Script".to_string(),
                properties: BTreeMap::new(),
                attributes: None,
                tags: None,
                script_content: Some("print('Hello from Disk')".to_string()),
                children: Vec::new(),
                model_root: None,
            },
        );
        dom.nodes.insert(
            PathBuf::from("src/ReplicatedStorage/DiskOnly"),
            RovueNode {
                name: "DiskOnly".to_string(),
                path: PathBuf::from("src/ReplicatedStorage/DiskOnly"),
                class_name: "Folder".to_string(),
                properties: BTreeMap::new(),
                attributes: None,
                tags: None,
                script_content: None,
                children: Vec::new(),
                model_root: None,
            },
        );

        let studio_snapshot = vec![
            StudioInstanceSnapshot {
                path: "Workspace/ExistingScript".to_string(),
                class_name: "Script".to_string(),
                properties: None,
                attributes: None,
                tags: None,
                script_content: Some("print('Hello from Studio')".to_string()),
            },
            StudioInstanceSnapshot {
                path: "ReplicatedStorage/StudioPart".to_string(),
                class_name: "Part".to_string(),
                properties: None,
                attributes: None,
                tags: None,
                script_content: None,
            },
        ];

        let diffs = DiffEngine::compute_diff(&dom, &studio_snapshot, Path::new("src"), &config);
        assert_eq!(diffs.len(), 3);

        let modified = diffs
            .iter()
            .find(|d| d.path == "Workspace/ExistingScript")
            .unwrap();
        assert_eq!(modified.diff_type, "MODIFIED");
        // The diff list shows the class on its own column and this line as the
        // second row, so the details have to stay short and specific.
        assert_eq!(modified.class_name, "Script");
        assert_eq!(modified.details, "Script source differs");

        let added = diffs
            .iter()
            .find(|d| d.path == "ReplicatedStorage/StudioPart")
            .unwrap();
        assert_eq!(added.diff_type, "ADDED_IN_STUDIO");
        assert_eq!(
            added.details,
            "Only in Studio · pull will create it on disk"
        );

        let disk_only = diffs
            .iter()
            .find(|d| d.path == "ReplicatedStorage/DiskOnly")
            .unwrap();
        assert_eq!(disk_only.diff_type, "ADDED_ON_DISK");
        assert_eq!(disk_only.class_name, "Folder");
        assert_eq!(
            disk_only.details,
            "Only on disk · push will create it in Studio"
        );
    }

    fn atmosphere_snapshot() -> Vec<StudioInstanceSnapshot> {
        vec![StudioInstanceSnapshot {
            path: "Lighting/Atmosphere".to_string(),
            class_name: "Atmosphere".to_string(),
            properties: None,
            attributes: None,
            tags: None,
            script_content: None,
        }]
    }

    #[test]
    fn partial_snapshot_never_prunes_a_rule_target_it_does_not_mention() {
        // A truncated snapshot (dropped chunk, or a place that only loaded part
        // of the project) must not wipe the rest of the project from disk.
        let temp = tempfile::tempdir().unwrap();
        let watch_dir = temp.path().join("src");
        fs::create_dir_all(watch_dir.join("Workspace").join("Baseplate")).unwrap();
        fs::write(
            watch_dir
                .join("Workspace")
                .join("Baseplate")
                .join("meta.yaml"),
            "ClassName: Part\n",
        )
        .unwrap();
        fs::create_dir_all(watch_dir.join("Lighting").join("Atmosphere")).unwrap();
        fs::write(
            watch_dir
                .join("Lighting")
                .join("Atmosphere")
                .join("meta.yaml"),
            "ClassName: Atmosphere\n",
        )
        .unwrap();

        let config = RovueConfig::default_project(Some("Partial"));
        remove_instances_missing_from_snapshot(&atmosphere_snapshot(), &watch_dir, &config, None)
            .unwrap();

        assert!(watch_dir
            .join("Lighting")
            .join("Atmosphere")
            .join("meta.yaml")
            .exists());
        assert!(watch_dir
            .join("Workspace")
            .join("Baseplate")
            .join("meta.yaml")
            .exists());
    }

    #[test]
    fn snapshot_still_prunes_instances_missing_from_a_covered_target() {
        let temp = tempfile::tempdir().unwrap();
        let watch_dir = temp.path().join("src");
        for instance in ["Lighting/Atmosphere", "Lighting/Sky"] {
            fs::create_dir_all(watch_dir.join(instance)).unwrap();
            fs::write(
                watch_dir.join(instance).join("meta.yaml"),
                "ClassName: Instance\n",
            )
            .unwrap();
        }

        let config = RovueConfig::default_project(Some("Covered"));
        remove_instances_missing_from_snapshot(&atmosphere_snapshot(), &watch_dir, &config, None)
            .unwrap();

        assert!(watch_dir.join("Lighting").join("Atmosphere").exists());
        // `Lighting` is covered by the snapshot, so a child Studio no longer has
        // is pruned as before.
        assert!(!watch_dir.join("Lighting").join("Sky").exists());
    }

    #[test]
    fn test_snapshot_application_ignores_instances_outside_sync_rules() {
        let temp = tempfile::tempdir().unwrap();
        let watch_dir = temp.path().join("src");
        fs::create_dir_all(&watch_dir).unwrap();

        // The shape of a project scoped to one subtree of the place.
        let mut config = RovueConfig::default_project(None);
        config.tree = Some(vec![crate::config::TreeRule::mapped(
            "src",
            "game.Workspace.Rovue",
        )]);

        let item = |path: &str, class_name: &str| StudioInstanceSnapshot {
            path: path.to_string(),
            class_name: class_name.to_string(),
            properties: None,
            attributes: None,
            tags: None,
            script_content: None,
        };

        let studio_snapshot = vec![
            item("game/Workspace/Terrain", "Terrain"),
            item("game/Players", "Players"),
            item("game/Lighting", "Lighting"),
            item("game/Workspace/Camera", "Camera"),
        ];

        DiffEngine::apply_studio_snapshot_to_disk(&studio_snapshot, &watch_dir, &config, None)
            .expect("the snapshot should apply");

        // Without the scope guard the permissive mapping drops these next to the
        // project files (`src/Workspace/Terrain`, `src/Players`, ...), which the
        // next push then tries to recreate as services inside the project tree.
        // `map_roblox_to_disk` resolves relative to the process directory, so ask
        // it exactly where an unguarded pull would have written.
        for path in ["game/Workspace/Terrain", "game/Players", "game/Lighting"] {
            let stray = SyncEngine::map_roblox_to_disk(path, &watch_dir, &config);
            assert!(
                !stray.exists(),
                "{path} is outside the sync rules but reached disk at {stray:?}"
            );
        }

        let written: Vec<std::path::PathBuf> = fs::read_dir(&watch_dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .collect();
        assert!(
            written.is_empty(),
            "only paths inside a sync rule may reach disk, found {written:?}"
        );
    }

    #[test]
    fn test_sync_scope_matches_rule_subtrees() {
        let mut scoped = RovueConfig::default_project(None);
        scoped.tree = Some(vec![crate::config::TreeRule::mapped(
            "src",
            "game.Workspace.Rovue",
        )]);
        assert!(path_is_in_sync_scope("game/Workspace/Rovue", &scoped));
        assert!(path_is_in_sync_scope("Workspace.Rovue.UI.Button", &scoped));
        assert!(!path_is_in_sync_scope("Workspace.Terrain", &scoped));
        assert!(!path_is_in_sync_scope("Players", &scoped));

        // The default project owns every service.
        let services = RovueConfig::default_project(None);
        assert!(path_is_in_sync_scope("game/Players", &services));
        assert!(path_is_in_sync_scope(
            "game/StarterPlayer/StarterPlayerScripts",
            &services
        ));

        // A project without rules mirrors the whole watch directory.
        let mut mirror = RovueConfig::default_project(None);
        mirror.tree = Some(Vec::new());
        assert!(path_is_in_sync_scope("game/Anything", &mirror));
    }

    #[test]
    fn test_studio_snapshot_deserialization() {
        let json_pascal = serde_json::json!({
            "path": "Workspace/Part1",
            "ClassName": "Part",
            "Properties": { "Anchored": true },
            "Attributes": {},
            "Tags": ["TagA"],
            "ScriptContent": "return true"
        });

        let parsed: StudioInstanceSnapshot = serde_json::from_value(json_pascal).unwrap();
        assert_eq!(parsed.path, "Workspace/Part1");
        assert_eq!(parsed.class_name, "Part");
        assert_eq!(parsed.tags, Some(vec!["TagA".to_string()]));
        assert_eq!(parsed.script_content, Some("return true".to_string()));
    }

    #[test]
    fn apply_studio_snapshot_reports_failure_when_directory_cannot_be_created() {
        // `map_roblox_to_disk` resolves rule targets relative to the process
        // working directory rather than to `watch_dir`, so an absolute watch_dir
        // cannot by itself make the pull write into a temp location. Restore
        // the original cwd through a Drop guard so a failed assertion cannot
        // leak a changed cwd into other tests.
        struct CwdGuard(std::path::PathBuf);
        impl Drop for CwdGuard {
            fn drop(&mut self) {
                let _ = std::env::set_current_dir(&self.0);
            }
        }

        let temp = tempfile::tempdir().unwrap();
        let original_dir = std::env::current_dir().unwrap();
        // Lock first, then install the guard: drop order is the reverse of
        // declaration, so the cwd is restored *before* the lock is released.
        // The other order left a window where a waiting test acquired the lock
        // while the process still pointed at the temp directory.
        let _cwd = CWD_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let _guard = CwdGuard(original_dir.clone());
        std::env::set_current_dir(temp.path()).unwrap();

        let watch_dir = std::path::PathBuf::from("src");
        fs::create_dir_all(&watch_dir).unwrap();
        let config = RovueConfig::default_project(Some("Block"));
        let blocked_disk_path =
            SyncEngine::map_roblox_to_disk("Workspace/Foo", &watch_dir, &config);
        let blocker = std::path::PathBuf::from(&blocked_disk_path);
        if let Some(parent) = blocker.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&blocker, "block").unwrap();

        let snapshot = &[StudioInstanceSnapshot {
            path: "Workspace/Foo".to_string(),
            class_name: "Part".to_string(),
            properties: None,
            attributes: None,
            tags: None,
            script_content: None,
        }];

        let result = DiffEngine::apply_studio_snapshot_to_disk(snapshot, &watch_dir, &config, None);
        assert!(result.is_err(), "a blocked directory must report failure");
    }
}

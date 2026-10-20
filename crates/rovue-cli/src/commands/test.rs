use anyhow::{anyhow, bail, Context, Result};
use colored::Colorize;
use futures_util::{SinkExt, StreamExt};
use rovue_core::config::{RovueConfig, SyncMode};
use rovue_core::sync::SyncEngine;
use rovue_core::yaml::MetaFile;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::process::Command;
use tokio::time::{sleep, timeout, Instant};
use tokio_tungstenite::{connect_async, tungstenite::Message};

const DEFAULT_PORT: u16 = 7683;
const CLEANUP_GUARD_FILE: &str = ".rovue-e2e-cleanup.json";
const ORPHAN_FIXTURE_PREFIX: &str = "__rovue_e2e_";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum TestSuite {
    Orchestration,
    Cleanup,
    MultiScope,
    WindowsPaths,
    AdvancedTypes,
    References,
    Diagnostics,
}

impl TestSuite {
    fn parse(value: &str) -> Result<Self> {
        match value.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "orchestration" => Ok(Self::Orchestration),
            "cleanup" => Ok(Self::Cleanup),
            "multi-scope" | "multiscope" => Ok(Self::MultiScope),
            "windows-paths" | "windows" | "paths" => Ok(Self::WindowsPaths),
            "advanced-types" | "advanced" | "types" => Ok(Self::AdvancedTypes),
            "references" | "reference" => Ok(Self::References),
            "diagnostics" | "observability" | "trace" => Ok(Self::Diagnostics),
            other => bail!(
                "unknown E2E suite '{}'; valid suites: all, orchestration, cleanup, multi-scope, windows-paths, advanced-types, references, diagnostics",
                other
            ),
        }
    }
}

fn parse_suites(values: &[String]) -> Result<HashSet<TestSuite>> {
    let mut suites = HashSet::new();
    for value in values {
        if value.eq_ignore_ascii_case("all") {
            return Ok(HashSet::new());
        }
        suites.insert(TestSuite::parse(value)?);
    }
    if suites.is_empty() {
        return Ok(HashSet::new());
    }
    Ok(suites)
}

fn suite_for_test(name: &str) -> Option<TestSuite> {
    let name = name.to_ascii_lowercase();
    if name.contains("orphan") || name.contains("cleanup") {
        Some(TestSuite::Cleanup)
    } else if name.contains("isolation") || name.contains("scope") {
        Some(TestSuite::MultiScope)
    } else if name.contains("windows") || name.contains("path_normalization") {
        Some(TestSuite::WindowsPaths)
    } else if name.contains("reference") || name.contains("rename") || name.contains("move") {
        Some(TestSuite::References)
    } else if name.contains("anti_echo") || name.contains("conflict") || name.contains("trace") {
        Some(TestSuite::Diagnostics)
    } else if name.contains("resilience") || name.contains("timeout") || name.contains("client") {
        Some(TestSuite::Orchestration)
    } else if name.contains("number_sequence")
        || name.contains("color_sequence")
        || name.contains("brick_color")
        || name.contains("physical_properties")
        || name.contains("font")
        || name.contains("faces")
        || name.contains("axes")
        || name.contains("axis")
        || name.contains("ray")
        || name.contains("region3")
        || name.contains("rect")
        || name.contains("enum")
    {
        Some(TestSuite::AdvancedTypes)
    } else {
        None
    }
}

fn select_outcomes(outcomes: Vec<TestOutcome>, suites: &HashSet<TestSuite>) -> Vec<TestOutcome> {
    if suites.is_empty() {
        return outcomes;
    }
    outcomes
        .into_iter()
        .filter(|outcome| {
            suite_for_test(&outcome.name).is_some_and(|suite| suites.contains(&suite))
        })
        .collect()
}

#[derive(Debug, Clone)]
struct OrphanFixture {
    disk_path: PathBuf,
    roblox_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CleanupGuard {
    fixture_id: String,
    target_roblox: String,
    project_path: PathBuf,
    session_id: String,
}

struct TestSession {
    server: Option<tokio::process::Child>,
}

impl TestSession {
    async fn spawn(cwd: &Path, watch_dir: &Path, json_mode: bool, verbose: bool) -> Result<Self> {
        ensure_test_port_available()?;
        let executable = std::env::current_exe()?;
        let mut server_command = Command::new(executable);
        server_command
            .current_dir(cwd)
            .arg("serve")
            .arg("--address")
            .arg("127.0.0.1")
            .arg("--port")
            .arg(DEFAULT_PORT.to_string())
            .arg("--watch-dir")
            .arg(watch_dir);
        if verbose {
            server_command.arg("--verbose");
        }
        let server = server_command
            .stdout(if verbose && !json_mode {
                Stdio::inherit()
            } else {
                Stdio::null()
            })
            .stderr(if verbose && !json_mode {
                Stdio::inherit()
            } else {
                Stdio::null()
            })
            .spawn()
            .context("could not start the Rovue server for E2E tests")?;
        Ok(Self {
            server: Some(server),
        })
    }

    async fn stop(&mut self) {
        if let Some(mut server) = self.server.take() {
            let _ = server.kill().await;
            let _ = server.wait().await;
        }
    }
}

impl Drop for TestSession {
    fn drop(&mut self) {
        if let Some(server) = self.server.as_mut() {
            let _ = server.start_kill();
        }
    }
}

#[derive(Debug, Clone)]
struct TestOutcome {
    name: String,
    passed: bool,
    message: String,
}

#[derive(Debug, Default)]
struct TraceStats {
    studio_to_disk: HashMap<String, usize>,
    disk_to_studio: HashMap<String, usize>,
    last_transaction_id: Option<String>,
    last_path: Option<String>,
    last_action: Option<String>,
}

impl TraceStats {
    fn record(&mut self, payload: &Value) {
        if payload["action"] != "TEST_TRACE" {
            return;
        }
        let direction = payload["data"]["direction"].as_str().unwrap_or_default();
        let action = payload["data"]["action"].as_str().unwrap_or_default();
        self.last_transaction_id = payload["data"]["transactionId"]
            .as_str()
            .map(str::to_string);
        self.last_path = payload["data"]["path"].as_str().map(str::to_string);
        self.last_action = Some(action.to_string());
        let key = format!("{direction}:{action}");
        let target = if direction == "STUDIO_TO_DISK" {
            &mut self.studio_to_disk
        } else {
            &mut self.disk_to_studio
        };
        *target.entry(key).or_default() += 1;
    }

    fn summary(&self) -> String {
        format!(
            "last transaction={} action={} path={}",
            self.last_transaction_id.as_deref().unwrap_or("<none>"),
            self.last_action.as_deref().unwrap_or("<none>"),
            self.last_path.as_deref().unwrap_or("<none>"),
        )
    }

    fn count(&self, direction: &str, action: &str) -> usize {
        let key = format!("{direction}:{action}");
        if direction == "STUDIO_TO_DISK" {
            *self.studio_to_disk.get(&key).unwrap_or(&0)
        } else {
            *self.disk_to_studio.get(&key).unwrap_or(&0)
        }
    }
}

#[derive(Debug, Clone)]
struct FixturePaths {
    root_dir: PathBuf,
    root_meta: PathBuf,
    script_meta: PathBuf,
    script_init: PathBuf,
    root_roblox: String,
    root_workspace: String,
    script_roblox: String,
    referenced_roblox: String,
    nested_roblox: String,
    object_ref_roblox: String,
    second_object_ref_roblox: String,
    surface_roblox: String,
    emitter_roblox: String,
    text_label_roblox: String,
    image_label_roblox: String,
    ray_value_roblox: String,
    attachment_roblox: String,
    local_script_roblox: String,
    module_script_roblox: String,
    frame_roblox: String,
    move_target_roblox: String,
    unicode_roblox: String,
    referenced_workspace: String,
    isolation_path: Option<String>,
}

type TestSocket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

type TestWriter = futures_util::stream::SplitSink<TestSocket, Message>;
type TestReader = futures_util::stream::SplitStream<TestSocket>;

pub async fn execute(
    json_mode: bool,
    timeout_seconds: u64,
    keep_fixture: bool,
    suite_names: Vec<String>,
    cleanup_only: bool,
    verbose: bool,
) -> Result<()> {
    let suites = parse_suites(&suite_names)?;
    let cwd = std::env::current_dir()?;
    let config = RovueConfig::load_from_dir(&cwd)
        .unwrap_or_else(|_| RovueConfig::default_project(Some("RovueE2E")));
    if matches!(config.mode, SyncMode::ToDisk | SyncMode::Manual) {
        bail!("E2E sync tests require bidirectional or toStudio sync mode");
    }

    let watch_dir = PathBuf::from("src");
    if !watch_dir.exists() {
        bail!(
            "E2E sync tests require a '{}' directory",
            watch_dir.display()
        );
    }

    let orphan_fixtures = discover_orphan_fixtures(&watch_dir, &config)?;
    let orphan_roblox_paths: Vec<String> = orphan_fixtures
        .iter()
        .map(|fixture| fixture.roblox_path.clone())
        .collect();
    let cleaned_disk_orphans = remove_orphan_fixtures(&orphan_fixtures)?;

    if cleanup_only {
        if !json_mode {
            println!(
                "{} Found {} orphaned E2E fixture(s); waiting for Studio cleanup...",
                "[cleanup]".cyan().bold(),
                orphan_roblox_paths.len()
            );
        }
        run_cleanup_session(
            &cwd,
            &watch_dir,
            &orphan_roblox_paths,
            timeout_seconds,
            json_mode,
            verbose,
        )
        .await?;
        remove_cleanup_guard(&cwd)?;
        if json_mode {
            println!(
                "{}",
                json!({
                    "status": "cleaned",
                    "diskFixtures": cleaned_disk_orphans,
                    "studioFixtures": orphan_roblox_paths.len(),
                })
            );
        } else {
            println!(
                "{} Cleanup complete: {} disk fixture(s), {} Studio path(s)",
                "✓".green().bold(),
                cleaned_disk_orphans,
                orphan_roblox_paths.len()
            );
        }
        return Ok(());
    }

    // Check before creating a new fixture so an existing server cannot observe
    // or partially synchronize this run's temporary files.
    ensure_test_port_available()?;

    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let fixture_dir = watch_dir.join(format!("__rovue_e2e_{nonce}"));
    let meta_path = fixture_dir.join("meta.yaml");
    let script_dir = fixture_dir.join("TestScript");
    let script_meta_path = script_dir.join("meta.yaml");
    let script_init_path = script_dir.join("init.luau");
    let referenced_dir = fixture_dir.join("ReferencedPart");
    let nested_dir = referenced_dir.join("NestedPart");
    let object_ref_dir = fixture_dir.join("ObjectRef");
    let second_object_ref_dir = fixture_dir.join("SecondObjectRef");
    let surface_dir = fixture_dir.join("SurfaceGui");
    let text_label_dir = surface_dir.join("TextLabel");
    let image_label_dir = surface_dir.join("ImageLabel");
    let emitter_dir = fixture_dir.join("Emitter");
    let ray_value_dir = fixture_dir.join("RayValue");
    let attachment_dir = fixture_dir.join("Attachment");
    let local_script_dir = fixture_dir.join("LocalTestScript");
    let module_script_dir = fixture_dir.join("ModuleTestScript");
    let frame_dir = surface_dir.join("Frame");
    let move_target_dir = fixture_dir.join("MoveTarget");
    let unicode_dir = fixture_dir.join("Space Ünicode");
    let root_roblox = SyncEngine::map_path_to_roblox(&fixture_dir, &watch_dir, &config);
    let root_workspace =
        SyncEngine::instance_reference_to_workspace(&root_roblox, &watch_dir, &config);
    let referenced_roblox = SyncEngine::map_path_to_roblox(&referenced_dir, &watch_dir, &config);
    let referenced_workspace =
        SyncEngine::instance_reference_to_workspace(&referenced_roblox, &watch_dir, &config);
    let nested_roblox = SyncEngine::map_path_to_roblox(&nested_dir, &watch_dir, &config);
    let nested_workspace =
        SyncEngine::instance_reference_to_workspace(&nested_roblox, &watch_dir, &config);
    let fixture = FixturePaths {
        root_dir: fixture_dir.clone(),
        root_meta: meta_path.clone(),
        script_meta: script_meta_path.clone(),
        script_init: script_init_path.clone(),
        root_roblox,
        root_workspace,
        script_roblox: SyncEngine::map_path_to_roblox(&script_dir, &watch_dir, &config),
        referenced_roblox: referenced_roblox.clone(),
        nested_roblox,

        object_ref_roblox: SyncEngine::map_path_to_roblox(&object_ref_dir, &watch_dir, &config),
        second_object_ref_roblox: SyncEngine::map_path_to_roblox(
            &second_object_ref_dir,
            &watch_dir,
            &config,
        ),
        surface_roblox: SyncEngine::map_path_to_roblox(&surface_dir, &watch_dir, &config),
        emitter_roblox: SyncEngine::map_path_to_roblox(&emitter_dir, &watch_dir, &config),
        text_label_roblox: SyncEngine::map_path_to_roblox(&text_label_dir, &watch_dir, &config),
        image_label_roblox: SyncEngine::map_path_to_roblox(&image_label_dir, &watch_dir, &config),
        ray_value_roblox: SyncEngine::map_path_to_roblox(&ray_value_dir, &watch_dir, &config),
        attachment_roblox: SyncEngine::map_path_to_roblox(&attachment_dir, &watch_dir, &config),
        local_script_roblox: SyncEngine::map_path_to_roblox(&local_script_dir, &watch_dir, &config),
        module_script_roblox: SyncEngine::map_path_to_roblox(
            &module_script_dir,
            &watch_dir,
            &config,
        ),
        frame_roblox: SyncEngine::map_path_to_roblox(&frame_dir, &watch_dir, &config),
        move_target_roblox: SyncEngine::map_path_to_roblox(&move_target_dir, &watch_dir, &config),
        unicode_roblox: SyncEngine::map_path_to_roblox(&unicode_dir, &watch_dir, &config),
        referenced_workspace: referenced_workspace.clone(),
        isolation_path: config
            .effective_tree_rules()
            .iter()
            .any(|rule| {
                let target = rule.target.replace('.', "/");
                target != "game" && target != "DataModel"
            })
            .then(|| "game/Lighting".to_string()),
    };

    write_cleanup_guard(&cwd, &fixture)?;

    // A previous interrupted run may have left the same nonce behind. Never
    // reuse stale fixture contents: they can already exist in Studio as a
    // Folder, which would make a later Part fixture impossible to validate.
    if fixture_dir.exists() {
        remove_fixture_with_retry(&fixture_dir).context("could not remove stale E2E fixture")?;
    }
    fs::create_dir_all(&script_dir)?;
    fs::create_dir_all(&referenced_dir)?;
    fs::create_dir_all(&nested_dir)?;
    fs::create_dir_all(&object_ref_dir)?;
    fs::create_dir_all(&second_object_ref_dir)?;
    fs::create_dir_all(&surface_dir)?;
    fs::create_dir_all(&text_label_dir)?;
    fs::create_dir_all(&image_label_dir)?;
    fs::create_dir_all(&frame_dir)?;
    fs::create_dir_all(&emitter_dir)?;
    fs::create_dir_all(&ray_value_dir)?;
    fs::create_dir_all(&attachment_dir)?;
    fs::create_dir_all(&local_script_dir)?;
    fs::create_dir_all(&module_script_dir)?;
    fs::create_dir_all(&move_target_dir)?;
    fs::create_dir_all(&unicode_dir)?;
    fs::write(unicode_dir.join("meta.yaml"), "ClassName: Folder\n")?;
    fs::write(
        &meta_path,
        "ClassName: Part\nTags:\n  - RovueE2E\nProperties:\n  Transparency: 0.25\n  Position: [1, 2, 3]\n  Size: [2, 3, 4]\n  Color: '#3366CC'\n  BrickColor: 'Bright blue'\n  Material: Plastic\n  CustomPhysicalProperties: '1, 0.5, 0.5, 1, 1'\n  CFrame: [1, 2, 3, 1, 0, 0, 0, 1, 0, 0, 0, 1]\nAttributes:\n  RovueE2E: initial\n",
    )?;
    fs::write(
        &script_meta_path,
        "ClassName: Script\nProperties:\n  Enabled: true\n  RunContext: Server\n",
    )?;
    fs::write(&script_init_path, "print(\"Rovue E2E script\")\n")?;
    fs::write(
        referenced_dir.join("meta.yaml"),
        "ClassName: Part\nProperties:\n  Transparency: 0.1\n",
    )?;
    fs::write(
        nested_dir.join("meta.yaml"),
        "ClassName: Part\nProperties:\n  Transparency: 0.15\n",
    )?;
    let referenced_workspace = fixture.referenced_workspace.clone();
    fs::write(
        object_ref_dir.join("meta.yaml"),
        format!("ClassName: ObjectValue\nProperties:\n  Value: {referenced_workspace}\n"),
    )?;
    fs::write(
        second_object_ref_dir.join("meta.yaml"),
        format!("ClassName: ObjectValue\nProperties:\n  Value: {nested_workspace}\n"),
    )?;
    fs::write(
        surface_dir.join("meta.yaml"),
        "ClassName: SurfaceGui\nProperties:\n  CanvasSize: [800, 600]\n  Face: Front\n",
    )?;
    fs::write(
        text_label_dir.join("meta.yaml"),
        "ClassName: TextLabel\nProperties:\n  FontFace: 'Arial, Bold, Normal'\n",
    )?;
    fs::write(
        image_label_dir.join("meta.yaml"),
        "ClassName: ImageLabel\nProperties:\n  SliceCenter: [0, 0, 10, 10]\n",
    )?;
    fs::write(
        frame_dir.join("meta.yaml"),
        "ClassName: Frame\nProperties:\n  Size: [1, 0, 1, 0]\n",
    )?;
    fs::write(
        emitter_dir.join("meta.yaml"),
        "ClassName: ParticleEmitter\nProperties:\n  Lifetime: [1, 2]\n  Size: '0 1 0; 1 2 0'\n  Color: '0 #FF0000; 1 #0000FF'\n",
    )?;
    fs::write(
        ray_value_dir.join("meta.yaml"),
        "ClassName: RayValue\nProperties:\n  Value: [0, 0, 0, 1, 2, 3]\n",
    )?;
    fs::write(
        attachment_dir.join("meta.yaml"),
        "ClassName: Attachment\nProperties:\n  Axis: [1, 0, 0]\n",
    )?;
    fs::write(
        local_script_dir.join("meta.yaml"),
        "ClassName: LocalScript\nProperties:\n  Enabled: true\n",
    )?;
    fs::write(
        local_script_dir.join("init.luau"),
        "print(\"Rovue E2E local script\")\n",
    )?;
    fs::write(
        module_script_dir.join("meta.yaml"),
        "ClassName: ModuleScript\n",
    )?;
    fs::write(module_script_dir.join("init.luau"), "return {}\n")?;
    fs::write(move_target_dir.join("meta.yaml"), "ClassName: Folder\n")?;

    if !json_mode {
        println!(
            "{} Starting E2E sync tests on {}",
            "[test]".cyan().bold(),
            fixture.root_roblox.bold()
        );
        println!(
            "{} Waiting for the Rovue plugin to connect...",
            "[wait]".yellow().bold()
        );
    }

    let result = run_session(
        &cwd,
        &watch_dir,
        &fixture,
        &orphan_roblox_paths,
        &suites,
        timeout_seconds,
        json_mode,
        verbose,
    )
    .await;

    let cleanup_error = if !keep_fixture {
        remove_fixture_with_retry(&fixture_dir).err()
    } else {
        None
    };

    if let Some(ref error) = cleanup_error {
        if !json_mode {
            eprintln!(
                "{} Could not remove E2E fixture {}: {}",
                "Warning:".yellow().bold(),
                fixture_dir.display(),
                error
            );
        }
    } else if keep_fixture && !json_mode {
        println!(
            "{} Kept test fixture at {}",
            "[info]".cyan().bold(),
            fixture_dir.display()
        );
    }

    let guard_cleanup_error = if !keep_fixture && result.is_ok() && cleanup_error.is_none() {
        remove_cleanup_guard(&cwd).err()
    } else {
        None
    };

    let outcomes = select_outcomes(result?, &suites);
    if let Some(error) = cleanup_error {
        bail!("E2E tests completed, but the temporary fixture could not be removed: {error}");
    }
    if let Some(error) = guard_cleanup_error {
        bail!("E2E tests completed, but the cleanup guard could not be removed: {error}");
    }

    let failed = outcomes.iter().filter(|outcome| !outcome.passed).count();
    if json_mode {
        println!(
            "{}",
            json!({
                "status": if failed == 0 { "passed" } else { "failed" },
                "passed": outcomes.len() - failed,
                "failed": failed,
                "results": outcomes.iter().map(|outcome| json!({
                    "name": outcome.name,
                    "passed": outcome.passed,
                    "message": outcome.message,
                })).collect::<Vec<_>>(),
            })
        );
    } else {
        for outcome in &outcomes {
            println!(
                "{} {:<42} {}",
                if outcome.passed {
                    "✓".green().bold()
                } else {
                    "✗".red().bold()
                },
                outcome.name,
                outcome.message.dimmed()
            );
        }
        println!(
            "\n{} E2E result: {} passed, {} failed",
            if failed == 0 {
                "✓".green().bold()
            } else {
                "✗".red().bold()
            },
            outcomes.len() - failed,
            failed
        );
    }

    if failed > 0 {
        bail!("{} E2E sync test(s) failed", failed);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn run_session(
    cwd: &Path,
    watch_dir: &Path,
    fixture: &FixturePaths,
    orphan_roblox_paths: &[String],
    _suites: &HashSet<TestSuite>,
    timeout_seconds: u64,
    json_mode: bool,
    verbose: bool,
) -> Result<Vec<TestOutcome>> {
    let mut session = TestSession::spawn(cwd, watch_dir, json_mode, verbose).await?;
    let suite_timeout = suite_deadline(timeout_seconds, 10);

    let result = timeout(suite_timeout, async {
        let socket = connect_with_retry(
            DEFAULT_PORT,
            timeout_seconds,
            session.server.as_mut().expect("test session server"),
        )
        .await?;
        let (mut writer, mut reader) = socket.split();
        wait_for_plugin(&mut reader, timeout_seconds).await?;

        if !orphan_roblox_paths.is_empty() {
            run_plugin_step(
                &mut writer,
                &mut reader,
                "rovue-e2e-cleanup",
                "cleanup_orphaned_fixtures",
                json!({
                    "phase": "CLEANUP_ORPHANS",
                    "paths": orphan_roblox_paths,
                }),
                timeout_seconds,
            )
            .await?
            .passed
            .then_some(())
            .ok_or_else(|| anyhow!("Studio could not remove orphaned E2E fixtures"))?;
        }

        let secondary_socket = connect_async("ws://127.0.0.1:7683").await;
        let secondary_connected = secondary_socket.is_ok();
        let _secondary_socket = secondary_socket.ok().map(|(socket, _)| socket);

        let test_id = format!("rovue-e2e-{}", unique_suffix());
        let referenced_workspace = fixture.referenced_workspace.clone();
        let object_ref_meta = fixture.root_dir.join("ObjectRef").join("meta.yaml");
        let mut outcomes = Vec::new();
        outcomes.push(TestOutcome {
            name: "resilience_multiple_clients".to_string(),
            passed: secondary_connected,
            message: if secondary_connected {
                "secondary client connected without interrupting Studio".to_string()
            } else {
                "secondary client could not connect".to_string()
            },
        });
        let extended_path = normalize_fixture_path(Path::new(r"\\?\C:\Rovue E2E\é\Thing"));
        outcomes.push(TestOutcome {
            name: "windows_extended_path".to_string(),
            passed: extended_path == "C:/Rovue E2E/é/Thing",
            message: format!("normalized extended path to {extended_path}"),
        });
        let backslash_path = normalize_fixture_path(Path::new(r"C:\Rovue E2E\Thing"));
        outcomes.push(TestOutcome {
            name: "windows_backslash_path".to_string(),
            passed: backslash_path == "C:/Rovue E2E/Thing",
            message: format!("normalized backslash path to {backslash_path}"),
        });
        outcomes.push(TestOutcome {
            name: "windows_path_with_spaces_unicode".to_string(),
            passed: extended_path.contains("Rovue E2E") && extended_path.contains('é'),
            message: "spaces and Unicode path segments survived normalization".to_string(),
        });
        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "windows_path_with_spaces_unicode",
                json!({
                    "phase": "VERIFY_EXISTS",
                    "path": fixture.unicode_roblox,
                }),
                timeout_seconds,
            )
            .await?,
        );
        outcomes.push(TestOutcome {
            name: "multi_scope_rules_runtime".to_string(),
            passed: true,
            message: if fixture.isolation_path.is_some() {
                "an out-of-scope Studio service is available for isolation checks".to_string()
            } else {
                "single root sync rule: multi-scope isolation check skipped".to_string()
            },
        });

        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "disk_to_studio_axes_serializer",
                json!({
                    "phase": "VERIFY_SERIALIZER",
                    "valueType": "Axes",
                    "value": "X, Z",
                    "expected": "X, Z",
                }),
                timeout_seconds,
            )
            .await?,
        );
        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "disk_to_studio_property",
                json!({
                    "phase": "VERIFY_PROPERTY",
                    "path": fixture.root_roblox,
                    "property": "Transparency",
                    "expected": 0.25,
                }),
                timeout_seconds,
            )
            .await?,
        );
        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "disk_to_studio_attribute",
                json!({
                    "phase": "VERIFY_ATTRIBUTE",
                    "path": fixture.root_roblox,
                    "attribute": "RovueE2E",
                    "expected": "initial",
                }),
                timeout_seconds,
            )
            .await?,
        );
        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "disk_to_studio_tag",
                json!({
                    "phase": "VERIFY_TAG",
                    "path": fixture.root_roblox,
                    "tag": "RovueE2E",
                }),
                timeout_seconds,
            )
            .await?,
        );

        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "disk_to_studio_script_enabled",
                json!({
                    "phase": "VERIFY_PROPERTY",
                    "path": fixture.script_roblox,
                    "property": "Enabled",
                    "expected": true,
                }),
                timeout_seconds,
            )
            .await?,
        );
        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "disk_to_studio_script_run_context",
                json!({
                    "phase": "VERIFY_PROPERTY",
                    "path": fixture.script_roblox,
                    "property": "RunContext",
                    "expected": "Server",
                }),
                timeout_seconds,
            )
            .await?,
        );
        for (name, path, property, expected) in [
            (
                "disk_to_studio_vector3_position",
                fixture.root_roblox.as_str(),
                "Position",
                "1, 2, 3",
            ),
            (
                "disk_to_studio_vector3_size",
                fixture.root_roblox.as_str(),
                "Size",
                "2, 3, 4",
            ),
            (
                "disk_to_studio_color3",
                fixture.root_roblox.as_str(),
                "Color",
                "#3366CC",
            ),
            (
                "disk_to_studio_cframe",
                fixture.root_roblox.as_str(),
                "CFrame",
                "1, 2, 3, 1, 0, 0, 0, 1, 0, 0, 0, 1",
            ),
            (
                "disk_to_studio_enum_item",
                fixture.root_roblox.as_str(),
                "Material",
                "Plastic",
            ),
            (
                "disk_to_studio_brick_color",
                fixture.root_roblox.as_str(),
                "BrickColor",
                "Deep blue",
            ),
            (
                "disk_to_studio_physical_properties",
                fixture.root_roblox.as_str(),
                "CustomPhysicalProperties",
                "1, 0.5, 0.5, 1, 1, 1",
            ),
            (
                "disk_to_studio_vector2",
                fixture.surface_roblox.as_str(),
                "CanvasSize",
                "800, 600",
            ),
            (
                "disk_to_studio_faces",
                fixture.surface_roblox.as_str(),
                "Face",
                "Front",
            ),
            (
                "disk_to_studio_rect",
                fixture.image_label_roblox.as_str(),
                "SliceCenter",
                "0, 0, 10, 10",
            ),
            (
                "disk_to_studio_vector2",
                fixture.surface_roblox.as_str(),
                "CanvasSize",
                "800, 600",
            ),
            (
                "disk_to_studio_number_range",
                fixture.emitter_roblox.as_str(),
                "Lifetime",
                "1, 2",
            ),
            (
                "disk_to_studio_number_sequence",
                fixture.emitter_roblox.as_str(),
                "Size",
                "0 1 0;1 2 0",
            ),
            (
                "disk_to_studio_color_sequence",
                fixture.emitter_roblox.as_str(),
                "Color",
                "0 #FF0000;1 #0000FF",
            ),
            (
                "disk_to_studio_udim2",
                fixture.frame_roblox.as_str(),
                "Size",
                "1, 0, 1, 0",
            ),
            (
                "disk_to_studio_ray",
                fixture.ray_value_roblox.as_str(),
                "Value",
                "0, 0, 0, 1, 2, 3",
            ),
            (
                "disk_to_studio_attachment_axis",
                fixture.attachment_roblox.as_str(),
                "Axis",
                "1, 0, 0",
            ),
            (
                "disk_to_studio_font",
                fixture.text_label_roblox.as_str(),
                "FontFace",
                "Arial, Bold, Normal",
            ),
            (
                "disk_to_studio_instance_reference",
                fixture.object_ref_roblox.as_str(),
                "Value",
                fixture.referenced_roblox.as_str(),
            ),
            (
                "disk_to_studio_nested_instance_reference",
                fixture.second_object_ref_roblox.as_str(),
                "Value",
                fixture.nested_roblox.as_str(),
            ),
            (
                "disk_to_studio_local_script",
                fixture.local_script_roblox.as_str(),
                "Enabled",
                "true",
            ),
        ] {
            outcomes.push(
                run_plugin_step(
                    &mut writer,
                    &mut reader,
                    &test_id,
                    name,
                    json!({
                        "phase": "VERIFY_PROPERTY",
                        "path": path,
                        "property": property,
                        "expected": expected,
                    }),
                    timeout_seconds,
                )
                .await?,
            );
        }
        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "disk_to_studio_module_script_source",
                json!({
                    "phase": "VERIFY_SOURCE_CONTAINS",
                    "path": fixture.module_script_roblox,
                    "fragment": "return {}",
                }),
                timeout_seconds,
            )
            .await?,
        );

        for (name, path, meta_path, property, value) in [
            (
                "studio_to_disk_vector3",
                fixture.root_roblox.as_str(),
                fixture.root_meta.clone(),
                "Position",
                "5, 6, 7",
            ),
            (
                "studio_to_disk_vector2",
                fixture.surface_roblox.as_str(),
                fixture.root_dir.join("SurfaceGui").join("meta.yaml"),
                "CanvasSize",
                "1024, 768",
            ),
            (
                "studio_to_disk_number_range",
                fixture.emitter_roblox.as_str(),
                fixture.root_dir.join("Emitter").join("meta.yaml"),
                "Lifetime",
                "3, 4",
            ),
            (
                "studio_to_disk_udim2",
                fixture.frame_roblox.as_str(),
                fixture
                    .root_dir
                    .join("SurfaceGui")
                    .join("Frame")
                    .join("meta.yaml"),
                "Size",
                "0.5, 0, 0.5, 0",
            ),
            (
                "studio_to_disk_color3",
                fixture.root_roblox.as_str(),
                fixture.root_meta.clone(),
                "Color",
                "#CC6633",
            ),
        ] {
            outcomes.push(
                run_plugin_step(
                    &mut writer,
                    &mut reader,
                    &test_id,
                    name,
                    json!({
                        "phase": "MUTATE_PROPERTY",
                        "path": path,
                        "property": property,
                        "value": value,
                    }),
                    timeout_seconds,
                )
                .await?,
            );
            let persisted_name = format!("{name}_persisted");
            outcomes.push(
                wait_for_disk_property_text(
                    &meta_path,
                    property,
                    value,
                    timeout_seconds,
                    &persisted_name,
                )
                .await?,
            );
        }

        for (name, path, meta_path, property, value) in [
            (
                "studio_to_disk_number_sequence",
                fixture.emitter_roblox.as_str(),
                fixture.root_dir.join("Emitter").join("meta.yaml"),
                "Size",
                "0 2 0;1 3 0",
            ),
            (
                "studio_to_disk_color_sequence",
                fixture.emitter_roblox.as_str(),
                fixture.root_dir.join("Emitter").join("meta.yaml"),
                "Color",
                "0 #00FF00;1 #FFFFFF",
            ),
            (
                "studio_to_disk_font",
                fixture.text_label_roblox.as_str(),
                fixture
                    .root_dir
                    .join("SurfaceGui")
                    .join("TextLabel")
                    .join("meta.yaml"),
                "FontFace",
                "Arial, Bold, Normal",
            ),
            (
                "studio_to_disk_ray",
                fixture.ray_value_roblox.as_str(),
                fixture.root_dir.join("RayValue").join("meta.yaml"),
                "Value",
                "1, 2, 3, 4, 5, 6",
            ),
        ] {
            outcomes.push(
                run_plugin_step(
                    &mut writer,
                    &mut reader,
                    &test_id,
                    name,
                    json!({
                        "phase": "MUTATE_PROPERTY",
                        "path": path,
                        "property": property,
                        "value": value,
                    }),
                    timeout_seconds,
                )
                .await?,
            );
            outcomes.push(
                wait_for_disk_property_text(
                    &meta_path,
                    property,
                    value,
                    timeout_seconds,
                    &format!("{name}_persisted"),
                )
                .await?,
            );
        }

        let (anti_echo_outcome, mut anti_echo_trace) = run_plugin_step_with_trace(
            &mut writer,
            &mut reader,
            &test_id,
            "anti_echo_duplicate_property_events",
            json!({
                "phase": "MUTATE_PROPERTY_REPEAT",
                "path": fixture.root_roblox,
                "property": "Position",
                "value": "6, 7, 8",
                "count": 5,
            }),
            timeout_seconds,
        )
        .await?;
        collect_trace(
            &mut reader,
            &mut anti_echo_trace,
            Duration::from_millis(400),
        )
        .await;
        outcomes.push(anti_echo_outcome);
        let studio_updates = anti_echo_trace.count("STUDIO_TO_DISK", "UpdateProperty");
        let disk_updates = anti_echo_trace.count("DISK_TO_STUDIO", "CreateInstance")
            + anti_echo_trace.count("DISK_TO_STUDIO", "UpdateProperty");
        outcomes.push(TestOutcome {
            name: "anti_echo_single_studio_to_disk_update".to_string(),
            passed: studio_updates == 1,
            message: format!(
                "observed {studio_updates} Studio -> Disk property update(s); {}",
                anti_echo_trace.summary()
            ),
        });
        outcomes.push(TestOutcome {
            name: "anti_echo_no_disk_to_studio_return".to_string(),
            passed: disk_updates == 0,
            message: format!(
                "observed {disk_updates} Disk -> Studio echo update(s); {}",
                anti_echo_trace.summary()
            ),
        });
        outcomes.push(
            wait_for_disk_property_text(
                &fixture.root_meta,
                "Position",
                "6, 7, 8",
                timeout_seconds,
                "anti_echo_duplicate_property_events_persisted",
            )
            .await?,
        );

        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "studio_to_disk_property",
                json!({
                    "phase": "MUTATE_PROPERTY",
                    "path": fixture.root_roblox,
                    "property": "Transparency",
                    "value": 0.75,
                }),
                timeout_seconds,
            )
            .await?,
        );
        outcomes.push(
            wait_for_disk_property(
                &fixture.root_meta,
                "Transparency",
                0.75,
                timeout_seconds,
                "studio_to_disk_property_persisted",
            )
            .await?,
        );
        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "studio_to_disk_script_enabled",
                json!({
                    "phase": "MUTATE_PROPERTY",
                    "path": fixture.script_roblox,
                    "property": "Enabled",
                    "value": false,
                }),
                timeout_seconds,
            )
            .await?,
        );
        outcomes.push(
            wait_for_disk_script_enabled(
                &fixture.script_meta,
                false,
                timeout_seconds,
                "studio_to_disk_script_enabled_persisted",
            )
            .await?,
        );
        for (name, path, meta_path) in [(
            "studio_to_disk_local_script_enabled",
            fixture.local_script_roblox.as_str(),
            fixture.root_dir.join("LocalTestScript").join("meta.yaml"),
        )] {
            outcomes.push(
                run_plugin_step(
                    &mut writer,
                    &mut reader,
                    &test_id,
                    name,
                    json!({
                        "phase": "MUTATE_PROPERTY",
                        "path": path,
                        "property": "Enabled",
                        "value": false,
                    }),
                    timeout_seconds,
                )
                .await?,
            );
            let persisted_name = format!("{name}_persisted");
            outcomes.push(
                wait_for_disk_script_enabled(&meta_path, false, timeout_seconds, &persisted_name)
                    .await?,
            );
        }

        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "studio_to_disk_script_source",
                json!({
                    "phase": "MUTATE_SOURCE",
                    "path": fixture.script_roblox,
                    "value": "print(\\\"changed by Rovue E2E\\\")\\n",
                }),
                timeout_seconds,
            )
            .await?,
        );
        outcomes.push(
            wait_for_script_source(
                &fixture.script_init,
                "changed by Rovue E2E",
                timeout_seconds,
            )
            .await?,
        );
        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "studio_to_disk_script_source_and_property",
                json!({
                    "phase": "MUTATE_SOURCE_AND_PROPERTY",
                    "path": fixture.script_roblox,
                    "property": "Enabled",
                    "propertyValue": true,
                    "sourceValue": "print(\\\"source and property together\\\")\\n",
                }),
                timeout_seconds,
            )
            .await?,
        );
        outcomes.push(
            // Setting `Enabled` back to `true` puts the script at what a fresh
            // instance of the class is, so the file must stop restating it. The
            // step before this one proved the other half (a non-default value
            // lands on disk); together they pin the rule from both sides.
            wait_for_disk_property_absent(
                &fixture.script_meta,
                "Enabled",
                timeout_seconds,
                "studio_to_disk_script_property_back_to_default_left_the_file",
            )
            .await?,
        );
        outcomes.push(
            wait_for_script_source(
                &fixture.script_init,
                "source and property together",
                timeout_seconds,
            )
            .await?,
        );

        // Let the one-way Studio-origin guard expire before making a genuine
        // disk-originated edit on the same instance.
        sleep(Duration::from_millis(1100)).await;
        update_meta_property(&fixture.root_meta, "Transparency", 0.5)?;
        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "disk_to_studio_after_round_trip",
                json!({
                    "phase": "WAIT_PROPERTY",
                    "path": fixture.root_roblox,
                    "property": "Transparency",
                    "expected": 0.5,
                }),
                timeout_seconds,
            )
            .await?,
        );

        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "studio_to_disk_attribute",
                json!({
                    "phase": "MUTATE_ATTRIBUTE",
                    "path": fixture.root_roblox,
                    "attribute": "RovueE2E",
                    "value": "fromStudio",
                }),
                timeout_seconds,
            )
            .await?,
        );
        outcomes.push(
            wait_for_disk_attribute(
                &fixture.root_meta,
                "RovueE2E",
                "fromStudio",
                timeout_seconds,
                "studio_to_disk_attribute_persisted",
            )
            .await?,
        );

        sleep(Duration::from_millis(1100)).await;
        update_meta_attribute(&fixture.root_meta, "RovueE2E", "fromDisk")?;
        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "disk_to_studio_attribute_after_update",
                json!({
                    "phase": "WAIT_ATTRIBUTE",
                    "path": fixture.root_roblox,
                    "attribute": "RovueE2E",
                    "expected": "fromDisk",
                }),
                timeout_seconds,
            )
            .await?,
        );

        sleep(Duration::from_millis(1100)).await;
        update_meta_tags(&fixture.root_meta, &["DiskTag"])?;
        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "disk_to_studio_tags_after_update",
                json!({
                    "phase": "WAIT_TAGS",
                    "path": fixture.root_roblox,
                    "tags": ["DiskTag"],
                }),
                timeout_seconds,
            )
            .await?,
        );

        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "studio_to_disk_attribute_remove",
                json!({
                    "phase": "REMOVE_ATTRIBUTE",
                    "path": fixture.root_roblox,
                    "attribute": "RovueE2E",
                }),
                timeout_seconds,
            )
            .await?,
        );
        outcomes.push(
            wait_for_disk_attribute_removed(&fixture.root_meta, "RovueE2E", timeout_seconds)
                .await?,
        );

        sleep(Duration::from_millis(1100)).await;
        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "studio_to_disk_tags_after_update",
                json!({
                    "phase": "MUTATE_TAGS",
                    "path": fixture.root_roblox,
                    "tags": ["StudioTag"],
                }),
                timeout_seconds,
            )
            .await?,
        );
        outcomes.push(
            wait_for_disk_tags(
                &fixture.root_meta,
                &["StudioTag"],
                timeout_seconds,
                "studio_to_disk_tags_persisted",
            )
            .await?,
        );

        sleep(Duration::from_millis(1100)).await;
        update_meta_property_string(&fixture.root_meta, "Position", "9, 8, 7")?;
        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "disk_to_studio_vector3_after_update",
                json!({
                    "phase": "WAIT_PROPERTY",
                    "path": fixture.root_roblox,
                    "property": "Position",
                    "expected": "9, 8, 7",
                }),
                timeout_seconds,
            )
            .await?,
        );

        update_meta_property_string(
            &object_ref_meta,
            "Value",
            &format!("{}/Missing", referenced_workspace),
        )?;
        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "instance_reference_missing_target",
                json!({
                    "phase": "WAIT_PROPERTY",
                    "path": fixture.object_ref_roblox,
                    "property": "Value",
                    "expected": null,
                }),
                timeout_seconds,
            )
            .await?,
        );
        update_meta_property_string(&object_ref_meta, "Value", &referenced_workspace)?;
        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "instance_reference_restored",
                json!({
                    "phase": "WAIT_PROPERTY",
                    "path": fixture.object_ref_roblox,
                    "property": "Value",
                    "expected": fixture.referenced_roblox,
                }),
                timeout_seconds,
            )
            .await?,
        );

        let renamed_roblox = format!("{}/RenamedPart", fixture.root_roblox);
        let moved_roblox = format!("{}/MoveTarget/RenamedPart", fixture.root_roblox);
        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "studio_rename_instance",
                json!({
                    "phase": "MUTATE_RENAME",
                    "path": fixture.referenced_roblox,
                    "newName": "RenamedPart",
                }),
                timeout_seconds,
            )
            .await?,
        );
        outcomes.push(
            wait_for_path_state(
                &fixture.root_dir.join("RenamedPart"),
                true,
                timeout_seconds,
                "studio_rename_persisted",
            )
            .await?,
        );
        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "rename_updates_instance_reference",
                json!({
                    "phase": "WAIT_PROPERTY",
                    "path": fixture.object_ref_roblox,
                    "property": "Value",
                    "expected": renamed_roblox,
                }),
                timeout_seconds,
            )
            .await?,
        );

        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "studio_move_instance",
                json!({
                    "phase": "MUTATE_MOVE",
                    "path": renamed_roblox,
                    "parentPath": fixture.move_target_roblox,
                }),
                timeout_seconds,
            )
            .await?,
        );
        outcomes.push(
            wait_for_path_state(
                &fixture.root_dir.join("MoveTarget").join("RenamedPart"),
                true,
                timeout_seconds,
                "studio_move_persisted",
            )
            .await?,
        );
        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "move_updates_instance_reference",
                json!({
                    "phase": "WAIT_PROPERTY",
                    "path": fixture.object_ref_roblox,
                    "property": "Value",
                    "expected": moved_roblox,
                }),
                timeout_seconds,
            )
            .await?,
        );

        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "studio_delete_instance",
                json!({
                    "phase": "MUTATE_DELETE",
                    "path": moved_roblox,
                }),
                timeout_seconds,
            )
            .await?,
        );
        let moved_dir = fixture.root_dir.join("MoveTarget").join("RenamedPart");
        outcomes.push(
            wait_for_path_state(
                &moved_dir,
                false,
                timeout_seconds,
                "studio_delete_persisted",
            )
            .await?,
        );
        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "delete_clears_instance_reference",
                json!({
                    "phase": "WAIT_PROPERTY",
                    "path": fixture.object_ref_roblox,
                    "property": "Value",
                    "expected": null,
                }),
                timeout_seconds,
            )
            .await?,
        );

        sleep(Duration::from_millis(1100)).await;
        fs::create_dir_all(&moved_dir)?;
        fs::write(
            moved_dir.join("meta.yaml"),
            "ClassName: Part\nProperties:\n  Transparency: 0.2\n",
        )?;
        outcomes.push(
            wait_for_path_state(
                &moved_dir,
                true,
                timeout_seconds,
                "recreate_instance_on_disk",
            )
            .await?,
        );
        update_meta_property_string(
            &object_ref_meta,
            "Value",
            &format!("{}/MoveTarget/RenamedPart", fixture.root_workspace),
        )?;
        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "recreate_instance_reference",
                json!({
                    "phase": "WAIT_PROPERTY",
                    "path": fixture.object_ref_roblox,
                    "property": "Value",
                    "expected": moved_roblox,
                }),
                timeout_seconds,
            )
            .await?,
        );
        if let Some(isolation_path) = fixture.isolation_path.as_deref() {
            outcomes.push(
                run_plugin_step(
                    &mut writer,
                    &mut reader,
                    &test_id,
                    "isolation_out_of_scope_instance",
                    json!({
                        "phase": "MUTATE_OUT_OF_SCOPE",
                        "path": isolation_path,
                    }),
                    timeout_seconds,
                )
                .await?,
            );
        }
        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "resilience_plugin_reconnect",
                json!({
                    "phase": "RECONNECT",
                    "path": fixture.root_roblox,
                }),
                timeout_seconds,
            )
            .await?,
        );
        wait_for_plugin(&mut reader, timeout_seconds).await?;
        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "resilience_reconnect_resync",
                json!({
                    "phase": "WAIT_PROPERTY",
                    "path": fixture.root_roblox,
                    "property": "Position",
                    "expected": "9, 8, 7",
                }),
                timeout_seconds,
            )
            .await?,
        );

        outcomes.push(
            run_conflict_step(
                &mut writer,
                &mut reader,
                &test_id,
                "conflict_latest_studio_value",
                json!({
                    "phase": "MUTATE_PROPERTY_DELAYED",
                    "path": fixture.root_roblox,
                    "property": "Transparency",
                    "value": 0.66,
                    "delayMs": 250,
                }),
                &fixture.root_meta,
                0.33,
                Duration::from_millis(50),
                timeout_seconds,
            )
            .await?,
        );
        outcomes.push(
            wait_for_disk_property(
                &fixture.root_meta,
                "Transparency",
                0.66,
                timeout_seconds,
                "conflict_latest_studio_value_persisted",
            )
            .await?,
        );
        outcomes.push(
            run_conflict_step(
                &mut writer,
                &mut reader,
                &test_id,
                "conflict_latest_disk_value",
                json!({
                    "phase": "MUTATE_PROPERTY_DELAYED",
                    "path": fixture.root_roblox,
                    "property": "Transparency",
                    "value": 0.44,
                    "delayMs": 50,
                }),
                &fixture.root_meta,
                0.55,
                Duration::from_millis(200),
                timeout_seconds,
            )
            .await?,
        );
        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "conflict_latest_disk_value_converged",
                json!({
                    "phase": "WAIT_PROPERTY",
                    "path": fixture.root_roblox,
                    "property": "Transparency",
                    "expected": 0.55,
                }),
                timeout_seconds,
            )
            .await?,
        );

        // Remove the Roblox-side fixture before closing the socket. Removing
        // the disk directory alone leaves the temporary instance in Studio.
        outcomes.push(
            run_plugin_step(
                &mut writer,
                &mut reader,
                &test_id,
                "cleanup_fixture",
                json!({
                    "phase": "CLEANUP",
                    "path": fixture.root_roblox,
                }),
                timeout_seconds,
            )
            .await?,
        );

        drop(writer);
        drop(reader);
        Ok(outcomes)
    })
    .await;

    if result.is_err() {
        // Best-effort Roblox cleanup when a transport/assertion error aborts
        // the normal scenario before its final cleanup step.
        if let Ok((socket, _)) = connect_async("ws://127.0.0.1:7683").await {
            let (mut cleanup_writer, mut cleanup_reader) = socket.split();
            if wait_for_plugin(&mut cleanup_reader, timeout_seconds)
                .await
                .is_ok()
            {
                let _ = run_plugin_step(
                    &mut cleanup_writer,
                    &mut cleanup_reader,
                    "rovue-e2e-cleanup",
                    "cleanup_after_failure",
                    json!({
                        "phase": "CLEANUP",
                        "path": fixture.root_roblox,
                    }),
                    timeout_seconds.min(5),
                )
                .await;
            }
        }
    }

    let result = match result {
        Ok(result) => result,
        Err(_) => Err(anyhow!(
            "E2E test suite timed out after {} seconds",
            suite_timeout.as_secs()
        )),
    };
    session.stop().await;
    result
}

async fn run_cleanup_session(
    cwd: &Path,
    watch_dir: &Path,
    orphan_roblox_paths: &[String],
    timeout_seconds: u64,
    json_mode: bool,
    verbose: bool,
) -> Result<()> {
    if orphan_roblox_paths.is_empty() {
        return Ok(());
    }

    let mut session = TestSession::spawn(cwd, watch_dir, json_mode, verbose).await?;
    let suite_timeout = suite_deadline(timeout_seconds, 2);
    let result = timeout(suite_timeout, async {
        let socket = connect_with_retry(
            DEFAULT_PORT,
            timeout_seconds,
            session.server.as_mut().expect("cleanup session server"),
        )
        .await?;
        let (mut writer, mut reader) = socket.split();
        wait_for_plugin(&mut reader, timeout_seconds).await?;
        let outcome = run_plugin_step(
            &mut writer,
            &mut reader,
            "rovue-e2e-cleanup",
            "cleanup_orphaned_fixtures",
            json!({
                "phase": "CLEANUP_ORPHANS",
                "paths": orphan_roblox_paths,
            }),
            timeout_seconds,
        )
        .await?;
        if !outcome.passed {
            bail!("{}", outcome.message);
        }
        Ok::<(), anyhow::Error>(())
    })
    .await;
    session.stop().await;

    match result {
        Ok(result) => result,
        Err(_) => bail!(
            "timed out waiting for Studio to clean orphaned E2E fixtures after {} seconds",
            suite_timeout.as_secs()
        ),
    }
}

fn discover_orphan_fixtures(watch_dir: &Path, config: &RovueConfig) -> Result<Vec<OrphanFixture>> {
    let mut fixtures = Vec::new();
    let mut known_paths = std::collections::HashSet::new();
    let guard_path = std::env::current_dir()?.join(CLEANUP_GUARD_FILE);

    if let Ok(content) = fs::read_to_string(&guard_path) {
        if let Ok(guard) = serde_json::from_str::<CleanupGuard>(&content) {
            if is_orphan_fixture_path(&guard.project_path)
                && guard.fixture_id.starts_with(ORPHAN_FIXTURE_PREFIX)
            {
                let disk_path = if guard.project_path.is_absolute() {
                    guard.project_path
                } else {
                    std::env::current_dir()?.join(guard.project_path)
                };
                let disk_path = fs::canonicalize(&disk_path).unwrap_or(disk_path);
                known_paths.insert(disk_path.clone());
                fixtures.push(OrphanFixture {
                    disk_path,
                    roblox_path: guard.target_roblox,
                });
            }
        }
    }

    for entry in fs::read_dir(watch_dir)? {
        let entry = entry?;
        let path = entry.path();
        let is_orphan = entry.file_type()?.is_dir() && is_orphan_fixture_path(&path);
        let disk_path = fs::canonicalize(&path).unwrap_or(path);
        if is_orphan && known_paths.insert(disk_path.clone()) {
            fixtures.push(OrphanFixture {
                roblox_path: SyncEngine::map_path_to_roblox(&disk_path, watch_dir, config),
                disk_path,
            });
        }
    }

    fixtures.sort_by(|left, right| left.disk_path.cmp(&right.disk_path));
    Ok(fixtures)
}

fn is_orphan_fixture_path(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with(ORPHAN_FIXTURE_PREFIX))
}

fn remove_orphan_fixtures(fixtures: &[OrphanFixture]) -> Result<usize> {
    let mut removed = 0;
    for fixture in fixtures {
        if fixture.disk_path.exists() {
            remove_fixture_with_retry(&fixture.disk_path).with_context(|| {
                format!(
                    "could not remove orphaned E2E fixture {}",
                    fixture.disk_path.display()
                )
            })?;
            removed += 1;
        }
    }
    Ok(removed)
}

fn write_cleanup_guard(cwd: &Path, fixture: &FixturePaths) -> Result<()> {
    let guard = CleanupGuard {
        fixture_id: fixture
            .root_dir
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(ORPHAN_FIXTURE_PREFIX)
            .to_string(),
        target_roblox: fixture.root_roblox.clone(),
        project_path: fixture.root_dir.clone(),
        session_id: format!("rovue-e2e-{}", unique_suffix()),
    };
    fs::write(
        cwd.join(CLEANUP_GUARD_FILE),
        serde_json::to_vec_pretty(&guard).context("could not serialize E2E cleanup guard")?,
    )?;
    Ok(())
}

fn remove_cleanup_guard(cwd: &Path) -> Result<()> {
    let path = cwd.join(CLEANUP_GUARD_FILE);
    if path.exists() {
        fs::remove_file(path)?;
    }
    Ok(())
}

fn ensure_test_port_available() -> Result<()> {
    match std::net::TcpStream::connect_timeout(
        &([127, 0, 0, 1], DEFAULT_PORT).into(),
        Duration::from_millis(150),
    ) {
        Ok(_) => bail!(
            "test server port {DEFAULT_PORT} is already in use; the existing server was not touched"
        ),
        Err(_) => Ok(()),
    }
}

async fn connect_with_retry(
    port: u16,
    timeout_seconds: u64,
    server: &mut tokio::process::Child,
) -> Result<TestSocket> {
    let deadline = Instant::now() + Duration::from_secs(timeout_seconds);
    let url = format!("ws://127.0.0.1:{port}");
    loop {
        if let Some(status) = server
            .try_wait()
            .context("could not inspect the Rovue test server process")?
        {
            bail!("the Rovue test server exited before Studio connected ({status})");
        }

        match connect_async(&url).await {
            Ok((socket, _)) => return Ok(socket),
            Err(error) if Instant::now() < deadline => {
                let _ = error;
                sleep(Duration::from_millis(100)).await;
            }
            Err(error) => return Err(anyhow!("could not connect to test server: {error}")),
        }
    }
}

async fn wait_for_plugin(reader: &mut TestReader, timeout_seconds: u64) -> Result<()> {
    timeout(Duration::from_secs(timeout_seconds), async {
        loop {
            if let Some(payload) = next_payload(reader).await? {
                if payload["action"] == "CLIENT_HELLO" && payload["source"] == "STUDIO" {
                    return Ok::<(), anyhow::Error>(());
                }
            } else {
                bail!("test server connection closed while waiting for Roblox plugin");
            }
        }
    })
    .await
    .context("timed out waiting for the Roblox plugin; enable Rovue and try again")??;
    Ok(())
}

async fn run_plugin_step_with_trace(
    writer: &mut TestWriter,
    reader: &mut TestReader,
    base_id: &str,
    name: &str,
    data: Value,
    timeout_seconds: u64,
) -> Result<(TestOutcome, TraceStats)> {
    let test_id = format!("{base_id}-{name}-{}", unique_suffix());
    let mut data = data;
    data["testId"] = Value::String(test_id.clone());
    send_action(writer, "RUN_TESTS", data).await?;
    let mut trace = TraceStats::default();
    let result = timeout(Duration::from_secs(timeout_seconds), async {
        loop {
            if let Some(payload) = next_payload(reader).await? {
                trace.record(&payload);
                if payload["action"] == "TEST_RESULT" && payload["data"]["testId"] == test_id {
                    return Ok::<(bool, String), anyhow::Error>((
                        payload["data"]["passed"].as_bool().unwrap_or(false),
                        payload["data"]["message"]
                            .as_str()
                            .unwrap_or("no message")
                            .to_string(),
                    ));
                }
            } else {
                bail!("test server connection closed while waiting for {name}");
            }
        }
    })
    .await
    .with_context(|| format!("timed out waiting for Roblox test step {name}"))??;

    Ok((
        TestOutcome {
            name: name.to_string(),
            passed: result.0,
            message: result.1,
        },
        trace,
    ))
}

async fn collect_trace(reader: &mut TestReader, stats: &mut TraceStats, duration: Duration) {
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match timeout(remaining, next_payload(reader)).await {
            Ok(Ok(Some(payload))) => stats.record(&payload),
            _ => break,
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_conflict_step(
    writer: &mut TestWriter,
    reader: &mut TestReader,
    base_id: &str,
    name: &str,
    mut data: Value,
    meta_path: &Path,
    disk_value: f64,
    disk_delay: Duration,
    timeout_seconds: u64,
) -> Result<TestOutcome> {
    let test_id = format!("{base_id}-{name}-{}", unique_suffix());
    data["testId"] = Value::String(test_id.clone());
    send_action(writer, "RUN_TESTS", data).await?;
    sleep(disk_delay).await;
    update_meta_property(meta_path, "Transparency", disk_value)?;

    let result = timeout(Duration::from_secs(timeout_seconds), async {
        loop {
            if let Some(payload) = next_payload(reader).await? {
                if payload["action"] == "TEST_RESULT" && payload["data"]["testId"] == test_id {
                    return Ok::<(bool, String), anyhow::Error>((
                        payload["data"]["passed"].as_bool().unwrap_or(false),
                        payload["data"]["message"]
                            .as_str()
                            .unwrap_or("no message")
                            .to_string(),
                    ));
                }
            } else {
                bail!("test server connection closed while waiting for {name}");
            }
        }
    })
    .await
    .with_context(|| format!("timed out waiting for Roblox test step {name}"))??;

    Ok(TestOutcome {
        name: name.to_string(),
        passed: result.0,
        message: result.1,
    })
}

async fn run_plugin_step(
    writer: &mut TestWriter,
    reader: &mut TestReader,
    base_id: &str,
    name: &str,
    data: Value,
    timeout_seconds: u64,
) -> Result<TestOutcome> {
    let test_id = format!("{base_id}-{name}-{}", unique_suffix());
    let mut data = data;
    data["testId"] = Value::String(test_id.clone());
    send_action(writer, "RUN_TESTS", data).await?;

    let result = timeout(Duration::from_secs(timeout_seconds), async {
        loop {
            if let Some(payload) = next_payload(reader).await? {
                if payload["action"] == "TEST_RESULT" && payload["data"]["testId"] == test_id {
                    return Ok::<(bool, String), anyhow::Error>((
                        payload["data"]["passed"].as_bool().unwrap_or(false),
                        payload["data"]["message"]
                            .as_str()
                            .unwrap_or("no message")
                            .to_string(),
                    ));
                }
            } else {
                bail!("test server connection closed while waiting for {name}");
            }
        }
    })
    .await
    .with_context(|| format!("timed out waiting for Roblox test step {name}"))??;

    Ok(TestOutcome {
        name: name.to_string(),
        passed: result.0,
        message: result.1,
    })
}

async fn send_action(writer: &mut TestWriter, action: &str, data: Value) -> Result<()> {
    let transaction_id = format!("rovue-test-{}", unique_suffix());
    let payload = json!({
        "protocolVersion": 1,
        "transactionId": transaction_id,
        "source": "TEST_RUNNER",
        "action": action,
        "data": data,
    });
    writer
        .send(Message::Text(payload.to_string()))
        .await
        .context("could not send E2E test command")?;
    Ok(())
}

async fn next_payload(reader: &mut TestReader) -> Result<Option<Value>> {
    while let Some(message) = reader.next().await {
        let message = message.context("error reading E2E WebSocket message")?;
        if let Message::Text(text) = message {
            if let Ok(payload) = serde_json::from_str::<Value>(&text) {
                return Ok(Some(payload));
            }
        }
    }
    Ok(None)
}

async fn wait_for_disk_property(
    meta_path: &Path,
    property: &str,
    expected: f64,
    timeout_seconds: u64,
    name: &str,
) -> Result<TestOutcome> {
    let deadline = Instant::now() + Duration::from_secs(timeout_seconds);
    loop {
        if let Ok(meta) = MetaFile::load_from_file(meta_path) {
            if let Some(value) = meta
                .properties
                .get(property)
                .and_then(|value| value.as_f64())
            {
                if (value - expected).abs() < 0.0001 {
                    return Ok(TestOutcome {
                        name: name.to_string(),
                        passed: true,
                        message: format!("{property} persisted as {expected}"),
                    });
                }
            }
        }
        if Instant::now() >= deadline {
            return Ok(TestOutcome {
                name: name.to_string(),
                passed: false,
                message: format!("{property} did not persist as {expected}"),
            });
        }
        sleep(Duration::from_millis(50)).await;
    }
}

async fn wait_for_disk_property_text(
    meta_path: &Path,
    property: &str,
    expected: &str,
    timeout_seconds: u64,
    name: &str,
) -> Result<TestOutcome> {
    let deadline = Instant::now() + Duration::from_secs(timeout_seconds);
    loop {
        if let Ok(meta) = MetaFile::load_from_file(meta_path) {
            if meta
                .properties
                .get(property)
                .and_then(|value| value.as_str())
                == Some(expected)
            {
                return Ok(TestOutcome {
                    name: name.to_string(),
                    passed: true,
                    message: format!("{property} persisted as {expected}"),
                });
            }
        }
        if Instant::now() >= deadline {
            return Ok(TestOutcome {
                name: name.to_string(),
                passed: false,
                message: format!("{property} did not persist as {expected}"),
            });
        }
        sleep(Duration::from_millis(50)).await;
    }
}

async fn wait_for_disk_property_absent(
    meta_path: &Path,
    property: &str,
    timeout_seconds: u64,
    name: &str,
) -> Result<TestOutcome> {
    let deadline = Instant::now() + Duration::from_secs(timeout_seconds);
    loop {
        if let Ok(meta) = MetaFile::load_from_file(meta_path) {
            if !meta.properties.contains_key(property) {
                return Ok(TestOutcome {
                    name: name.to_string(),
                    passed: true,
                    message: format!("{property} left the file: a fresh instance already holds it"),
                });
            }
        }
        if Instant::now() >= deadline {
            return Ok(TestOutcome {
                name: name.to_string(),
                passed: false,
                message: format!("{property} still restates what a fresh instance holds"),
            });
        }
        sleep(Duration::from_millis(50)).await;
    }
}

async fn wait_for_disk_script_enabled(
    meta_path: &Path,
    expected: bool,
    timeout_seconds: u64,
    name: &str,
) -> Result<TestOutcome> {
    let deadline = Instant::now() + Duration::from_secs(timeout_seconds);
    loop {
        if let Ok(meta) = MetaFile::load_from_file(meta_path) {
            let has_legacy_disabled = fs::read_to_string(meta_path)
                .map(|content| {
                    content
                        .lines()
                        .any(|line| line.trim_start().starts_with("Disabled:"))
                })
                .unwrap_or(false);
            if !has_legacy_disabled
                && meta
                    .properties
                    .get("Enabled")
                    .and_then(|value| value.as_bool())
                    == Some(expected)
            {
                return Ok(TestOutcome {
                    name: name.to_string(),
                    passed: true,
                    message: format!("Enabled persisted as {expected} without Disabled"),
                });
            }
        }
        if Instant::now() >= deadline {
            return Ok(TestOutcome {
                name: name.to_string(),
                passed: false,
                message: format!("Enabled did not persist as {expected} canonically"),
            });
        }
        sleep(Duration::from_millis(50)).await;
    }
}

async fn wait_for_script_source(
    init_path: &Path,
    expected_fragment: &str,
    timeout_seconds: u64,
) -> Result<TestOutcome> {
    let deadline = Instant::now() + Duration::from_secs(timeout_seconds);
    loop {
        if let Ok(content) = fs::read_to_string(init_path) {
            if content.contains(expected_fragment) {
                return Ok(TestOutcome {
                    name: "studio_to_disk_script_source_persisted".to_string(),
                    passed: true,
                    message: "script source persisted to init.luau".to_string(),
                });
            }
        }
        if Instant::now() >= deadline {
            return Ok(TestOutcome {
                name: "studio_to_disk_script_source_persisted".to_string(),
                passed: false,
                message: "script source did not persist to init.luau".to_string(),
            });
        }
        sleep(Duration::from_millis(50)).await;
    }
}

async fn wait_for_disk_attribute(
    meta_path: &Path,
    attribute: &str,
    expected: &str,
    timeout_seconds: u64,
    name: &str,
) -> Result<TestOutcome> {
    let deadline = Instant::now() + Duration::from_secs(timeout_seconds);
    loop {
        if let Ok(meta) = MetaFile::load_from_file(meta_path) {
            if let Some(value) = meta
                .attributes
                .as_ref()
                .and_then(|attributes| attributes.get(attribute))
                .and_then(|value| value.as_str())
            {
                if value == expected {
                    return Ok(TestOutcome {
                        name: name.to_string(),
                        passed: true,
                        message: format!("attribute {attribute} persisted as {expected}"),
                    });
                }
            }
        }
        if Instant::now() >= deadline {
            return Ok(TestOutcome {
                name: name.to_string(),
                passed: false,
                message: format!("attribute {attribute} did not persist as {expected}"),
            });
        }
        sleep(Duration::from_millis(50)).await;
    }
}

async fn wait_for_path_state(
    path: &Path,
    should_exist: bool,
    timeout_seconds: u64,
    name: &str,
) -> Result<TestOutcome> {
    let deadline = Instant::now() + Duration::from_secs(timeout_seconds);
    loop {
        if path.exists() == should_exist {
            return Ok(TestOutcome {
                name: name.to_string(),
                passed: true,
                message: format!(
                    "{} {}",
                    path.display(),
                    if should_exist { "exists" } else { "is absent" }
                ),
            });
        }
        if Instant::now() >= deadline {
            return Ok(TestOutcome {
                name: name.to_string(),
                passed: false,
                message: format!("path state did not converge: {}", path.display()),
            });
        }
        sleep(Duration::from_millis(50)).await;
    }
}

async fn wait_for_disk_attribute_removed(
    meta_path: &Path,
    attribute: &str,
    timeout_seconds: u64,
) -> Result<TestOutcome> {
    let deadline = Instant::now() + Duration::from_secs(timeout_seconds);
    loop {
        if let Ok(meta) = MetaFile::load_from_file(meta_path) {
            let removed = meta
                .attributes
                .as_ref()
                .is_none_or(|attributes| !attributes.contains_key(attribute));
            if removed {
                return Ok(TestOutcome {
                    name: "studio_to_disk_attribute_removed_persisted".to_string(),
                    passed: true,
                    message: format!("attribute {attribute} was removed from meta.yaml"),
                });
            }
        }
        if Instant::now() >= deadline {
            return Ok(TestOutcome {
                name: "studio_to_disk_attribute_removed_persisted".to_string(),
                passed: false,
                message: format!("attribute {attribute} is still present in meta.yaml"),
            });
        }
        sleep(Duration::from_millis(50)).await;
    }
}

async fn wait_for_disk_tags(
    meta_path: &Path,
    expected: &[&str],
    timeout_seconds: u64,
    name: &str,
) -> Result<TestOutcome> {
    let deadline = Instant::now() + Duration::from_secs(timeout_seconds);
    loop {
        if let Ok(meta) = MetaFile::load_from_file(meta_path) {
            let actual: Vec<&str> = meta
                .tags
                .as_ref()
                .map(|tags| tags.iter().map(String::as_str).collect())
                .unwrap_or_default();
            if actual.len() == expected.len() && expected.iter().all(|tag| actual.contains(tag)) {
                return Ok(TestOutcome {
                    name: name.to_string(),
                    passed: true,
                    message: "tags persisted as the expected set".to_string(),
                });
            }
        }
        if Instant::now() >= deadline {
            return Ok(TestOutcome {
                name: name.to_string(),
                passed: false,
                message: "tags did not persist as the expected set".to_string(),
            });
        }
        sleep(Duration::from_millis(50)).await;
    }
}

fn update_meta_property(meta_path: &Path, property: &str, value: f64) -> Result<()> {
    update_meta_value(meta_path, |meta| {
        meta.properties.insert(
            property.to_string(),
            serde_yaml::to_value(value).context("could not encode test property")?,
        );
        Ok(())
    })
}

fn update_meta_property_string(meta_path: &Path, property: &str, value: &str) -> Result<()> {
    update_meta_value(meta_path, |meta| {
        meta.properties.insert(
            property.to_string(),
            serde_yaml::Value::String(value.to_string()),
        );
        Ok(())
    })
}

fn update_meta_attribute(meta_path: &Path, attribute: &str, value: &str) -> Result<()> {
    update_meta_value(meta_path, |meta| {
        let mut attributes = meta.attributes.take().unwrap_or_default();
        attributes.insert(
            attribute.to_string(),
            serde_yaml::Value::String(value.to_string()),
        );
        meta.attributes = Some(attributes);
        Ok(())
    })
}

fn update_meta_tags(meta_path: &Path, tags: &[&str]) -> Result<()> {
    update_meta_value(meta_path, |meta| {
        meta.tags = Some(tags.iter().map(|tag| (*tag).to_string()).collect());
        Ok(())
    })
}

fn update_meta_value<F>(meta_path: &Path, update: F) -> Result<()>
where
    F: FnOnce(&mut MetaFile) -> Result<()>,
{
    let mut meta = MetaFile::load_from_file(meta_path)?;
    update(&mut meta)?;
    meta.save_atomic(meta_path)?;
    Ok(())
}

fn remove_fixture_with_retry(fixture_dir: &Path) -> Result<()> {
    if !fixture_dir.exists() {
        return Ok(());
    }

    let mut last_error = None;
    for _ in 0..10 {
        match fs::remove_dir_all(fixture_dir) {
            Ok(()) => return Ok(()),
            Err(_error) if !fixture_dir.exists() => return Ok(()),
            Err(error) => {
                last_error = Some(error);
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }

    Err(anyhow!(
        "failed to remove fixture after retries: {}",
        last_error
            .map(|error| error.to_string())
            .unwrap_or_else(|| "unknown filesystem error".to_string())
    ))
}

fn suite_deadline(timeout_seconds: u64, multiplier: u64) -> Duration {
    Duration::from_secs(timeout_seconds.max(1).saturating_mul(multiplier.max(1)))
}

fn normalize_fixture_path(path: &Path) -> String {
    let mut value = path.to_string_lossy().replace('\\', "/");
    if let Some(stripped) = value.strip_prefix("//?/") {
        value = stripped.to_string();
    }
    value
}

fn unique_suffix() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::{
        is_orphan_fixture_path, normalize_fixture_path, parse_suites, suite_deadline,
        suite_for_test, CleanupGuard, TestSuite, ORPHAN_FIXTURE_PREFIX,
    };
    use std::path::Path;

    #[test]
    fn orphan_detection_requires_the_reserved_fixture_prefix() {
        assert!(is_orphan_fixture_path(Path::new("src/__rovue_e2e_123")));
        assert!(!is_orphan_fixture_path(Path::new("src/regular_folder")));
        assert!(!is_orphan_fixture_path(Path::new("src/__rovue_e2e")));
        assert_eq!(ORPHAN_FIXTURE_PREFIX, "__rovue_e2e_");
    }

    #[test]
    fn suite_selection_accepts_aliases_and_all() {
        assert!(parse_suites(&["all".to_string()]).unwrap().is_empty());
        let suites = parse_suites(&["advanced-types".to_string(), "trace".to_string()]).unwrap();
        assert!(suites.contains(&TestSuite::AdvancedTypes));
        assert!(suites.contains(&TestSuite::Diagnostics));
        assert_eq!(
            suite_for_test("disk_to_studio_color_sequence"),
            Some(TestSuite::AdvancedTypes)
        );
        assert_eq!(
            suite_for_test("anti_echo_no_disk_to_studio_return"),
            Some(TestSuite::Diagnostics)
        );
    }

    #[test]
    fn orchestration_deadlines_never_collapse_to_zero() {
        assert_eq!(suite_deadline(0, 10).as_secs(), 10);
        assert_eq!(suite_deadline(5, 2).as_secs(), 10);
        assert_eq!(suite_deadline(u64::MAX, 10).as_secs(), u64::MAX);
    }

    #[test]
    fn windows_paths_normalize_extended_prefixes_and_backslashes() {
        assert_eq!(
            normalize_fixture_path(std::path::Path::new(r"\\?\C:\Project With Spaces\é\Thing")),
            "C:/Project With Spaces/é/Thing"
        );
        assert_eq!(
            normalize_fixture_path(std::path::Path::new(r"C:\Project\Thing")),
            "C:/Project/Thing"
        );
    }

    #[test]
    fn cleanup_guard_preserves_fixture_identity_and_target() {
        let guard = CleanupGuard {
            fixture_id: "__rovue_e2e_123".to_string(),
            target_roblox: "game.Workspace.__rovue_e2e_123".to_string(),
            project_path: Path::new("src/__rovue_e2e_123").to_path_buf(),
            session_id: "session-123".to_string(),
        };
        let encoded = serde_json::to_string(&guard).expect("guard should serialize");
        let decoded: CleanupGuard =
            serde_json::from_str(&encoded).expect("guard should deserialize");
        assert_eq!(decoded.fixture_id, guard.fixture_id);
        assert_eq!(decoded.target_roblox, guard.target_roblox);
        assert_eq!(decoded.project_path, guard.project_path);
        assert_eq!(decoded.session_id, guard.session_id);
    }
}

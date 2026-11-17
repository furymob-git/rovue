use anyhow::Result;
use clap::{Parser, Subcommand};
use colored::Colorize;
use rovue_core::config::SyncMode;
use std::path::PathBuf;

mod args;
mod commands;

#[derive(Parser, Debug)]
#[command(
    name = "rovue",
    author = "furymob-git",
    version = env!("CARGO_PKG_VERSION"),
    disable_version_flag = true,
    about = "Rovue - High-Performance Two-Way Roblox Engine CLI",
    long_about = "Rovue synchronizes, inspects, and manages Roblox engine files with strict reflection validation."
)]
pub struct Cli {
    #[arg(global = true, long, help = "Output response formatted as JSON")]
    pub json: bool,

    #[arg(
        short = 'V',
        short_alias = 'v',
        long = "version",
        action = clap::ArgAction::Version,
        help = "Print version"
    )]
    pub version: (),

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Subcommand, Debug)]
pub enum ImportFormat {
    #[command(about = "Convert a Rojo project into a Rovue project")]
    Rojo {
        #[arg(value_name = "PROJECT", help = "Rojo project file or directory")]
        project: Option<PathBuf>,

        #[arg(
            long = "project",
            value_name = "PROJECT",
            conflicts_with = "project",
            help = "Rojo project file or directory (named form)"
        )]
        project_flag: Option<PathBuf>,

        #[arg(
            short,
            long,
            default_value = "rovue-import",
            help = "Dedicated output directory (must not already contain files)"
        )]
        output: PathBuf,

        #[arg(long, help = "Validate and report without writing files")]
        dry_run: bool,

        #[arg(
            long,
            help = "Continue when files cannot be represented by the initial Rovue subset"
        )]
        allow_lossy: bool,
    },

    #[command(about = "Insert a .rbxm or .rbxmx model into a Rovue instance directory")]
    Model {
        #[arg(value_name = "FILE", help = "Roblox model file (.rbxm or .rbxmx)")]
        file: PathBuf,

        #[arg(
            short,
            long,
            default_value = "src",
            help = "Existing instance directory that receives the model"
        )]
        output: PathBuf,

        #[arg(
            long,
            help = "Project directory used to write Instance property references"
        )]
        project_root: Option<PathBuf>,
    },
}

#[derive(Subcommand, Debug)]
pub enum ExportFormat {
    #[command(about = "Write a Rojo default.project.json that mirrors this project")]
    Rojo {
        #[arg(
            short,
            long,
            help = "Output path (default: <project>/default.project.json)"
        )]
        output: Option<PathBuf>,

        #[arg(
            long,
            value_name = "DIR",
            help = "Directory holding the project's rovue.yaml"
        )]
        project: Option<PathBuf>,

        #[arg(short, long, help = "Regenerate whenever the project changes")]
        watch: bool,

        #[arg(long, help = "Write compact JSON instead of indented JSON")]
        compact: bool,

        #[arg(
            long,
            help = "Exit non-zero when the file on disk no longer matches the project"
        )]
        check: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum PluginCommand {
    #[command(about = "Build the Studio plugin and copy it into Roblox's Plugins folder")]
    Install {
        #[arg(
            short,
            long,
            help = "Plugin project directory (default: ./plugin, then ./plugin/src)"
        )]
        source: Option<PathBuf>,

        #[arg(long, value_name = "DIR", help = "Override the Studio Plugins folder")]
        plugins_dir: Option<PathBuf>,

        #[arg(long, help = "Replace an existing plugin build")]
        force: bool,
    },

    #[command(about = "Remove the installed Studio plugin")]
    Uninstall {
        #[arg(long, value_name = "DIR", help = "Override the Studio Plugins folder")]
        plugins_dir: Option<PathBuf>,
    },

    #[command(about = "Print the Studio Plugins folder Rovue installs into")]
    Path {
        #[arg(long, value_name = "DIR", help = "Override the Studio Plugins folder")]
        plugins_dir: Option<PathBuf>,
    },
}

#[derive(Subcommand, Debug)]
pub enum Commands {
    #[command(about = "Initialize a new Rovue project")]
    Init {
        #[arg(help = "Project directory to initialize (default: current directory)")]
        path: Option<String>,

        #[arg(short, long, help = "Overwrite an existing rovue.yaml")]
        force: bool,

        #[arg(
            short,
            long,
            help = "Template: service (one service mapped, the default) or place (every place service)"
        )]
        template: Option<String>,
    },

    #[command(about = "Start sync server for Roblox Studio plugin")]
    Serve {
        #[arg(short, long, help = "Port to listen on (default: 7683)")]
        port: Option<u16>,

        #[arg(short, long, help = "Address to bind sync server")]
        address: Option<String>,

        #[arg(short, long, help = "Directory to watch (default: src)")]
        watch_dir: Option<PathBuf>,

        #[arg(
            long,
            value_name = "DIR",
            help = "Directory holding the project's rovue.yaml"
        )]
        project: Option<PathBuf>,

        #[arg(
            short,
            long,
            help = "Override sync direction mode (bidirectional, toStudio, toDisk, manual)"
        )]
        mode: Option<SyncMode>,

        #[arg(long, help = "Disable automatic sourcemap generation")]
        no_sourcemap: bool,

        #[arg(
            long,
            help = "Disable the Studio reconciliation modal (used by forced push/pull runs)"
        )]
        no_reconcile: bool,

        #[arg(
            long,
            help = "Do not strip default-valued properties from meta.yaml at startup"
        )]
        no_strip_defaults: bool,

        #[arg(short, long, help = "Enable verbose debug logs")]
        verbose: bool,

        #[arg(
            long,
            help = "Serve only this project; ignore rovue.yaml files in subdirectories"
        )]
        single: bool,
    },

    #[command(about = "Build place file (.rbxl) or model file (.rbxm)")]
    Build {
        #[arg(help = "Output file, or an existing project directory to build")]
        file: Option<PathBuf>,

        #[arg(short = 'o', long = "output", help = "Output target file path")]
        output: Option<PathBuf>,

        #[arg(short, long, help = "Source directory path (default: src)")]
        path: Option<PathBuf>,

        #[arg(short, long, help = "Target output format (place, model)")]
        target: Option<String>,

        #[arg(
            long,
            help = "Export in XML format (.rbxlx / .rbxmx) instead of binary"
        )]
        xml: bool,

        #[arg(long, help = "Watch for changes and rebuild automatically")]
        watch: bool,
    },

    #[command(about = "Import an existing project into Rovue")]
    Import {
        #[command(subcommand)]
        format: ImportFormat,
    },

    #[command(about = "Pack an instance directory into pack.rbxm/pack.rbxmx")]
    Pack {
        #[arg(help = "Instance directory, relative to the project root")]
        path: PathBuf,

        #[arg(
            long,
            help = "New model format: rbxm (default) or rbxmx; an existing pack keeps its own"
        )]
        format: Option<String>,

        #[arg(
            long,
            help = "Keep only this many descendant levels (0 packs the instance alone)"
        )]
        depth: Option<u32>,
    },

    #[command(about = "Unpack pack.rbxm/pack.rbxmx back into instance files")]
    Unpack {
        #[arg(help = "Instance directory holding the pack file")]
        path: PathBuf,
    },

    #[command(about = "Generate a project file another toolchain understands")]
    Export {
        #[command(subcommand)]
        format: ExportFormat,
    },

    #[command(about = "Upload a built place to Roblox with Open Cloud")]
    Upload {
        #[arg(
            short,
            long,
            help = "Place file to upload (default: build/<project>.rbxl, then <project>.rbxl)"
        )]
        file: Option<PathBuf>,

        #[arg(
            long,
            value_name = "ID",
            help = "Place id (default: `place_id` in rovue.yaml)"
        )]
        place: Option<u64>,

        #[arg(
            long,
            value_name = "KEY",
            help = "Open Cloud API key (default: ROVUE_API_KEY, then ~/.rovue/credentials.json)"
        )]
        api_key: Option<String>,
    },

    #[command(about = "Install or remove the Roblox Studio plugin")]
    Plugin {
        #[command(subcommand)]
        action: PluginCommand,
    },

    #[command(about = "Write a place file back into the project's tree")]
    Syncback {
        #[arg(
            short,
            long,
            help = "Place file to read (default: build/<project>.rbxl, then <project>.rbxl)"
        )]
        file: Option<PathBuf>,

        #[arg(
            long,
            value_name = "DIR",
            help = "Directory holding the project's rovue.yaml"
        )]
        project: Option<PathBuf>,

        #[arg(long, help = "Replace the files already on disk")]
        force: bool,
    },

    #[command(about = "Generate sourcemap.json for Luau LSP / Rojo extension")]
    Sourcemap {
        #[arg(help = "Output sourcemap file path")]
        file: Option<PathBuf>,

        #[arg(
            short = 'o',
            long = "output",
            help = "Output sourcemap path (default: sourcemap.json)"
        )]
        output: Option<PathBuf>,

        #[arg(
            short,
            long,
            help = "Source directory path (default: the project root)"
        )]
        path: Option<PathBuf>,

        #[arg(
            long,
            value_name = "DIR",
            help = "Directory holding the project's rovue.yaml"
        )]
        project: Option<PathBuf>,

        #[arg(
            short,
            long,
            help = "Watch for changes and update sourcemap continuously"
        )]
        watch: bool,

        #[arg(long, help = "Pretty print JSON output (default: minified)")]
        pretty: bool,
    },

    #[command(about = "Get reflection information for editor integrations")]
    Info {
        #[arg(long, help = "Report the CLI version (machine-readable with --json)")]
        version: bool,

        #[arg(
            long,
            help = "Report the resolved project (root, port, mode and sync roots)"
        )]
        project: bool,

        #[arg(long, help = "Include creatable Roblox classes")]
        classes: bool,

        #[arg(
            long,
            alias = "orders",
            help = "Include Roblox Explorer class ordering"
        )]
        explorer_orders: bool,

        #[arg(
            long,
            help = "List every property type in the Studio catalogue and the editor used for it"
        )]
        types: bool,

        #[arg(
            long,
            help = "Audit default-value normalization and editor coverage for every reflected property"
        )]
        value_compatibility: bool,
    },

    #[command(alias = "create", about = "Create a new Roblox instance folder")]
    Mk {
        #[arg(help = "Roblox ClassName (e.g. Script, Folder, Part)")]
        class_name: String,

        #[arg(
            allow_hyphen_values = true,
            help = "Target directory path or parent folder path"
        )]
        path: Option<PathBuf>,

        #[arg(
            short,
            long,
            help = "Code template type (default, module, server, client)"
        )]
        template: Option<String>,

        #[arg(
            short,
            long,
            help = "Force creation even if ClassName is not in reflection database"
        )]
        force: bool,

        #[arg(
            allow_hyphen_values = true,
            trailing_var_arg = true,
            help = "Initial properties (e.g. --Name MyPart --Parent src --Source code)"
        )]
        props: Vec<String>,
    },

    #[command(alias = "del", about = "Delete an instance directory")]
    Rm {
        #[arg(help = "Path of the instance to delete")]
        path: PathBuf,

        #[arg(short, long, help = "Delete without prompt confirmation")]
        force: bool,

        #[arg(long, help = "Preview deletion without modifying disk")]
        dry_run: bool,
    },

    #[command(alias = "copy", about = "Copy an instance folder to a new destination")]
    Cp {
        #[arg(help = "Source instance path")]
        src: PathBuf,

        #[arg(help = "Destination parent directory or new path")]
        dst: PathBuf,

        #[arg(short, long, help = "Overwrite destination if it already exists")]
        force: bool,

        #[arg(short, long, help = "New instance name at destination")]
        name: Option<String>,
    },

    #[command(alias = "move", about = "Move or rename an instance folder")]
    Mv {
        #[arg(help = "Source instance path")]
        src: PathBuf,

        #[arg(help = "Destination path")]
        dst: PathBuf,

        #[arg(short, long, help = "Overwrite destination if it already exists")]
        force: bool,
    },

    #[command(alias = "list", about = "List child instances in a directory")]
    Ls {
        #[arg(value_name = "PATH", help = "Target directory path (default: src)")]
        path: Option<PathBuf>,

        #[arg(
            short = 'p',
            long = "path",
            value_name = "PATH",
            conflicts_with = "path",
            help = "Target directory path (named form)"
        )]
        path_flag: Option<PathBuf>,

        #[arg(short, long, help = "Display detailed instance metadata")]
        long: bool,

        #[arg(short, long, help = "Include hidden dotfiles")]
        all: bool,

        #[arg(
            short = 'c',
            long = "show-class",
            aliases = ["class", "classes"],
            help = "Show Roblox ClassName next to instance names"
        )]
        show_class: bool,
    },

    #[command(about = "Display tree hierarchy of instance directories")]
    Tree {
        #[arg(value_name = "PATH", help = "Target directory path (default: src)")]
        path: Option<PathBuf>,

        #[arg(
            short = 'p',
            long = "path",
            value_name = "PATH",
            conflicts_with = "path",
            help = "Target directory path (named form)"
        )]
        path_flag: Option<PathBuf>,

        #[arg(
            short = 'd',
            short_alias = 'L',
            long = "depth",
            aliases = ["level", "max-depth"],
            help = "Limit directory recursion depth"
        )]
        depth: Option<usize>,

        #[arg(
            short = 'c',
            long = "show-class",
            aliases = ["class", "classes"],
            help = "Show Roblox ClassName next to instance names"
        )]
        show_class: bool,

        #[arg(
            short = 'a',
            long = "all",
            help = "Include hidden directories and files"
        )]
        all: bool,
    },

    #[command(alias = "s", about = "Set property metadata in meta.yaml")]
    Set {
        #[arg(help = "Target instance path")]
        path: PathBuf,

        #[arg(long, help = "Load properties from external YAML file")]
        file: Option<PathBuf>,

        #[arg(
            short,
            long,
            help = "Force setting property even if not present in reflection database"
        )]
        force: bool,

        #[arg(long, help = "Write raw string without YAML parsing")]
        raw: bool,

        #[arg(
            allow_hyphen_values = true,
            trailing_var_arg = true,
            help = "Properties to set (e.g. --Name MyPart or --RunContext Server)"
        )]
        props: Vec<String>,
    },

    #[command(alias = "g", about = "Get property metadata from meta.yaml")]
    Get {
        #[arg(help = "Target instance path")]
        path: PathBuf,

        #[arg(
            short,
            long,
            help = "Display complete reflection schema with edited flags"
        )]
        schema: bool,

        #[arg(
            short,
            long,
            help = "With --schema, print Studio's All tab: every property, flat and alphabetical"
        )]
        all: bool,

        #[arg(
            long,
            help = "Also dump rbx-dom serialization aliases (siz, shap, ...). Debug view."
        )]
        serialization_aliases: bool,

        #[arg(long, help = "Output as YAML format")]
        yaml: bool,

        #[arg(
            allow_hyphen_values = true,
            trailing_var_arg = true,
            help = "Properties to query (e.g. --RunContext or Context)"
        )]
        extra_args: Vec<String>,
    },

    #[command(
        about = "Reset properties in meta.yaml back to Roblox defaults, or remove attributes/tags"
    )]
    Reset {
        #[arg(help = "Target instance path")]
        path: PathBuf,

        #[arg(
            allow_hyphen_values = true,
            trailing_var_arg = true,
            help = "Properties (-p/--property Name), attributes (-a/--attribute [Name]), tags (-t/--tag [Name]), or positional property names"
        )]
        properties: Vec<String>,
    },

    #[command(about = "Validate rovue.yaml and meta.yaml without touching Studio")]
    Check {
        #[arg(help = "Project directory (default: search upwards from the current directory)")]
        path: Option<PathBuf>,

        #[arg(long, help = "Treat warnings as errors")]
        strict: bool,

        #[arg(long, help = "Exit non-zero when the project is invalid (for CI)")]
        ci: bool,
    },

    #[command(about = "Read-only environment/project health report")]
    Doctor {
        #[arg(help = "Project directory (default: search upwards from the current directory)")]
        path: Option<PathBuf>,
    },

    #[command(about = "Generate shell completion script for the given shell")]
    Completions {
        #[arg(
            value_name = "SHELL",
            help = "Shell: bash, zsh, fish, powershell, elvish"
        )]
        shell: String,
    },

    #[command(about = "Print the JSON Schema for rovue.yaml or for a class meta.yaml")]
    Schema {
        #[arg(long, help = "Emit the rovue.yaml schema")]
        config: bool,

        #[arg(
            long,
            value_name = "CLASS",
            help = "Emit the meta.yaml schema for one Roblox class"
        )]
        meta: Option<String>,

        #[arg(
            long,
            value_name = "PATH",
            help = "Emit the meta.yaml schema for an existing meta.yaml"
        )]
        meta_file: Option<PathBuf>,

        #[arg(
            short,
            long,
            value_name = "FILE",
            help = "Write the schema to a file instead of stdout"
        )]
        output: Option<PathBuf>,
    },

    #[command(about = "Validate and format meta.yaml files")]
    Fmt {
        #[arg(help = "Target path (default: .)")]
        path: Option<PathBuf>,

        #[arg(long, help = "Check formatting without modifying files")]
        check: bool,
    },

    #[command(
        about = "Remove meta.yaml properties that only restate Roblox's default value",
        alias = "strip-defaults"
    )]
    Clean {
        #[arg(help = "meta.yaml file or directory (default: the current project's sources)")]
        path: Option<PathBuf>,

        #[arg(long, help = "Report what would be removed without writing files")]
        check: bool,
    },

    #[command(about = "Manually trigger synchronization with Roblox Studio")]
    Sync {
        #[arg(
            short,
            long,
            default_value = "to-studio",
            help = "Sync direction: to-studio (push to Studio) or to-disk (pull to disk)"
        )]
        direction: String,

        #[arg(short, long, help = "Port to connect to (default: 7683)")]
        port: Option<u16>,

        #[arg(
            long,
            help = "Do not strip default-valued properties from meta.yaml around the sync"
        )]
        no_strip_defaults: bool,
    },

    #[command(
        about = "Push disk project into Roblox Studio (alias for sync --direction to-studio)"
    )]
    Push {
        #[arg(short, long, help = "Port to connect to (default: 7683)")]
        port: Option<u16>,

        #[arg(
            long,
            help = "Do not strip default-valued properties from meta.yaml before pushing"
        )]
        no_strip_defaults: bool,
    },

    #[command(about = "Pull Roblox Studio instances to disk (alias for sync --direction to-disk)")]
    Pull {
        #[arg(short, long, help = "Port to connect to (default: 7683)")]
        port: Option<u16>,

        #[arg(
            long,
            help = "Do not strip default-valued properties from meta.yaml after pulling"
        )]
        no_strip_defaults: bool,
    },

    #[command(
        about = "Report the captured property defaults Rovue is reading, or install a capture"
    )]
    Defaults {
        #[arg(
            long,
            value_name = "FILE",
            help = "Store a captured defaults.json for this machine (all projects)"
        )]
        import: Option<PathBuf>,
    },

    #[command(about = "Run the sync test suite through the connected Roblox Studio plugin")]
    Test {
        #[arg(
            long,
            default_value_t = 30,
            help = "Seconds to wait for Studio and each test step"
        )]
        timeout: u64,

        #[arg(long, help = "Keep the temporary test instance folder after the run")]
        keep_fixture: bool,

        #[arg(
            long,
            value_delimiter = ',',
            default_value = "all",
            help = "Test suite(s): all, orchestration, cleanup, multi-scope, windows-paths, advanced-types, references, diagnostics"
        )]
        suite: Vec<String>,

        #[arg(long, help = "Remove orphaned E2E fixtures and exit")]
        cleanup_only: bool,

        #[arg(short, long, help = "Enable verbose server and Studio plugin logs")]
        verbose: bool,
    },
}

fn main() {
    // clap's derive builds the whole command tree inside one function. In an
    // unoptimized build that frame is large, and once the CLI grows past ~20
    // subcommands it no longer fits Windows' 1 MiB main-thread stack: the
    // process dies with "has overflowed its stack" before it can print `--help`.
    // Running the CLI on a thread with a comfortable stack keeps `cargo run`
    // working without forcing an opt-level on everyone.
    let handle = std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .name("rovue".to_string())
        .spawn(cli_main)
        .expect("failed to start the Rovue CLI thread");

    if let Err(panic) = handle.join() {
        std::panic::resume_unwind(panic);
    }
}

#[tokio::main]
async fn cli_main() {
    let subscriber_filter = tracing_subscriber::EnvFilter::try_from_env("RUST_LOG")
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn"));
    tracing_subscriber::fmt()
        .with_env_filter(subscriber_filter)
        .with_writer(std::io::stderr)
        .init();

    let cli = Cli::parse();
    let json = cli.json;

    if let Err(err) = run(cli, json).await {
        if json {
            eprintln!(
                "{}",
                serde_json::json!({
                    "status": "error",
                    "error": err.to_string()
                })
            );
        } else {
            eprintln!("{} {}", "✗".red().bold(), err);
        }
        std::process::exit(1);
    }
}

/// The engine generation (`741` in `0.741.19.7411056`) for the human defaults
/// line, or `unknown` when a side reported nothing parseable.
fn generation_label(version: &str) -> String {
    rovue_core::defaults::generation_component(version).map_or_else(
        || "unknown".to_string(),
        |generation| generation.to_string(),
    )
}

async fn run(cli: Cli, json: bool) -> Result<()> {
    match cli.command {
        Commands::Init {
            path,
            force,
            template,
        } => {
            commands::init::execute(path, force, template, json)?;
        }

        Commands::Serve {
            port,
            address,
            watch_dir,
            project,
            mode,
            no_sourcemap,
            no_reconcile,
            no_strip_defaults,
            verbose,
            single,
        } => {
            let p = port.unwrap_or(7683);
            let addr = address.unwrap_or_else(|| "127.0.0.1".to_string());
            commands::serve::execute(
                p,
                addr,
                project,
                watch_dir,
                mode,
                no_sourcemap,
                no_reconcile,
                no_strip_defaults,
                verbose,
                json,
                single,
            )
            .await?;
        }

        Commands::Build {
            file,
            output,
            path,
            target,
            xml,
            watch,
        } => {
            let (out, input_path) = commands::build::resolve_build_args(file, output, path);
            commands::build::execute(out, input_path, target, xml, watch, json)?;
        }

        Commands::Import { format } => match format {
            ImportFormat::Rojo {
                project,
                project_flag,
                output,
                dry_run,
                allow_lossy,
            } => commands::import::execute_rojo(
                project.or(project_flag),
                output,
                dry_run,
                allow_lossy,
                json,
            )?,
            ImportFormat::Model {
                file,
                output,
                project_root,
            } => commands::import::execute_model(file, output, project_root, json)?,
        },

        Commands::Pack {
            path,
            format,
            depth,
        } => commands::pack::execute(path, format, depth, json)?,

        Commands::Unpack { path } => commands::unpack::execute(path, json)?,

        Commands::Export { format } => match format {
            ExportFormat::Rojo {
                output,
                project,
                watch,
                compact,
                check,
            } => commands::export::execute_rojo(output, project, watch, !compact, check, json)?,
        },

        Commands::Plugin { action } => match action {
            PluginCommand::Install {
                source,
                plugins_dir,
                force,
            } => commands::plugin::install(source, plugins_dir, force, json)?,
            PluginCommand::Uninstall { plugins_dir } => {
                commands::plugin::uninstall(plugins_dir, json)?
            }
            PluginCommand::Path { plugins_dir } => commands::plugin::print_path(plugins_dir, json)?,
        },

        Commands::Upload {
            file,
            place,
            api_key,
        } => commands::upload::execute(file, place, api_key, json)?,

        Commands::Syncback {
            file,
            project,
            force,
        } => commands::syncback::execute(file, project, force, json)?,

        Commands::Sourcemap {
            file,
            output,
            path,
            project,
            watch,
            pretty,
        } => {
            let out_path = output
                .or(file)
                .unwrap_or_else(|| PathBuf::from("sourcemap.json"));
            commands::sourcemap::execute(out_path, path, project, watch, pretty, json)?;
        }

        Commands::Info {
            version,
            project,
            classes,
            explorer_orders,
            types,
            value_compatibility,
        } => {
            if !version
                && !project
                && !classes
                && !explorer_orders
                && !types
                && !value_compatibility
            {
                return Err(anyhow::anyhow!(
                    "info requires at least one flag: --version, --project, --classes, --explorer-orders, --types, or --value-compatibility"
                ));
            }

            let mut response = serde_json::Map::new();
            if version {
                response.insert(
                    "version".to_string(),
                    serde_json::Value::String(env!("CARGO_PKG_VERSION").to_string()),
                );
            }
            if project {
                let project_dir = rovue_core::diagnostics::resolve_project_dir(None)?;
                response.insert(
                    "project".to_string(),
                    commands::info::project_json(&project_dir)?,
                );
            }
            if value_compatibility {
                response.insert(
                    "valueCompatibility".to_string(),
                    rovue_core::reflection::ReflectionEngine::audit_value_compatibility()?,
                );
            }
            if types {
                response.insert(
                    "types".to_string(),
                    rovue_core::studio_catalog::StudioCatalog::active().type_inventory(),
                );
            }
            if classes {
                response.insert(
                    "classes".to_string(),
                    serde_json::to_value(
                        rovue_core::reflection::ReflectionEngine::get_creatable_classes()?,
                    )?,
                );
            }
            if explorer_orders {
                response.insert(
                    "explorerOrders".to_string(),
                    serde_json::to_value(
                        rovue_core::reflection::ReflectionEngine::all_explorer_orders(),
                    )?,
                );
            }

            if json {
                println!("{}", serde_json::Value::Object(response));
            } else {
                let only_version = version
                    && !project
                    && !classes
                    && !explorer_orders
                    && !types
                    && !value_compatibility;
                let only_project = project
                    && !version
                    && !classes
                    && !explorer_orders
                    && !types
                    && !value_compatibility;
                let only_classes =
                    classes && !project && !explorer_orders && !types && !value_compatibility;
                let only_explorer_orders =
                    explorer_orders && !project && !classes && !types && !value_compatibility;
                let only_types =
                    types && !project && !classes && !explorer_orders && !value_compatibility;

                if only_version {
                    println!("rovue {}", env!("CARGO_PKG_VERSION"));
                }
                if project {
                    let info = &response["project"];
                    println!("Project: {}", info["name"].as_str().unwrap_or("Rovue"));
                    println!("Directory: {}", info["dir"].as_str().unwrap_or(""));
                    println!("Root: {}", info["root"].as_str().unwrap_or("src"));
                    println!("Port: {}", info["port"].as_u64().unwrap_or(7683));
                    println!("Mode: {}", info["mode"].as_str().unwrap_or("bidirectional"));
                    if let Some(roots) = info["roots"].as_array() {
                        println!("Roots: {}", roots.len());
                        for root in roots {
                            println!(
                                "  {} -> {}",
                                root["displayName"].as_str().unwrap_or(""),
                                root["target"].as_str().unwrap_or("")
                            );
                        }
                    }
                }
                if only_project {
                    return Ok(());
                }
                if version && !only_version {
                    println!("Version: {}", env!("CARGO_PKG_VERSION"));
                }
                if types && !only_types {
                    if let Some(items) = response["types"].as_array() {
                        println!("Property types: {}", items.len());
                    }
                }
                if classes && !only_classes {
                    if let Some(items) = response["classes"].as_array() {
                        println!("Creatable classes: {}", items.len());
                    }
                }
                if explorer_orders && !only_explorer_orders {
                    println!(
                        "Explorer orders: {}",
                        response["explorerOrders"]
                            .as_object()
                            .map_or(0, serde_json::Map::len)
                    );
                }
                if value_compatibility {
                    let audit = &response["valueCompatibility"];
                    println!(
                        "Value audit: {} classes, {} properties, {} raw-debug issue(s)",
                        audit["classes"],
                        audit["properties"],
                        audit["issues"].as_array().map_or(0, Vec::len)
                    );
                    // The two versions are shown by generation (the second
                    // component): that is the part a default actually belongs
                    // to, and the part a conflict report is meaningful at.
                    let database_version = audit["databaseVersion"].as_str().unwrap_or("unknown");
                    let capture_version =
                        audit["captureStudioVersion"].as_str().unwrap_or("unknown");
                    let conflicts = audit["defaultConflictsTotal"].as_u64().unwrap_or(0);
                    println!(
                        "defaults: db roblox-{} vs capture {} — {} conflict(s) (full list with --json)",
                        generation_label(database_version),
                        generation_label(capture_version),
                        conflicts
                    );
                }
                if only_classes {
                    for class_name in response["classes"].as_array().into_iter().flatten() {
                        println!("{}", class_name.as_str().unwrap_or_default());
                    }
                } else if only_explorer_orders {
                    if let Some(orders) = response["explorerOrders"].as_object() {
                        for (class_name, order) in orders {
                            println!("{class_name} {order}");
                        }
                    }
                } else if only_types {
                    for entry in response["types"].as_array().into_iter().flatten() {
                        println!(
                            "{}/{} -> {} [{}]{} ({}/{} visible, {})",
                            entry["scriptType"].as_str().unwrap_or("nil"),
                            entry["engineType"].as_str().unwrap_or("nil"),
                            entry["type"].as_str().unwrap_or("?"),
                            entry["editor"].as_str().unwrap_or("?"),
                            if entry["roundTrippable"].as_bool() == Some(false) {
                                " read-only"
                            } else {
                                ""
                            },
                            entry["visible"].as_u64().unwrap_or(0),
                            entry["rows"].as_u64().unwrap_or(0),
                            entry["examples"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(|example| example.as_str())
                                .take(2)
                                .collect::<Vec<_>>()
                                .join(", "),
                        );
                    }
                }
            }
        }

        Commands::Mk {
            class_name,
            mut path,
            template,
            force,
            mut props,
        } => {
            if let Some(ref p) = path {
                let p_str = p.to_string_lossy();
                if p_str.starts_with('-') {
                    props.insert(0, p_str.to_string());
                    path = None;
                }
            }
            let parsed = args::ParsedSetArgs::parse(props, force);
            commands::mk::execute(
                class_name,
                path,
                template,
                parsed.force,
                parsed.properties,
                json,
            )?;
        }

        Commands::Rm {
            path,
            force,
            dry_run,
        } => commands::rm::execute(path, force, dry_run, json)?,

        Commands::Mv { src, dst, force } => commands::mv::execute(src, dst, force, json)?,

        Commands::Cp {
            src,
            dst,
            force,
            name,
        } => commands::cp::execute(src, dst, force, name, json)?,

        Commands::Ls {
            path,
            path_flag,
            long,
            all,
            show_class,
        } => {
            let target_path = path_flag.or(path);
            commands::ls::execute(target_path, long, all, show_class, json)?;
        }

        Commands::Tree {
            path,
            path_flag,
            depth,
            show_class,
            all,
        } => {
            let target_path = path_flag.or(path);
            commands::tree::execute(target_path, depth, show_class, all, json)?;
        }

        Commands::Set {
            path,
            file,
            force,
            raw,
            props,
        } => {
            let parsed = args::ParsedSetArgs::parse(props, force);
            commands::set::execute(
                path,
                file,
                parsed.force,
                raw,
                parsed.properties,
                parsed.attributes,
                parsed.tags,
                json,
            )?;
        }

        Commands::Get {
            path,
            schema,
            all,
            serialization_aliases,
            yaml,
            extra_args,
        } => commands::get::execute(
            path,
            schema,
            all,
            serialization_aliases,
            yaml,
            extra_args,
            json,
        )?,

        Commands::Reset { path, properties } => commands::reset::execute(path, properties, json)?,

        Commands::Check { path, strict, ci } => commands::check::execute(path, strict, ci, json)?,

        Commands::Doctor { path } => commands::doctor::execute(path, json)?,

        Commands::Completions { shell } => commands::completions::execute(&shell)?,

        Commands::Schema {
            config,
            meta,
            meta_file,
            output,
        } => commands::schema::execute(config, meta, meta_file, output, json)?,

        Commands::Fmt { path, check } => commands::fmt::execute(path, check, json)?,

        Commands::Clean { path, check } => commands::clean::execute(path, check, json)?,

        Commands::Sync {
            direction,
            port,
            no_strip_defaults,
        } => {
            commands::sync::execute(&direction, port, no_strip_defaults, json).await?;
        }

        Commands::Push {
            port,
            no_strip_defaults,
        } => {
            commands::push::execute(port, no_strip_defaults, json).await?;
        }

        Commands::Pull {
            port,
            no_strip_defaults,
        } => {
            commands::pull::execute(port, no_strip_defaults, json).await?;
        }

        Commands::Defaults { import } => commands::defaults::execute(import, json)?,

        Commands::Test {
            timeout,
            keep_fixture,
            suite,
            cleanup_only,
            verbose,
        } => {
            commands::test::execute(json, timeout, keep_fixture, suite, cleanup_only, verbose)
                .await?;
        }
    }

    Ok(())
}

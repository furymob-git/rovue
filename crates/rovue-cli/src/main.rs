use anyhow::Result;
use clap::{Parser, Subcommand};
use colored::Colorize;
use rovue_core::config::SyncMode;
use std::path::PathBuf;

mod commands;

#[derive(Parser, Debug)]
#[command(
    name = "rovue",
    author = "furymob-git",
    version = "0.1.0",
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
}

#[derive(Subcommand, Debug)]
pub enum Commands {
    #[command(alias = "new", about = "Initialize a new Rovue project")]
    Init {
        #[arg(help = "Project directory name")]
        name: String,

        #[arg(short, long, help = "Template type (default, minimal, plugin, model)")]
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
            short,
            long,
            help = "Override sync direction mode (bidirectional, toStudio, toDisk, manual)"
        )]
        mode: Option<SyncMode>,

        #[arg(long, help = "Disable automatic sourcemap generation")]
        no_sourcemap: bool,

        #[arg(short, long, help = "Enable verbose debug logs")]
        verbose: bool,
    },

    #[command(about = "Build place file (.rbxl) or model file (.rbxm)")]
    Build {
        #[arg(help = "Output target file path")]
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

        #[arg(short, long, help = "Minify output Luau code")]
        minify: bool,
    },

    #[command(about = "Import an existing project into Rovue")]
    Import {
        #[command(subcommand)]
        format: ImportFormat,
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

        #[arg(short, long, help = "Source directory path (default: src)")]
        path: Option<PathBuf>,

        #[arg(
            short,
            long,
            help = "Watch for changes and update sourcemap continuously"
        )]
        watch: bool,

        #[arg(long, help = "Pretty print JSON output (default: minified)")]
        pretty: bool,

        #[arg(long, help = "Include non-strict mode warning details")]
        non_strict: bool,
    },

    #[command(about = "Get reflection information for editor integrations")]
    Info {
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
            help = "Initial properties (e.g. --Name YAY --Parent src --Source code)"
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

        #[arg(short, long, help = "Load properties from external YAML file")]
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
            help = "Properties to set (e.g. --Name YAY or --RunContext Server)"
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

        #[arg(short, long, help = "Display complete meta.yaml including metadata")]
        all: bool,

        #[arg(long, help = "Output as YAML format")]
        yaml: bool,

        #[arg(
            allow_hyphen_values = true,
            trailing_var_arg = true,
            help = "Properties to query (e.g. --RunContext or Context)"
        )]
        extra_args: Vec<String>,
    },

    #[command(about = "Reset properties in meta.yaml back to Roblox defaults")]
    Reset {
        #[arg(help = "Target instance path")]
        path: PathBuf,

        #[arg(required = true, help = "Property names to reset")]
        properties: Vec<String>,
    },

    #[command(about = "Validate and format meta.yaml files")]
    Fmt {
        #[arg(help = "Target path (default: .)")]
        path: Option<PathBuf>,

        #[arg(long, help = "Check formatting without modifying files")]
        check: bool,
    },

    #[command(about = "Trigger push message to Roblox Studio")]
    Push {
        #[arg(short, long, help = "Custom push message")]
        message: Option<String>,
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

#[tokio::main]
async fn main() {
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

async fn run(cli: Cli, json: bool) -> Result<()> {
    match cli.command {
        Commands::Init { name, template } => {
            let p = Some(PathBuf::from(name.clone()));
            commands::init::execute(p, Some(name), false, false, template, json)?;
        }

        Commands::Serve {
            port,
            address,
            watch_dir,
            mode,
            no_sourcemap,
            verbose,
        } => {
            let p = port.unwrap_or(7683);
            let addr = address.unwrap_or_else(|| "127.0.0.1".to_string());
            let dir = watch_dir.unwrap_or_else(|| PathBuf::from("src"));
            commands::serve::execute(p, addr, dir, mode, no_sourcemap, verbose, json).await?;
        }

        Commands::Build {
            file,
            output,
            path,
            target,
            xml,
            minify,
        } => {
            let out = output.or(file);
            let input_path = path.unwrap_or_else(|| PathBuf::from("src"));
            commands::build::execute(out, input_path, target, xml, minify, json)?;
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
        },

        Commands::Sourcemap {
            file,
            output,
            path,
            watch,
            pretty,
            non_strict,
        } => {
            let out_path = output
                .or(file)
                .unwrap_or_else(|| PathBuf::from("sourcemap.json"));
            commands::sourcemap::execute(out_path, path, watch, pretty, non_strict, json)?;
        }

        Commands::Info {
            classes,
            explorer_orders,
            value_compatibility,
        } => {
            if !classes && !explorer_orders && !value_compatibility {
                return Err(anyhow::anyhow!(
                    "info requires at least one flag: --classes, --explorer-orders, or --value-compatibility"
                ));
            }

            let mut response = serde_json::Map::new();
            if value_compatibility {
                response.insert(
                    "valueCompatibility".to_string(),
                    rovue_core::reflection::ReflectionEngine::audit_value_compatibility()?,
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
                let only_classes = classes && !explorer_orders && !value_compatibility;
                let only_explorer_orders = explorer_orders && !classes && !value_compatibility;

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
                }
            }
        }

        Commands::Mk {
            class_name,
            mut path,
            template,
            mut force,
            mut props,
        } => {
            if let Some(ref p) = path {
                let p_str = p.to_string_lossy();
                if p_str.starts_with('-') {
                    props.insert(0, p_str.to_string());
                    path = None;
                }
            }
            let mut parsed_props = Vec::new();
            let mut iter = props.into_iter().peekable();
            while let Some(arg) = iter.next() {
                if arg.eq_ignore_ascii_case("-f") || arg.eq_ignore_ascii_case("--force") {
                    force = true;
                    continue;
                }
                if arg.contains('=') {
                    let mut parts = arg.splitn(2, '=');
                    let k = parts
                        .next()
                        .unwrap_or("")
                        .trim_start_matches('-')
                        .to_string();
                    let v = parts.next().unwrap_or("").to_string();
                    if !k.is_empty() {
                        if k.eq_ignore_ascii_case("force") || k.eq_ignore_ascii_case("f") {
                            force = v.parse().unwrap_or(true);
                        } else {
                            parsed_props.push((k, v));
                        }
                    }
                } else if arg.starts_with('-') {
                    let k = arg.trim_start_matches('-').to_string();
                    let v = if iter
                        .peek()
                        .is_some_and(|next| !next.starts_with('-') && !next.contains('='))
                    {
                        iter.next().unwrap()
                    } else {
                        "true".to_string()
                    };
                    if !k.is_empty() {
                        if k.eq_ignore_ascii_case("force") || k.eq_ignore_ascii_case("f") {
                            force = v.parse().unwrap_or(true);
                        } else {
                            parsed_props.push((k, v));
                        }
                    }
                }
            }
            commands::mk::execute(class_name, path, template, force, parsed_props, json)?;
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
            mut force,
            raw,
            props,
        } => {
            let mut parsed_props = Vec::new();
            let mut iter = props.into_iter().peekable();
            while let Some(arg) = iter.next() {
                if arg.eq_ignore_ascii_case("-f") || arg.eq_ignore_ascii_case("--force") {
                    force = true;
                    continue;
                }
                if arg.contains('=') {
                    let mut parts = arg.splitn(2, '=');
                    let k = parts
                        .next()
                        .unwrap_or("")
                        .trim_start_matches('-')
                        .to_string();
                    let v = parts.next().unwrap_or("").to_string();
                    if !k.is_empty() {
                        if k.eq_ignore_ascii_case("force") || k.eq_ignore_ascii_case("f") {
                            force = v.parse().unwrap_or(true);
                        } else {
                            parsed_props.push((k, v));
                        }
                    }
                } else if arg.starts_with('-') {
                    let k = arg.trim_start_matches('-').to_string();
                    let v = if iter
                        .peek()
                        .is_some_and(|next| !next.starts_with('-') && !next.contains('='))
                    {
                        iter.next().unwrap()
                    } else {
                        "true".to_string()
                    };
                    if !k.is_empty() {
                        if k.eq_ignore_ascii_case("force") || k.eq_ignore_ascii_case("f") {
                            force = v.parse().unwrap_or(true);
                        } else {
                            parsed_props.push((k, v));
                        }
                    }
                }
            }
            commands::set::execute(path, file, force, raw, parsed_props, json)?;
        }

        Commands::Get {
            path,
            schema,
            all,
            yaml,
            extra_args,
        } => commands::get::execute(path, schema, all, yaml, extra_args, json)?,

        Commands::Reset { path, properties } => commands::reset::execute(path, properties, json)?,

        Commands::Fmt { path, check } => commands::fmt::execute(path, check, json)?,

        Commands::Push { message } => commands::push::execute(message, json)?,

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

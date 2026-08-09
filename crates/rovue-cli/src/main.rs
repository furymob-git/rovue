use anyhow::Result;
use clap::{Parser, Subcommand};
use colored::Colorize;
use rovue_core::config::SyncMode;
use std::path::PathBuf;

mod commands;

#[derive(Parser)]
#[command(
    name = "rovue",
    author = "Rovue Contributors",
    version,
    about = "Modern, high-performance Roblox filesystem sync tool",
    long_about = "Rovue synchronizes Roblox Studio places with local disk files using minimal YAML metadata and WebSockets."
)]
struct Cli {
    #[arg(short, long, help = "Output response format as JSON")]
    json: bool,

    #[arg(short, long, help = "Silence non-essential output logs")]
    quiet: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    #[command(about = "Initialize a new Rovue project in current directory")]
    Init {
        #[arg(help = "Target directory (default: current directory)")]
        path: Option<PathBuf>,

        #[arg(short, long, help = "Project folder name")]
        name: Option<String>,

        #[arg(short, long, help = "Overwrite existing configuration file")]
        force: bool,

        #[arg(long, help = "Skip git repository initialization")]
        no_git: bool,

        #[arg(short, long, help = "Template type (default, place, plugin)")]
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

        #[arg(short, long, help = "Override sync direction mode (bidirectional, toStudio, toDisk, manual)")]
        mode: Option<SyncMode>,

        #[arg(long, help = "Disable automatic sourcemap generation")]
        no_sourcemap: bool,

        #[arg(short, long, help = "Enable verbose debug logs")]
        verbose: bool,
    },

    #[command(about = "Build place file (.rbxl) or model file (.rbxm)")]
    Build {
        #[arg(help = "Output target file path")]
        output: Option<PathBuf>,

        #[arg(short, long, help = "Input root folder (default: src)")]
        path: Option<PathBuf>,

        #[arg(short, long, help = "Target build profile")]
        target: Option<String>,

        #[arg(short, long, help = "Minify output binary/xml")]
        minify: bool,
    },

    #[command(about = "Generate Rojo-compatible sourcemap.json")]
    Sourcemap {
        #[arg(help = "Output path (default: sourcemap.json)")]
        output: Option<PathBuf>,

        #[arg(short, long, help = "Keep process open and watch filesystem")]
        watch: bool,

        #[arg(long, help = "Include unresolved files")]
        non_strict: bool,
    },

    #[command(alias = "create", about = "Create a new Roblox instance folder")]
    Mk {
        #[arg(help = "Roblox ClassName (e.g. Script, Folder, Part)")]
        class_name: String,

        #[arg(allow_hyphen_values = true, help = "Target directory path or parent folder path")]
        path: Option<PathBuf>,

        #[arg(short, long, help = "Code template type (default, module, server, client)")]
        template: Option<String>,

        #[arg(allow_hyphen_values = true, trailing_var_arg = true, help = "Initial properties (e.g. --Name YAY --Parent src --Source code)")]
        props: Vec<String>,
    },

    #[command(alias = "del", about = "Delete an instance directory")]
    Rm {
        #[arg(help = "Path of the instance to delete")]
        path: PathBuf,

        #[arg(short, long, help = "Delete without prompt confirmation")]
        force: bool,

        #[arg(long, help = "Display actions without deleting files")]
        dry_run: bool,
    },

    #[command(alias = "ren", about = "Move or rename an instance")]
    Mv {
        #[arg(help = "Source instance path")]
        src: PathBuf,

        #[arg(help = "Destination path or new name")]
        dst: PathBuf,

        #[arg(short, long, help = "Force overwrite if destination exists")]
        force: bool,
    },

    #[command(alias = "clone", about = "Copy an instance")]
    Cp {
        #[arg(help = "Source instance path")]
        src: PathBuf,

        #[arg(help = "Destination directory path")]
        dst: PathBuf,

        #[arg(short, long, help = "Force overwrite if destination exists")]
        force: bool,

        #[arg(short, long, help = "Automatically rename copied instance")]
        name: Option<String>,
    },

    #[command(alias = "dir", about = "List children of an instance")]
    Ls {
        #[arg(help = "Parent path to list children (default: src)")]
        path: Option<PathBuf>,

        #[arg(short, long, help = "Display detailed listing")]
        long: bool,

        #[arg(short, long, help = "Include hidden system files")]
        all: bool,
    },

    #[command(alias = "t", about = "Render directory tree layout")]
    Tree {
        #[arg(help = "Root tree path (default: src)")]
        path: Option<PathBuf>,

        #[arg(short, long, help = "Max subfolder depth to display")]
        depth: Option<usize>,

        #[arg(short = 'c', long, help = "Display [ClassName] next to instance names")]
        show_class: bool,
    },

    #[command(alias = "s", about = "Set properties in meta.yaml")]
    Set {
        #[arg(help = "Target instance path")]
        path: PathBuf,

        #[arg(short, long, help = "Apply properties from YAML/JSON file")]
        file: Option<PathBuf>,

        #[arg(long, help = "Force raw string storage without conversion")]
        raw: bool,

        #[arg(allow_hyphen_values = true, trailing_var_arg = true, help = "KEY=VALUE or --Property value arguments")]
        props: Vec<String>,
    },

    #[command(alias = "g", about = "Get property metadata from meta.yaml")]
    Get {
        #[arg(help = "Target instance path")]
        path: PathBuf,

        #[arg(short, long, help = "Display complete reflection schema with edited flags")]
        schema: bool,

        #[arg(short, long, help = "Display complete meta.yaml including metadata")]
        all: bool,

        #[arg(long, help = "Output as YAML format")]
        yaml: bool,

        #[arg(allow_hyphen_values = true, trailing_var_arg = true, help = "Properties to query (e.g. --RunContext or Context)")]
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

    #[command(about = "Execute automated test suite in Roblox Studio")]
    Test {},
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let json = cli.json;

    match cli.command {
        Commands::Init {
            path,
            name,
            force,
            no_git,
            template,
        } => commands::init::execute(path, name, force, no_git, template, json)?,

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
            output,
            path,
            target,
            minify,
        } => {
            let input_path = path.unwrap_or_else(|| PathBuf::from("src"));
            commands::build::execute(output, input_path, target, minify, json)?;
        }

        Commands::Sourcemap {
            output,
            watch,
            non_strict,
        } => {
            let out_path = output.unwrap_or_else(|| PathBuf::from("sourcemap.json"));
            commands::sourcemap::execute(out_path, watch, non_strict, json)?;
        }

        Commands::Mk {
            class_name,
            mut path,
            template,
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
                if arg.contains('=') {
                    let mut parts = arg.splitn(2, '=');
                    let k = parts.next().unwrap_or("").trim_start_matches('-').to_string();
                    let v = parts.next().unwrap_or("").to_string();
                    if !k.is_empty() {
                        parsed_props.push((k, v));
                    }
                } else if arg.starts_with('-') {
                    let k = arg.trim_start_matches('-').to_string();
                    let v = if iter.peek().map_or(false, |next| !next.starts_with('-') && !next.contains('=')) {
                        iter.next().unwrap()
                    } else {
                        "true".to_string()
                    };
                    if !k.is_empty() {
                        parsed_props.push((k, v));
                    }
                }
            }
            commands::mk::execute(class_name, path, template, parsed_props, json)?;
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

        Commands::Ls { path, long, all } => commands::ls::execute(path, long, all, json)?,

        Commands::Tree {
            path,
            depth,
            show_class,
        } => commands::tree::execute(path, depth, show_class, json)?,

        Commands::Set {
            path,
            file,
            raw,
            props,
        } => {
            let mut parsed_props = Vec::new();
            let mut iter = props.into_iter().peekable();
            while let Some(arg) = iter.next() {
                if arg.contains('=') {
                    let mut parts = arg.splitn(2, '=');
                    let k = parts.next().unwrap_or("").trim_start_matches('-').to_string();
                    let v = parts.next().unwrap_or("").to_string();
                    if !k.is_empty() {
                        parsed_props.push((k, v));
                    }
                } else if arg.starts_with('-') {
                    let k = arg.trim_start_matches('-').to_string();
                    let v = if iter.peek().map_or(false, |next| !next.starts_with('-') && !next.contains('=')) {
                        iter.next().unwrap()
                    } else {
                        "true".to_string()
                    };
                    if !k.is_empty() {
                        parsed_props.push((k, v));
                    }
                }
            }
            commands::set::execute(path, file, raw, parsed_props, json)?;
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

        Commands::Test {} => commands::test::execute(json)?,
    }

    Ok(())
}

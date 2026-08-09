mod commands;

use anyhow::Result;
use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "rovue",
    author,
    version,
    about = "High-performance Roblox Studio synchronization engine & CLI manager"
)]
struct Cli {
    #[arg(global = true, long, help = "Output raw JSON format")]
    json: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    #[command(alias = "in", about = "Initialize a new Rovue project")]
    Init {
        #[arg(help = "Directory to initialize project in")]
        path: Option<PathBuf>,

        #[arg(short, long, help = "Custom project name")]
        name: Option<String>,

        #[arg(short, long, help = "Force overwrite if project exists")]
        force: bool,

        #[arg(long, help = "Skip creating Git repository and .gitignore")]
        no_git: bool,

        #[arg(short, long, help = "Template type (default, minimal)")]
        template: Option<String>,
    },

    #[command(alias = "up", alias = "s", about = "Start real-time WebSocket sync server")]
    Serve {
        #[arg(short, long, default_value_t = 7683, help = "Port to listen on")]
        port: u16,

        #[arg(short, long, default_value = "127.0.0.1", help = "IP address to listen on")]
        address: String,

        #[arg(short, long, default_value = "src", help = "Source directory to observe")]
        watch_dir: PathBuf,

        #[arg(long, help = "Disable automatic sourcemap update")]
        no_sourcemap: bool,

        #[arg(short, long, help = "Enable verbose WebSocket logging")]
        verbose: bool,
    },

    #[command(alias = "b", about = "Compile local tree into .rbxl or .rbxm file")]
    Build {
        #[arg(short, long, help = "Output file path (.rbxl or .rbxm)")]
        output: Option<PathBuf>,

        #[arg(short, long, default_value = "src", help = "Source directory to compile")]
        path: PathBuf,

        #[arg(short, long, help = "Forced target type (place, model)")]
        target: Option<String>,

        #[arg(long, help = "Minify Luau code during build")]
        minify: bool,
    },

    #[command(alias = "sm", about = "Generate or update sourcemap.json")]
    Sourcemap {
        #[arg(short, long, default_value = "sourcemap.json", help = "Output filename")]
        output: PathBuf,

        #[arg(short, long, help = "Keep process open and watch filesystem")]
        watch: bool,

        #[arg(long, help = "Include unresolved files")]
        non_strict: bool,
    },

    #[command(alias = "create", about = "Create a new Roblox instance folder")]
    Mk {
        #[arg(help = "Roblox ClassName (e.g. Script, Folder, Part)")]
        class_name: String,

        #[arg(short, long, help = "Instance name (default: ClassName)")]
        name: Option<String>,

        #[arg(short, long, default_value = "src", help = "Parent folder path")]
        path: PathBuf,

        #[arg(short, long, help = "Code template type (default, module, server, client)")]
        template: Option<String>,

        #[arg(long = "prop", help = "Initial property KEY=VALUE (repeatable)")]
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

        #[arg(last = true, help = "KEY=VALUE property arguments")]
        props: Vec<String>,
    },

    #[command(alias = "g", about = "Get property metadata from meta.yaml")]
    Get {
        #[arg(help = "Target instance path")]
        path: PathBuf,

        #[arg(short, long, help = "Specific property key to inspect")]
        property: Option<String>,

        #[arg(short, long, help = "Display complete reflection schema with edited flags")]
        schema: bool,

        #[arg(short, long, help = "Display complete meta.yaml including metadata")]
        all: bool,

        #[arg(long, help = "Output as YAML format")]
        yaml: bool,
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
            no_sourcemap,
            verbose,
        } => commands::serve::execute(port, address, watch_dir, no_sourcemap, verbose, json).await?,

        Commands::Build {
            output,
            path,
            target,
            minify,
        } => commands::build::execute(output, path, target, minify, json)?,

        Commands::Sourcemap {
            output,
            watch,
            non_strict,
        } => commands::sourcemap::execute(output, watch, non_strict, json)?,

        Commands::Mk {
            class_name,
            name,
            path,
            template,
            props,
        } => commands::mk::execute(class_name, name, path, template, props, json)?,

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
            let parsed_props = props
                .into_iter()
                .filter_map(|s| {
                    let mut parts = s.splitn(2, '=');
                    Some((parts.next()?.to_string(), parts.next()?.to_string()))
                })
                .collect();
            commands::set::execute(path, file, raw, parsed_props, json)?;
        }

        Commands::Get {
            path,
            property,
            schema,
            all,
            yaml,
        } => commands::get::execute(path, property, schema, all, yaml, json)?,

        Commands::Reset { path, properties } => commands::reset::execute(path, properties, json)?,

        Commands::Fmt { path, check } => commands::fmt::execute(path, check, json)?,

        Commands::Push { message } => commands::push::execute(message, json)?,

        Commands::Test {} => commands::test::execute(json)?,
    }

    Ok(())
}

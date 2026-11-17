# Rovue

<p>
  <a href="https://github.com/furymob-git/rovue/actions/workflows/ci.yml"><img src="https://github.com/furymob-git/rovue/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="License"></a>
</p>

Rovue keeps a Roblox place in sync between Roblox Studio and a plain directory
tree on disk. Every instance is a folder with a `meta.yaml` and, for scripts,
an `init.luau`, so the project can live in Git and be edited with ordinary
tools.

Rovue is early-stage software. The `0.x` releases may change the file format,
the protocol, or CLI flags.

## Features

- **Two-way sync** between disk and Studio, with a filesystem watcher, echo
  suppression, reconnect handling and configurable conflict policies.
- **Readable project tree** made of folders, `meta.yaml` and `init.luau`.
- **Reflection-aware properties**: every property type Studio shows has an
  editor, a parsed value and a round-trip verdict. Types `rbx-dom` cannot store
  are shown read-only instead of disappearing on the next build.
- **Attributes, tags, scripts and instance references** are preserved in both
  directions.
- **Builds** `.rbxl`, `.rbxlx`, `.rbxm` and `.rbxmx` files from the project,
  with `--watch` for repeated builds. Builds follow `tree:` rules, so they put
  instances exactly where Studio receives them.
- **Builds model files**: a `.rbxm`, `.rbxmx` or Rojo `*.model.json` in the tree
  becomes an instance named after the file, which is how Tarmac output reaches a
  place.
- **Imports** Rojo projects (including nested `default.project.json` files from
  Wally packages) and binary or XML models into a new Rovue project.
- **Speaks Rojo to the rest of the ecosystem**: `rovue sourcemap` emits the
  `DataModel`-rooted sourcemap luau-lsp and `wally-package-types` expect, and
  `rovue export rojo` writes a `default.project.json` projection for
  `roblox-ts` and `wally publish`.
- **Studio plugin** with a panel, push/pull, a diff window, theme support and a
  guard that keeps only one copy running. `rovue plugin install` builds it and
  drops it in Studio's Plugins folder.
- **Publishes** a built place with `rovue upload` and the Open Cloud API.
- **VS Code extension** with an explorer, a property panel for every Studio
  property type, filtering, multi-selection editing, project discovery and
  server lifecycle controls.
- **Neovim extension** with a Vim-native explorer, direct editing of
  `init.luau` and `meta.yaml`, component cycling and CLI-backed project
  actions.
- **CLI toolbox** for creating and editing instances, validation, shell
  completions, sourcemaps and machine-readable output.
- **Engine-captured property defaults**, cached once per machine so schemas
  stay correct with Studio closed.
- **End-to-end test suites** that run through a connected Studio plugin.

## Installation

### From a release

Download the archive for your platform from
[Releases](https://github.com/furymob-git/rovue/releases). A release contains
the CLI archives, the Studio plugin (`.rbxm`), the VS Code extension (`.vsix`)
and the Neovim plugin (`rovue-<tag>-nvim.tar.gz`).

The VS Code extension can install the CLI and the Studio plugin for you. Open a
folder containing `rovue.yaml`, then use the **Rovue: Setup** view. A `rovue`
found on `PATH`, a `rovue.executablePath` setting, or a `target/release` build
always takes precedence over the managed copy.

### With Rokit

[Rokit](https://github.com/rojo-rbx/rokit) can manage the CLI the same way it
manages Rojo, Wally or Lune:

```bash
rokit add furymob-git/rovue
```

The release archives are named `rovue-<tag>-cli-<platform>.<ext>` for
`windows-x64`, `linux-x64`, `macos-x64` and `macos-arm64`, which is what Rokit's
GitHub source reads to pick the right download. `rokit install` then restores
the pinned version on a fresh clone, and Studio tooling sees `rovue` on the
toolchain `PATH` like any other tool.

### From source

One script builds the CLI and offers the optional install steps (CLI, Studio
plugin, VS Code extension, Neovim plugin):

```bash
bash scripts/install.sh    # Linux, macOS, WSL
scripts\install.bat        # Windows
```

Building by hand is also supported:

```bash
cargo build --release --package rovue-cli
```

The CLI binary is written to `target/release/`. See
[`scripts/README.md`](scripts/README.md) for what the install scripts do.

## Quick start

```bash
rovue init MyGame
cd MyGame
rovue serve
```

`rovue init` without a name writes `rovue.yaml` in the current directory without
a project name, and the folder name becomes the project name. Pass a name to
create the folder as well.

Install the Studio plugin (see [Roblox Studio](#roblox-studio)) and start
Studio. Connect the **Rovue** panel to the server (default
`ws://127.0.0.1:7683`). Use `rovue serve --verbose` when you need diagnostic
logs.

The default server settings are:

| Setting | Default |
|---|---|
| Address | `127.0.0.1` |
| Port | `7683` |
| Watched directory | `src` |
| Sync mode | `bidirectional` |

## Project format

```text
MyGame/
├── rovue.yaml
└── src/
    ├── meta.yaml
    ├── Shared/
    │   ├── meta.yaml
    │   └── Utils/
    │       ├── meta.yaml
    │       └── init.luau
    └── Server/
        ├── meta.yaml
        └── Main/
            ├── meta.yaml
            └── init.luau
```

### `rovue.yaml`

```yaml
name: MyGame
version: 0.0.0

root: src

tree:
  - name: Shared
    src: src/Shared
    target: game.ReplicatedStorage.Shared
  - name: Server
    src: src/Server
    target: game.ServerScriptService
```

`root` is the watched directory and defaults to `src`. `tree` maps source
folders to Roblox dot paths; `src` may be omitted to map the root itself.

Optional keys:

- `mode`: `bidirectional` (default), `toStudio`, `toDisk` or `manual`.
- `priority`: `ask` (default), `disk` or `studio`, used when Studio connects.
- `port`, `place_id`, `watch.debounce`, `watch.ignore`, `rules`,
  `sync_roots`, `reconcile`.
- `defaults.strip` (default `true`): remove properties whose value is exactly
  the captured Roblox default when a `meta.yaml` is saved or `rovue clean` runs.
- `defaults.onSync` (default `true`): run the same cleanup at `serve` startup
  and around `push`/`pull`.

```yaml
defaults:
  strip: true
  onSync: true
```

The cleanup only acts on a capture taken from Studio: Rovue never guesses a
default from its bundled reflection table, so without a capture no value is
removed. `rovue clean --check` reports drift for CI, `rovue clean` removes it,
and `--no-strip-defaults` opts a single `serve`/`push`/`pull` run out.

`rules` adds per-path overrides for mode, ownership and ignored files. `rovue
check` validates the file, `rovue schema --config` prints its JSON Schema, and
`rovue fmt` formats `meta.yaml` files.

### `depth`, `models` and packed instances

`depth` limits how many descendant levels a rule manages. `0` is the instance
itself, `1` its direct children, and `all` (the default) the whole subtree.
Anything below the limit is never created, deleted or reported — it belongs to
someone else.

`models` chooses how an instance is stored. Models are enabled by default with
`format: rbxm` and `write: live`; `models: false` refuses packed files for that
scope. A model is one folder holding `pack.rbxm` (or `pack.rbxmx`):

```text
src/
└── Workspace/
    └── Terrain/
        └── pack.rbxm     # the whole Terrain instance and its subtree
```

The file is the instance: class, name, properties, attributes, tags, scripts and
children. The folder name is the instance name in the DataModel, and the folder
contains nothing else. Model-backed instances are atomic, so `depth` never
splits one open.

```yaml
models: rbxmx                 # shorthand: text format, live writes
models: false                 # refuse pack files in this scope

# or the full block, globally, on a tree entry, or on a path rule
models:
  format: rbxm                # used for new files; an existing pack keeps its extension
  write: live                 # live | onPull | never

tree:
  - src: src/World
    target: game.Workspace.World
    depth: 1
    models: rbxmx
```

- `live` rewrites the pack file as Studio changes arrive (debounced).
- `onPull` only writes on an explicit `rovue pull` (or `mode: toDisk`).
- `never` makes the model a read-only source for Studio.

Convert between the two layouts with:

```bash
rovue pack src/Workspace/Terrain --format rbxm   # folder -> pack.rbxm
rovue unpack src/Workspace/Terrain               # pack.rbxm -> folders
```

A packed folder holds only the file, so both commands refuse a folder with
anything beside it: packing would discard that content, and unpacking would
write numbered duplicates (`Grip-1`) instead of the instance. `rovue check`
reports such leftovers. A pack file rewritten by another tool is pushed to
Studio while `rovue serve` is running.

`rovue pack --depth 0` captures only the instance itself. `rovue check` reports
a pack file in a `models: false` scope, both extensions in one folder, an
unreadable model, extra content beside the pack, and a file deeper than the
rule's `depth`.

### `meta.yaml`

```yaml
ClassName: Part
Properties:
  Anchored: true
  Size: 10, 1, 10
Attributes:
  GameplayRole: Spawn
Tags:
  - MapPart
```

`Properties` only contains values that differ from a fresh instance of the
class. An absent property means "the default", and a property set back to its
default leaves the file. Defaults come from a capture of the running engine
(`rovue defaults`), not from a hardcoded table, so a value the engine cannot
confirm is kept instead of being dropped.

`Name` is written only when the folder cannot spell the Roblox name. Roblox
allows duplicate sibling names, so duplicate instances get numbered storage
folders while keeping their real name:

```text
Map/
├── Tower-1/            # ClassName: Folder, Name: Tower
└── Tower-2/            # ClassName: Folder, Name: Tower
```

When one duplicate remains, its folder returns to `Tower` and `Name` is removed.
A name that is unsafe on disk keeps its override, for example `A/B` is stored
as `A_B/` with `Name: A/B`.

Property values cover every type Studio's Properties panel shows, including
enums, references, content URIs, colors, sequences, vectors, UDim/UDim2,
CFrames, rectangles, rays, regions, number ranges, physical properties, faces,
axes, BrickColors and fonts. Engine-only families that cannot be stored are
shown read-only. See
[`docs/roblox-compatibility.md`](docs/roblox-compatibility.md) for the full
matrix.

## CLI

Run `rovue --help` or `rovue <command> --help` for every option. Most commands
accept `--json` for machine-readable output.

| Command | Description |
|---|---|
| `init [name]` | Create `rovue.yaml`, and a project folder when a name is given. |
| `serve` | Start the sync server and filesystem watcher. |
| `sync` | Sync once with Studio (`--direction to-studio` or `to-disk`). |
| `push` / `pull` | Send disk to Studio, or bring Studio to disk. |
| `build` | Export `.rbxl`, `.rbxlx`, `.rbxm` or `.rbxmx` (`--target`, `--xml`, `--watch`). |
| `import rojo` | Convert a Rojo project into a Rovue project. |
| `import model` | Convert a `.rbxm` or `.rbxmx` model. |
| `syncback` | Write a `.rbxl`/`.rbxlx` place back into the `tree:` layout (`--force`). |
| `export rojo` | Write the `default.project.json` projection (`--check` for CI). |
| `plugin install` | Build the Studio plugin into Studio's Plugins folder. |
| `upload` | Publish a built place with the Open Cloud API. |
| `mk` | Create an instance folder with `meta.yaml`. |
| `rm` | Delete an instance folder. |
| `cp` | Copy an instance folder. |
| `mv` | Move or rename an instance folder. |
| `ls` | List child instances. |
| `tree` | Print the instance hierarchy. |
| `set` | Set properties in `meta.yaml`. |
| `get` | Read metadata, or print a reflection schema. |
| `reset` | Remove properties and restore defaults, or drop attributes/tags. |
| `fmt` | Validate and format `meta.yaml` files. |
| `check` | Validate `rovue.yaml` and `meta.yaml` without Studio. |
| `doctor` | Print a read-only environment and project report. |
| `schema` | Print the JSON Schema for `rovue.yaml` or a class `meta.yaml`. |
| `info` | Reflection data, value compatibility and property-type coverage. |
| `defaults` | Report the captured engine defaults, or import a capture. |
| `sourcemap` | Generate `sourcemap.json` for Luau LSP. || `completions` | Generate a shell completion script. |
| `test` | Run the end-to-end suites through the connected Studio plugin. |

Examples:

```bash
rovue tree src --show-class
rovue info --project
rovue get src/Shared --schema
rovue set src/Spawn --Anchored true --Color "#00FF00"
rovue build --path src --output build/MyGame.rbxl --target place
rovue build packages/plugin --target model   # build a project in another directory
rovue check
rovue test --suite advanced-types
```

`rovue get <path> --schema` prints the rows Studio's Properties panel shows, in
General-tab order. Add `--all` for the flat All-tab list, or
`--serialization-aliases` for rbx-dom's XML alias spellings.

`rovue info --types` lists every property type with its editor and round-trip
support. `rovue info --value-compatibility` audits reflected defaults against
the editor.

### Replacing Rojo

Rovue owns the project, and generates the Rojo artifacts other tools still
expect. Nothing in `default.project.json` or `sourcemap.json` is source: both
are regenerated and belong in `.gitignore`.

```bash
rovue serve                     # watches the project and keeps sourcemap.json fresh
rovue sourcemap --pretty        # or write it once
rovue export rojo               # default.project.json for roblox-ts and Wally
rovue export rojo --check       # CI: fail when the projection drifted
```

- **luau-lsp** reads `sourcemap.json`. The root is a `DataModel`, so `game.*`
  and the services resolve; `tree:` rules decide where each script lives.
  `rovue serve --no-sourcemap` disables the automatic file.
- **roblox-ts** reads `default.project.json` (`tsconfig.rbxts.rojo`). Build the
  place with `rovue build` instead of `rojo build`; the mounts are identical.
- **Wally** packages mount with `export rojo`, and
  `wally-package-types --sourcemap sourcemap.json Packages/` reads the same
  file. `rovue import rojo` follows a package's nested
  `default.project.json`, so `Packages/<pkg>` stays `Packages.<pkg>`.
  `rovue build` and sync read the Rovue layout, so a package installed as a
  nested Rojo project is flattened by the importer rather than resolved at
  build time.
- **Tarmac** output (`.rbxm`) is picked up by `rovue build` as an instance named
  after the file, and so is a hand-written Rojo `*.model.json`. Live sync of
  model files is not supported yet: build them.
- **CI / Rokit**: `rokit add furymob-git/rovue` installs the CLI,
  `rovue plugin install` replaces `rojo plugin install`, and `rovue upload`
  replaces `rojo upload` (`place_id:` in `rovue.yaml`, `ROVUE_API_KEY` or
  `~/.rovue/credentials.json`).
- **`rojo syncback`**: `rovue syncback place.rbxl` writes a place file back into
  the project's `tree:` directories (`meta.yaml` + `init.luau`). It refuses to
  overwrite a non-empty target without `--force`, so a mistaken run cannot eat
  the project.

### Sync without a running server

`push`, `pull` and `sync` reuse a running `rovue serve` when one is available.
Otherwise they start a temporary server, wait for the plugin, apply the sync
and shut the server down again.

The direction of `push` and `pull` is relative to where they run. In the CLI,
`push` sends the disk to Studio and `pull` brings Studio to disk. In the Studio
panel, **Push** sends Studio to disk and **Pull** brings the disk into Studio.

### End-to-end test suites

`rovue test` uses a temporary fixture and a persistent cleanup guard. If the CLI
or Studio is interrupted, the next run removes orphaned fixtures and leaves an
existing server untouched.

Pass `--suite` a comma-separated list, or `all` (the default):

| Suite | Coverage |
|---|---|
| `orchestration` | Startup deadlines, multiple clients, reconnect and resync. |
| `cleanup` | Orphan guards, interruption-safe cleanup, fixture removal. |
| `multi-scope` | Sync-rule isolation and out-of-scope instance protection. |
| `windows-paths` | Extended paths, backslashes, spaces, Unicode and relative references. |
| `advanced-types` | Sequences, BrickColor, enums, physical properties, fonts, faces, axes, Rect and Ray. |
| `references` | Descendants, multiple ObjectValues, rename/move/delete and reference repair. |
| `diagnostics` | Echo counts, conflict convergence and transaction traces. |

`--keep-fixture` preserves the fixture on purpose, and `rovue test
--cleanup-only` recovers from an interrupted run.

## Editor integrations

### Roblox Studio

The plugin builds from `plugin/src`:

```bash
rovue build --path plugin/src --output build/rovue-roblox-plugin.rbxm --target model
```

Import the resulting `.rbxm` as a local plugin. The panel accepts `host`,
`host:port` or a full `ws://host:port` address, plus auto-connect and verbose
logging settings. It follows the Studio theme and includes a virtualized diff
window that can be filtered by kind and searched by path.

Only one copy of the plugin runs at a time. Each copy claims a lock before
loading its modules or toolbar, so extra copies return immediately instead of
creating a second panel.

### VS Code

The extension groups nested `rovue.yaml` folders into projects and provides:

- an explorer with instance operations (create, rename, move, duplicate, copy,
  paste, group, delete, export);
- a property panel built from the same Studio catalogue, with an editor for
  every property type, a filter field and multi-selection editing for shared
  properties;
- tags and attributes editing;
- server start, stop, restart, push and pull commands;
- managed CLI and plugin installation from GitHub releases.

### Neovim

[`editors/nvim`](editors/nvim) is a dependency-free Neovim 0.10+ extension. It
activates on the same trigger as the VS Code extension (a `rovue.yaml` in the
workspace or a child folder) and adds:

- a Vim-native explorer where `h`/`j`/`k`/`l` move between parent, siblings and
  children, with `<leader>re` as a single open/focus/close toggle;
- direct editing of `init.luau` and `meta.yaml`, with `<Tab>` cycling through
  an instance's components;
- `]r` / `[r` sibling jumps, filtering, flat mode and follow-the-buffer;
- server lifecycle, push/pull, build, check and sourcemap commands.

There is no property panel: the explorer is the only custom UI. Install it from
the release archive, run `scripts/install.sh` and accept the Neovim step, or
point your plugin manager at `editors/nvim`. It activates itself when it finds
a project; `require("rovue").setup({})` is only needed to change defaults:

```lua
require("rovue").setup({})
```

The explorer toggles with `<leader>re`. See
[`editors/nvim/README.md`](editors/nvim/README.md) and
[`:help rovue`](editors/nvim/doc/rovue.txt).

## How it works

The CLI watches the project directory, maps each path through the configured
rules, and sends changes to the Studio plugin over a local WebSocket. Studio
changes take the same path in reverse. Transaction ids and echo suppression
prevent a write from bouncing back, and the plugin buffers updates while it is
disconnected. The CLI is the single writer on the disk side; the VS Code and
Neovim extensions and the Studio plugin drive it through CLI commands and the
protocol.

## Documentation

- [Roblox compatibility matrix](docs/roblox-compatibility.md)
- [Sync protocol](docs/protocol.md)
- [Defaults validation](docs/defaults-validation.md)
- [Neovim plugin](editors/nvim/README.md)
- [Sync and schema design notes](docs/plan-sync-schema-and-dx.md) (proposal)
- [Install scripts](scripts/README.md)

## Development

```bash
cargo fmt --all -- --check
cargo check --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

The VS Code extension has its own type check and logic tests:

```bash
npm --prefix editors/vscode ci
npm --prefix editors/vscode run check
npm --prefix editors/vscode run test:logic
```

The Neovim plugin has headless tests:

```bash
nvim --headless --clean -u editors/nvim/tests/minimal_init.lua \
  -l editors/nvim/tests/run.lua

ROVUE_BIN=target/debug/rovue nvim --headless --clean \
  -u editors/nvim/tests/minimal_init.lua \
  -l editors/nvim/tests/run_integration.lua
```

CI also formats and lints the Studio plugin, checks its Luau syntax and runs the
Neovim tests. The full matrix is in
[`.github/workflows/ci.yml`](.github/workflows/ci.yml).

The `rovue-core` build script fetches Roblox's API dump to generate property
category data. If the dump is unavailable, it falls back to generic categories
so cached builds still complete.

### Releasing

A release is a tag matching the version in `Cargo.toml`,
`editors/vscode/package.json`, `editors/nvim/lua/rovue/version.lua` and
`Network.PLUGIN_VERSION`:

```bash
git tag v0.3.3
git push origin v0.3.3
```

The release workflow builds the CLI for Windows x64, Linux x64, macOS Intel and
macOS ARM, then publishes the plugin, the VSIX, the Neovim plugin archive,
checksums and the update manifest. Extension publishing runs when the
`VSCE_PAT` / `OVSX_PAT` secrets are configured.

## Contributing

Contributions are welcome. Before opening a pull request:

1. Keep changes focused and explain the behavior change.
2. Run the Rust and extension checks above.
3. Update the README or `docs/` when the CLI, protocol or project format changes.
4. Add a test when fixing a bug or changing the sync path.

## License

Rovue is distributed under the [MIT License](LICENSE).

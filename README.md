<div align="center">
  <img src="assets/rovue.svg" alt="Rovue" width="560" />
  <h3>The bidirectional sync engine for Roblox projects.</h3>

  <p>
    <a href="https://github.com/furymob-git/rovue/blob/HEAD/LICENSE"><img src="https://img.shields.io/badge/License-MIT-6366F1?style=for-the-badge&logo=data:image/svg%2Bxml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCAyNCAyNCIgZmlsbD0ibm9uZSIgc3Ryb2tlPSJ3aGl0ZSIgc3Ryb2tlLXdpZHRoPSIyIiBzdHJva2UtbGluZWNhcD0icm91bmQiIHN0cm9rZS1saW5lam9pbj0icm91bmQiIGNsYXNzPSJsdWNpZGUgbHVjaWRlLXNjYWxlIj48cGF0aCBkPSJtMTYgMTYgMy04IDMgOGMtLjg3LjY1LTEuOTIgMS0zIDFzLTIuMTMtLjM1LTMtMVoiLz48cGF0aCBkPSJtMiAxNiAzLTggMyA4Yy0uODcuNjUtMS45MiAxLTMgMXMtMi4xMy0uMzUtMy0xWiIvPjxwYXRoIGQ9Ik03IDIxaDEwIi8+PHBhdGggZD0iTTEyIDN2MTgiLz48cGF0aCBkPSJNMyA3aDJjMiAwIDUtMSA3LTIgMiAxIDUgMiA3IDJoMiIvPjwvc3ZnPg==" alt="License" /></a>
    <br />
    <a href="https://github.com/furymob-git/rovue"><img src="https://img.shields.io/badge/Rust-2021-0F172A?style=for-the-badge&logo=rust&logoColor=white" alt="Rust 2021" /></a>&nbsp;
    <a href="https://github.com/furymob-git/rovue/tree/HEAD/plugin"><img src="https://img.shields.io/badge/Roblox%20Studio-Luau-38BDF8?style=for-the-badge&logo=roblox&logoColor=white" alt="Roblox Studio and Luau" /></a>
  </p>

  <p>
    <b>Filesystem</b>&nbsp;&nbsp;↔&nbsp;&nbsp;<b>Rovue WebSocket Server</b>&nbsp;&nbsp;↔&nbsp;&nbsp;<b>Roblox Studio</b>
  </p>

  <p align="center">
    Rovue turns folders, <code>meta.yaml</code>, and <code>init.luau</code> into a living Roblox project —<br />
    with reflection-aware properties, path routing, initial sync, and a Studio companion plugin.
  </p>
</div>

<br />

> **Status:** early-stage development. The Rust workspace is formatted, linted, compiled, and tested in CI. The end-to-end Studio workflow is functional in development, while integration coverage and some CLI integrations are still evolving.

## <img src="assets/icons/lightbulb.svg" width="28" height="28" align="top" /> Why Rovue?

Rovue is built for developers who want Roblox projects to remain understandable outside of Studio.
Instead of treating a place as one opaque binary file, Rovue gives the project a readable filesystem
representation and a synchronization layer that can move changes in both directions.

## <img src="assets/icons/rocket.svg" width="28" height="28" align="top" /> Quick start

### 1. Build and install

One script builds the CLI and then offers every install step with a y/n prompt:

```bash
bash scripts/install.sh    # Linux, macOS, WSL
```

```bat
scripts\install.bat         # Windows
```

It compiles `target/release/rovue` and then asks, one step at a time, whether to:

- install the CLI so `rovue` runs from any terminal;
- build the Roblox Studio plugin, `build/rovue-roblox-plugin.rbxm`;
- install the Roblox Studio plugin into the Studio plugins folder;
- build the VS Code extension, `build/rovue-vscode-<version>.vsix`;
- install that extension into VS Code.

All artifacts the scripts produce are written to `build/`.

The output of cargo, npm and vsce is captured, never printed inline: it is shown
only when a step fails, so the terminal stays readable.

The CLI is installed as `%USERPROFILE%\.cargo\bin\rovue.exe` on Windows and as
`$HOME/.local/bin/rovue` on Linux and macOS. The script never edits your shell
profile or your registry: when the destination is not already on `PATH`, it
prints the exact line to add.

Pass `--verbose` to also see the environment block and the live tool output.

Building the CLI by hand works too:

```bash
cargo build --release --package rovue-cli
```

### Install from a release

A published release contains the CLI, the Studio plugin and the VS Code
extension. The extension can install the first two for you:

- open a folder containing `rovue.yaml`;
- when no CLI is found, the **Rovue → Setup** view offers **Install Rovue CLI**;
- **Rovue: Install Roblox Studio Plugin** copies the published `.rbxm` into
  Roblox Studio’s Plugins folder.

The managed CLI is downloaded from GitHub, verified against the release
manifest and stored in the extension’s global storage. For a private
repository, set `rovue.githubToken` (or the `ROVUE_GITHUB_TOKEN` environment
variable) so the extension can read the release assets. A configured
`rovue.executablePath`, a workspace `bin/rovue`, or a `target/release` build is
always preferred, and **Rovue: Uninstall CLI** never removes them. **Rovue:
Update CLI** is shown only when the managed copy is older than the latest
release.

`rovue info --json --version` reports the CLI version in a machine-readable
form, which is what the extension uses to compare the two.

Only one Studio plugin runs at all. Each copy claims a lock in Studio’s shared
table before requiring a module or creating a toolbar, so the first copy to load
wins and every other copy returns immediately — no duplicate button, no second
panel, regardless of load order or version. The claim is released when that
plugin unloads.

On the server, version arbitration remains the fallback for copies older than
0.1.7 that do not have the load guard: the newest connected plugin wins, the
older one receives `STUDIO_SUPERSEDED`, and at equal versions the first
connection keeps the session.

### 2. Import the Studio plugin

Build the plugin from `plugin/src`, then import the generated `.rbxm` file into Roblox Studio as a local plugin:

```bash
rovue build --path plugin/src --output build/rovue-roblox-plugin.rbxm --target model
```

The plugin connects to `ws://127.0.0.1:7683` by default and can be pointed anywhere: the **Rovue** panel has a server address field that accepts `host`, `host:port` or a full `ws://host:port` URL, plus auto-connect and verbose-log toggles. Those preferences are persisted per user with `plugin:SetSetting`.

The toolbar has a single **Rovue** button whose icon follows the connection state: it opens a menu with the panel, the connect/disconnect action, **Push** and **Pull**. The direction of a transfer is relative to where the command runs: from the CLI and the editor, `push` sends the disk to Studio and `pull` brings Studio back to the disk; from the plugin, `push` sends Studio's content out to the disk and `pull` brings the disk's content into Studio. The panel follows the Studio theme (it reads `settings().Studio.Theme`, so it matches light/dark and custom themes) and shows the connection state, the project advertised by the server, one-click sync actions and the activity log. The reconciliation window lists differences with a virtualized list, so projects with thousands of differing instances open instantly; diffs can be filtered by kind and searched by path.

Rovue and the plugin are silent by default; add `--verbose` to `rovue serve` (or `rovue test`) when you need diagnostic logs. This only controls Rovue/plugin diagnostics, not `print` calls made by your own Roblox scripts.

### 3. Create and serve a project

```bash
rovue init            # rovue.yaml in the current directory
rovue init MyGame     # creates ./MyGame with `name: MyGame` in rovue.yaml
cd MyGame
rovue serve --verbose
```

`rovue init` without an argument does not ask for a name and creates no folder: it writes `rovue.yaml` where you ran it and leaves `name:` out, so the project is known by the folder holding the config. Pass a directory to create it and record its name explicitly. Use `--force` to overwrite an existing `rovue.yaml`.

Then enable the Rovue plugin in Studio and click **Toggle Sync**.

On the first connection the plugin captures what a brand-new instance of each class actually holds
and the server stores it once for the whole machine, outside every workspace: `defaults.json` in
`<cache>/rovue/` (`%LOCALAPPDATA%` on Windows, `~/Library/Caches` on macOS,
`$XDG_CACHE_HOME` or `~/.cache` elsewhere). One file, overwritten by the newest capture, so a
stale engine version never piles up. `ROVUE_DEFAULTS_DIR` relocates that directory and
`ROVUE_DEFAULTS` names one explicit file. Roblox publishes no property default (the API dump
carries `Default` only on function parameters), so the engine is the only source for one;
capturing it once is what lets `rovue schema`, `rovue get --schema` and the VS Code extension be
right afterwards — including with Studio closed, and for every project on the machine.
`rovue defaults` reports the capture in use, `rovue defaults --import <file>` installs one without
Studio (a teammate's capture, or a committed file), and a project with no capture is honest
instead: a default it cannot vouch for is reported as `defaultKnown: false` with no value rather
than a guess. A legacy `defaults.json` beside `rovue.yaml` is still read when the machine store
has none.

The default server configuration is:

| Setting | Default |
|---|---|
| Address | `127.0.0.1` |
| Port | `7683` |
| Watch directory | `src` |
| Sync mode | `bidirectional` |

## <img src="assets/icons/git-pull-request.svg" width="28" height="28" align="top" /> How it works

Rovue keeps the filesystem and Roblox Studio synchronized through a small set of focused layers:

| Layer | Responsibility |
|---|---|
| **Project filesystem** | Folders, `meta.yaml`, and `init.luau` describe the Roblox instance tree in a readable format. |
| **Rovue CLI** | Parses commands, starts the local server, formats metadata, and builds `.rbxl` / `.rbxm` files. |
| **Core engine** | Watches files, parses YAML, resolves Roblox reflection data, converts property values, and routes project paths to Studio paths. |
| **WebSocket transport** | Connects the local server to the Studio plugin, performs the handshake and initial sync, and carries updates in both directions. |
| **Studio plugin** | Applies filesystem changes inside Studio, observes Studio changes, serializes them, and sends them back to the server. |

A typical change follows this flow:

1. A file or Roblox instance changes on one side.
2. The watcher or Studio listener turns that change into a sync event.
3. The core engine resolves its path, class, properties, and direction rules.
4. The WebSocket transport sends the update to the other side.
5. Temporary locks and echo suppression prevent the same update from bouncing back indefinitely.

This keeps the project readable on disk while allowing Studio to remain the live editing environment.

## <img src="assets/icons/package.svg" width="28" height="28" align="top" /> Project format

A Rovue project is a directory tree. Every instance is represented by a folder containing metadata;
script-like instances can also contain `init.luau`.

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
version: 0.1.0
port: 7683
place_id: 0
sync_mode: bidirectional
priority: ask

sync:
  - name: Shared
    src: src/Shared
    target: game.ReplicatedStorage.Shared
  - name: Server
    src: src/Server
    target: game.ServerScriptService
```

Supported sync modes are `bidirectional`, `toStudio`, `toDisk`, and `manual`.
Rules are evaluated in order and can route source folders to Roblox dot paths.
`src` may be omitted: the rule then maps the project `root` itself (default `src`).
A source root may also be an instance itself: a `meta.yaml`/`init.luau` directly in `root`
describes the rule target, which is how a single ModuleScript package is synced.

`priority` controls conflict handling when Studio connects: `ask` (the default) opens the
reconciliation widget, `disk` overwrites Studio with the filesystem, and `studio` overwrites
the filesystem with Studio. Forced `push`/`pull`/`sync` runs never reconcile; they always
apply the requested direction. `serve` watches `--watch-dir`, falling back to the project's
`root` (default `src`).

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

`Properties` lists what makes this instance different from a fresh one: a value equal to the
class default is left out, and a property that comes back to its default leaves the file. So an
absent property means "the default", which is how Roblox's own files behave and what keeps a
two-line change a two-line change. The comparison is made against the engine's own values (the
plugin reads them from a throwaway `Instance.new`, the CLI from `defaults.json`), never against a
table that could disagree with the engine — and a default nobody reported keeps the value rather
than dropping it.

`meta.yaml` supports:

- `ClassName`
- `Name` (optional; when the folder is a duplicate storage alias or cannot spell the Roblox name)
- `Properties`
- `Attributes`
- `Tags`

Roblox allows two siblings with the same name and names that a filesystem cannot spell. The
folder is therefore a storage key, not the instance name. When they differ, `meta.yaml` keeps
the real name:

```text
Map/
├── Tower-1/            # unique storage folder
│   └── meta.yaml       # ClassName: Folder + Name: Tower
└── Tower-2/            # unique storage folder
    └── meta.yaml       # ClassName: Folder + Name: Tower
```

Every member of a duplicate group gets a number, so the representation does not privilege one
sibling. When the group shrinks to one instance, Rovue returns it to `Tower` and removes `Name`
automatically after a delete, rename, move, copy or import. A name that is unsafe on disk keeps
its `Name` even without a duplicate: `A/B` stays in `A_B/` with `Name: A/B`.

Projects written by an older Rovue may still use `Tower (1)` / `Tower (2)`; the next `mk`, `set`,
`mv`, `cp`, `rm` or `import` in that parent renames them to the dash form.

`rovue import model` uses this automatically, so importing a model that contains two instances
named `Tower` preserves both names instead of warning or renaming one.

`Properties` describes what this project says, so it holds only the values that differ from what
a brand-new instance of that class already is: a pull leaves the engine's own values out, and a
property set back to its default leaves the file instead of restating it. Absence therefore means
"the default" — the same contract Roblox's own files use. Which value is a default is answered by
the engine (see `rovue defaults`), never by a hardcoded table, and a property whose default is
unknown keeps its value rather than disappearing.

Reflection and conversion cover every type Studio's Properties panel shows: booleans,
numbers, strings, enums, references, content URIs, colors, sequences, vectors, UDim and
UDim2 values, CFrames, rectangles, rays, regions, number ranges, physical properties,
faces, axes, BrickColors, and fonts. The few engine-only families that `rbx-dom` cannot
store (`DateTime`, `TweenInfo`, unique ids, security bitsets, opaque buffers) are shown
read-only and never captured, so a project cannot contain a value that would vanish on
the next build. See [`docs/roblox-compatibility.md`](docs/roblox-compatibility.md) for the
full table.

## <img src="assets/icons/terminal.svg" width="28" height="28" align="top" /> CLI toolbox

Run `rovue --help` or `rovue <command> --help` for the complete interface.

| Command | What it does |
|---|---|
| `init <name>` | Initialize a project and its sync directory |
| `import rojo` | Convert a Rojo project into a separate Rovue project |
| `serve` | Start the WebSocket server and filesystem watcher |
| `build` | Export a `.rbxl`, `.rbxlx`, `.rbxm`, or `.rbxmx` file (`--watch` to rebuild on change) |
| `doctor` | Read-only environment/project health report |
| `completions <shell>` | Generate shell completion script (bash, zsh, fish, powershell, elvish) |
| `sourcemap` | Generate a sourcemap, optionally in watch mode |
| `info --value-compatibility` | Audit reflected Roblox default values and editor coverage |
| `info --types` | List every property type in the Studio catalogue with its editor and round-trip support |
| `defaults` | Report the captured engine defaults Rovue is reading, or `--import` one |
| `mk` / `create` | Create an instance folder with `meta.yaml` |
| `rm` / `del` | Delete an instance directory |
| `cp` / `copy` | Copy an instance directory |
| `mv` / `move` | Move or rename an instance directory |
| `ls` / `list` | List child instances |
| `tree` | Display the instance hierarchy |
| `set` / `s` | Set metadata properties |
| `get` / `g` | Read metadata or inspect a reflection schema |
| `reset` | Remove properties and restore defaults |
| `fmt` | Validate and format `meta.yaml` files |
| `push` | Send a push trigger to Studio |
| `test` | Run the end-to-end sync suite through the connected Studio plugin (`--suite`, `--verbose`, `--cleanup-only`) |

Useful examples:

```bash
rovue tree src --show-class
rovue get src/Shared --schema
rovue set src/Spawn --Anchored true --Color "#00FF00"
rovue fmt src --check
rovue test --cleanup-only
rovue test --suite orchestration,cleanup,advanced-types
rovue test --suite all --timeout 30 --json
rovue build --path src --output build/MyGame.rbxl --target place
rovue build --path src --output build/Shared.rbxmx --target model --xml
```

Most commands also support the global `--json` option for machine-readable output.

`rovue get <path> --schema` prints the rows Studio's Properties panel shows, in its General-tab order. Add `--all` for Studio's All tab (the same rows, flat and alphabetical), or `--serialization-aliases` for the debug view that also lists rbx-dom's XML alias spellings.

`push`, `pull`, and `sync` reuse a running `rovue serve` when one is available. Otherwise they
start a temporary server, wait until the Studio plugin connects, apply the sync, and shut the
server down again — no separate `serve` session is required.

### End-to-end test suites

`rovue test` uses a temporary `__rovue_e2e_<id>` fixture and a persistent
`.rovue-e2e-cleanup.json` guard. If the CLI or Studio is interrupted, the next run
removes orphaned disk fixtures, asks the plugin to remove matching Studio instances,
and keeps the existing server untouched when port `7683` is already occupied.

Use `--suite` with a comma-separated list, or `all` (the default):

| Suite | Coverage |
|---|---|
| `orchestration` | startup deadlines, multiple clients, reconnect and resync |
| `cleanup` | orphan guards, interruption-safe cleanup, final fixture removal |
| `multi-scope` | sync-rule isolation and out-of-scope instance protection |
| `windows-paths` | extended paths, backslashes, spaces, Unicode and relative references |
| `advanced-types` | sequences, BrickColor, enums, physical properties, fonts, faces, axes, Rect and Ray |
| `references` | descendants, multiple ObjectValues, rename/move/delete/recreate and reference repair |
| `diagnostics` | anti-echo counts, conflict convergence and transaction trace context |

The suite runner enforces a global deadline as well as a deadline for every Studio
step. `--keep-fixture` intentionally preserves both the fixture and cleanup guard;
`rovue test --cleanup-only` is the recovery command for interrupted runs.

### Importing a Rojo project

Rovue can convert the initial filesystem-oriented subset of a Rojo project without modifying the source project:

```bash
rovue import rojo --project default.project.json --output ./mygame-rovue --dry-run
rovue import rojo --project default.project.json --output ./mygame-rovue
```

The importer converts Rojo trees, `$className`, `$properties`, `$tags`, folders, and common Lua script conventions into `rovue.yaml`, `meta.yaml`, and `init.luau`. The output directory must be dedicated and non-empty directories are rejected. Unsupported files stop the import by default; use `--allow-lossy` only when you explicitly want them preserved under `unconverted/` and listed in `.rovue-import-report.json`.

The importer validates Roblox classes and properties through the generated reflection database instead of maintaining a separate hardcoded class list. See [`docs/roblox-compatibility.md`](docs/roblox-compatibility.md) for the current conservative support matrix, run `rovue info --value-compatibility --json` for the generated default-value audit, and see [`docs/protocol.md`](docs/protocol.md) for the sync envelope.

## <img src="assets/icons/wrench.svg" width="28" height="28" align="top" /> Development

```bash
# Format
cargo fmt --all

# Validate exactly like CI
cargo fmt --all -- --check
cargo check --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

The `rovue-core` build script retrieves Roblox's API dump and generates property category data
at build time. If the dump is unavailable, it falls back to generic categories so cached builds
can still complete.

### Continuous integration

The CI workflow runs on pushes and pull requests targeting `main` or `master` and checks:

- Rust formatting;
- workspace compilation;
- Clippy with warnings treated as errors;
- workspace tests.

Tagged builds (`v*`) compile the CLI for Windows x64, Linux x64, macOS Intel, and macOS ARM.
Each target publishes a versioned archive (binary + MIT license + README) and a raw binary for direct
download. Linux and macOS raw binaries still need `chmod +x` after download. The workflow also builds
the Studio plugin from `plugin/src` using the freshly compiled Linux CLI.

To publish a release, create and push a version tag:

```bash
git tag v0.1.0
git push origin v0.1.0
```

A tag such as `v0.1.0-alpha.1` is published as a pre-release. The plugin asset and editor integrations are generated during the release workflow from their tracked source projects, so no prebuilt release artifacts are committed. Release assets use the same versioned naming scheme:

- `rovue-<tag>-cli-<platform>.zip` / `.tar.gz` — portable CLI archives;
- `rovue-<tag>-cli-<platform>` / `.exe` — direct binaries;
- `rovue-<tag>-plugin-roblox.rbxm` — Roblox Studio plugin;
- `rovue-<tag>-vscode.vsix` — VS Code extension;
- `SHA256SUMS` — checksums for every published asset;
- `rovue-manifest.json` — the newest tag, its version and every asset checksum,
  read by the extension from `/releases/latest/download/rovue-manifest.json`.

For example, `v0.1.7` publishes `rovue-v0.1.7-cli-windows-x64.zip` and `rovue-v0.1.7-cli-windows-x64.exe`. The VS Code extension can install and update a CLI it owns (see *Install from a release*), while still preferring a separate `rovue` on `PATH` or a configured `rovue.executablePath`. The extension is published to the VS Code Marketplace and Open VSX when the `VSCE_PAT` / `OVSX_PAT` repository secrets are set, which is what enables its automatic update. Future editor integrations should add their own `package-<editor>` job and publish a separate editor-specific asset.

## <img src="assets/icons/flag.svg" width="28" height="28" align="top" /> Project status

### Solid foundations

- Rust workspace with separated CLI and core crates.
- Bidirectional WebSocket protocol and initial sync.
- Filesystem watcher with path mapping and echo suppression.
- Roblox reflection database integration with inheritance-aware lookup.
- YAML metadata parsing and atomic writes.
- Binary and XML place/model building.
- Studio plugin with reconnect handling, buffering, serialization, UI, and cleanup.
- Engine-captured property defaults, stored once per machine (`defaults.json` in the Rovue cache)
  so the schema, the editor and the audit stay truthful without Studio running, and every project
  reuses the same capture. Services and `NotCreatable` classes stay unknown by design.
- VS Code extension with an explorer, property editor, git-style project discovery (nested
  `rovue.yaml` folders are grouped as projects), and server lifecycle management.

### Still evolving

- End-to-end WebSocket and Roblox Studio integration tests are available through `rovue test`.
- The Studio test protocol covers sync directions, conflict handling, echo suppression, references, and cleanup.
- Conflict priority is applied on connect (`priority: ask|disk|studio`); deeper per-instance
  policies are still being designed.

## <img src="assets/icons/handshake.svg" width="28" height="28" align="top" /> Contributing

Contributions are welcome. Before opening a pull request:

1. Create a focused branch.
2. Keep Rust formatted with `cargo fmt --all`.
3. Run the complete CI command set locally.
4. Update the README when changing the CLI, protocol, or project format.
5. Explain behavior changes and include tests where possible.

Please read [`LICENSE`](LICENSE) and keep changes focused on the architecture already present in Rovue.

## <img src="assets/icons/scale.svg" width="28" height="28" align="top" /> License

Rovue is distributed under the [MIT License](LICENSE).

---

<div align="center">
  <p>
    Built with <img src="assets/icons/heart.svg" width="16" height="16" align="top" /> for readable Roblox workflows.
  </p>
  <sub>Rovue · Midnight Slate palette · Rust + Luau</sub>
</div>

# Changelog

## 0.3.4 - 2026-11-17

### Added

- Packed instances: a folder can hold one `pack.rbxm` / `pack.rbxmx`, and that
  file owns the class, name, properties, attributes, tags, scripts and subtree.
  The folder names the instance and holds nothing else. `models` turns them on
  (default `format: rbxm`, `write: live`) globally, on a `tree:` entry or on a
  path rule, and `models: false` refuses pack files in that scope. A model is
  atomic, so a rule's `depth` never splits one open, and a pack rewritten by
  another tool is pushed to Studio.
- `depth` on a rule limits how much of the subtree the rule manages: `0` is the
  instance, `1` its direct children, `all` the whole subtree. Content below the
  limit is never created, deleted or reported.
- `rovue pack` and `rovue unpack` convert a folder to a pack and back. Both
  refuse a folder with anything beside the file, so packing cannot discard
  content and unpacking cannot write `Name-1` duplicates.
- `rovue check` reports `RV060`–`RV066` for packs: a pack in a scope with
  `models: false`, both extensions in one folder, unreadable or multi-root
  packs, content beside the pack, deeper content than the rule manages, and
  `mode: toDisk` with `models.write: never`. `sourcemap`, `ls`, `tree` and the
  editor path pick up packed instances too.
- A typo in a nested `rovue.yaml` block no longer rejects the file: unknown keys
  are accepted so `rovue check` can point at them, and `$schema` is allowed.

### Fixed

- Built `.rbxm` models open in Studio again. The rbx-dom stack is now 4.x/3.x,
  which writes `Content` properties (`Decal.TextureContent`,
  `ImageLabel.ImageContent`, `ScrollingFrame.TopImageContent`, …) as the binary
  type Studio expects instead of the old String type. Files built by earlier
  versions were reported as corrupted (`Unexpected format 1 (expected 34) <<
  Content`), so the whole model could not be opened.
- A legacy `Decal.ColorMap` no longer aborts a binary build. Its value moves to
  `TextureContent` when that is unset, because the database migrates it to
  `ColorMapContent`, a property the binary format never writes. Only a value
  that cannot be represented is dropped, instead of panicking the serializer.
- `rovue build <dir>` builds the project in `<dir>` instead of treating the
  directory as the output path (which built an empty `Folder` named `src`). A
  named path's `rovue.yaml` also outranks the working directory's, so building
  another project from inside one builds the project that was named.
- A model built from a `tree:` rule keeps the source folder's own `meta.yaml`:
  class, properties, attributes and tags set directly in `src/meta.yaml` now
  land on the rule's container (such as the `Plugin` folder) instead of being
  dropped.
- A string attribute read from a binary model reaches `meta.yaml` again:
  rbx-dom hands those values back as `BinaryString`, which the importer
  ignored, so `rovue unpack`, `rovue import` and a pull lost them.
- `depth` now counts instances, so a file that defines its directory
  (`init.luau`, `meta.yaml`, `pack.rbxm`/`pack.rbxmx`) sits at that
  directory's level instead of one below it. A rule with `depth: 0` on `src`
  no longer reported `src/init.luau` and `src/meta.yaml` as outside every rule
  (`RV030`), and `depth: 1` keeps the definition files of a direct child.
- The VS Code explorer rebuilds its roots when a source folder gains or loses
  its own `meta.yaml`/`init.luau`. Before, a `src/meta.yaml` created after the
  window opened left `src` hidden for the rest of the session, so the tree
  showed only the children of that instance under the project node.
- `rovue.yaml` completion now follows `$ref` and `oneOf`, so the keys of a
  `tree:` or `rules:` entry (and the `format`/`write` keys of a `models:` block)
  are offered. Sequence lines written as `- src:` are recognised as entries, and
  a key already present in the current block is not suggested again.
- Union values are offered too, so `depth:` completes `0`/`1`/`all` and
  `models:` completes `true`/`false`/`rbxm`/`rbxmx` next to its block keys.
- Boolean options complete `true`/`false` (`reconcile`, `sync_roots`,
  `defaults.strip`, `defaults.onSync`, `models: false`), and `$schema`
  completes the published schema URL.
- Completion distinguishes the key from the value after its `:`, so a cursor on
  `root:` offers the top-level keys instead of nothing, and a line dedented
  after a `tree:` block is top level again. The provider also triggers on `:`,
  space and `-`, so the list appears while writing `key: value` without
  pressing Ctrl+Space.

## 0.3.3 - 2026-11-16

### Fixed

- The server, and the Push/Pull commands, now start at the workspace root when
  the folder holds several Rovue projects. They used to start in the first
  project that had a `rovue.yaml`, so only that project's sources were watched
  and synced; the other projects never reached Studio. The CLI already merges
  every `rovue.yaml` below the directory it runs in, so one server now follows
  each project's own `tree:` rules.

## 0.3.0 - 2026-11-16

### Added

- `rovue.stripDefaultsOnSave` (`auto`/`always`/`never`, default `auto`): after a
  `meta.yaml` is saved, the extension runs `rovue clean <file>` to remove
  properties whose value is exactly the captured Roblox default. `auto` follows
  `defaults.strip` in `rovue.yaml` (enabled by default); no trusted capture
  means no file is touched.

### Fixed

- `Archivable: true` is treated as the engine default by the save cleanup and by
  the live sync paths, so it no longer lingers in every `meta.yaml`; a chosen
  `Archivable: false` is still kept.
- The Properties panel shows `UniqueId` as a locked empty row with a `None`
  hint. Scripts cannot read the id, so the panel no longer presents a value a
  project cannot store.

## 0.2.2 - 2026-11-14

### Added

- `rovue.showHiddenProperties` (default `false`) reveals properties Studio's
  General tab hides, such as `FormFactor` on a Part, without moving them into
  a fake `Default` section.

### Fixed

- The Properties panel now follows Studio's General tab: empty read-only rows
  are hidden by default (`rovue.hideEmptyLockedProperties`), empty categories
  lose their header, and stored hidden engine rows keep their real category,
  editor and options instead of becoming custom text fields.
- Numeric composites (Vector2/3, UDim, UDim2, Rect, Ray, Region3,
  NumberRange) use a single Roblox-syntax text field, and
  `PhysicalProperties`/`TweenInfo` are reduced to their useful controls.
- The Studio plugin does not start during a playtest, Run mode or a paused
  test: no toolbar icon, panel or socket is created once `RunService` reports
  a running game.
- The BrickColor swatch matches the Color swatch, and the checkbox tick uses
  the same blue as the Connect button.
- The install scripts install the `.vsix` matching `package.json` instead of
  the first package found alphabetically.

## 0.2.1 - 2026-11-12

### Fixed

- Neovim setup options configured before automatic activation (the
  `executable`, keymaps and explorer defaults) are no longer replaced by
  built-in defaults.
- The macOS Intel release job runs on the native `macos-15-intel` runner
  instead of waiting for an arm64 runner.
- CI downloads the correct pinned Neovim archive
  (`nvim-linux-x86_64.tar.gz`) and runs the Neovim integration suite again.

## 0.2.0 - 2026-11-12

### Added

- A first-class Neovim extension under `editors/nvim`: a Vim-native explorer
  with `h`/`j`/`k`/`l` navigation, direct `init.luau` and `meta.yaml` editing,
  `<Tab>` component cycling, diagnostics and CLI-backed instance actions.
- Automatic activation when a `rovue.yaml` is found in the workspace or a
  child folder, including multi-project workspaces. `<leader>re` opens,
  focuses or collapses the explorer, and leaving the panel restores the
  editor layout.
- `rovue info --project` reports the resolved project directory, name, root,
  port, mode and sync roots as JSON.
- `rovue ls` and `rovue tree` include display names, storage paths and
  `meta.yaml` / script flags, so editor integrations do not parse YAML.
- Release archives now include `rovue-<tag>-nvim.tar.gz`, and the install
  scripts can stage and install the plugin into Neovim's site pack directory.

### Changed

- The CLI, VS Code extension, Studio plugin and Neovim plugin share the same
  0.2.0 version.
- The release workflow builds and publishes the Neovim archive alongside the
  CLI archives, Studio plugin and VSIX.
- CI now formats and tests the Neovim plugin with pinned Neovim and StyLua
  versions.

## 0.1.8 - 2026-11-12

### Added

- The Properties panel now shows exactly the rows Studio's General tab shows, in
  Studio's order.
- Every reflected Roblox property type has a dedicated editor, including
  `Rect`, `Ray`, `Region3`, `NumberRange`, `PhysicalProperties`, `Faces`,
  `Axes`, `Font`, `BrickColor`, number/color sequences, `TweenInfo` and
  `DateTime`. Types `rbx-dom` cannot store are displayed read-only with the
  reason, instead of being silently dropped on build.
- A filter field in the Properties panel: type part of a name or type to narrow
  the list, press `/` to focus it and Escape to clear it.
- Multi-selection in the explorer now shows a shared-properties view. Rows whose
  values agree can be edited for every selected instance at once; rows that
  differ are shown read-only with a prompt to edit them one instance at a time.
- `rovue info --types` lists every property type in the catalogue with its
  editor and whether it round-trips through a project file.

### Changed

- Duplicate storage folders now use `Tower-1` / `Tower-2` instead of
  `Tower (1)` / `Tower (2)`. Projects written by an older version migrate on the
  next edit, rename, copy, delete or import.
- The two reveal actions are grouped under a single **Reveal** submenu, and the
  export submenu is now simply **Export**.
- The catalogue provenance line ("Studio … · bundled") no longer occupies the
  panel header. It is still available from `rovue get --schema` for diagnostics.

### Fixed

- Enums stored as ordinals (imported models, hand-edited `meta.yaml`) now
  display their item name instead of the alphabetically first option, and are
  written back as names.
- Enum properties the bundled reflection database does not describe are built
  from the catalogue's enum name instead of being lost as strings.
- Opaque read-only defaults show a canonical value (hex id, bitset, byte
  preview) rather than an `rbx-dom` debug dump.
- `PhysicalProperties` keeps acoustic absorption when the connected Studio
  supports the six-field value.
- `rovue mk` refuses a value it cannot store before creating the instance
  directory, so a rejected property leaves no empty folder behind.

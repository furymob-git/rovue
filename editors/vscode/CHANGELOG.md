# Changelog

## 0.2.0 - 2026-11-12

### Changed

- Version alignment with the 0.2.0 release, which adds a separate Neovim
  extension and richer project metadata in the CLI.

### Added

- `rovue info --project` reports the resolved project, roots and port.
- `rovue ls` and `rovue tree` expose display names, storage paths and metadata
  flags for editor integrations.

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

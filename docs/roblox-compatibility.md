# Roblox compatibility matrix

This is the initial compatibility baseline for Rovue. A feature is only marked **full** when it is represented by the current parser, builder, protocol, and plugin paths. Roblox reflection data is generated from the API dump; this document is not a hardcoded list of Roblox classes.

## Project and synchronization features

| Feature | Import | Disk → Studio | Studio → Disk | Status | Notes |
|---|---:|---:|---:|---|---|
| Folders | Full | Full | Full | Full | Represented by Rovue instance directories and `meta.yaml`. |
| `ClassName` | Full | Full | Full | Full | Validated through the generated reflection database. |
| Scalar properties | Full | Full | Partial | Partial | Type conversion depends on the Roblox property descriptor. |
| Default-valued properties | N/A | Full | Full | Full | A value equal to the engine's captured default is left out of `meta.yaml` by pull, by the Studio write path, and by editor save / `rovue clean`. `defaults.strip` and `defaults.onSync` control the disk-side pass; no trusted capture means the disk-side pass removes nothing, while the live write path also knows the built-in `Archivable: true` default. |
| Complex Roblox values | Partial | Partial | Partial | Partial | Vectors, colors, UDim values, CFrames and related values use textual metadata conversions. |
| Attributes | `$attributes` and sidecar `attributes` | Full | Full | Full | Rovue metadata, Rojo project nodes (`$attributes`), `*.meta.json` sidecars and the generated projection all carry them. |
| CollectionService tags | `$tags` supported | Full | Full | Full | Imported from Rojo tree metadata when present. |
| Module scripts | Full | Full | Full | Full | `.lua`, `.luau` and `init.lua` conventions are converted to `init.luau`. |
| Server scripts | Full | Full | Full | Full | `.server.lua` and `init.server.lua` (or `.luau`) become `Script`. |
| Client scripts | Full | Full | Full | Full | `.client.lua` and `init.client.lua` (or `.luau`) become `LocalScript`. |
| Plugin scripts | Full | Full | Full | Full | `.plugin.lua`/`.plugin.luau` become a `Script` with `RunContext = Plugin`; the sourcemap, the builder and the Rojo projection agree on that. |
| Initial sync | N/A | Full | N/A | Full | The server sends the parsed disk tree after connection. |
| Bidirectional sync | N/A | Partial | Partial | Partial | Echo suppression and buffering exist; conflict policy and end-to-end coverage are still evolving. |
| Renames and moves | N/A | Full | Full | Partial | A move arrives as a rename rather than a removal plus an addition, so the instance keeps exactly one copy; when the destination already exists (the batch has no order) the two copies are merged instead of failing. The plugin's half still needs a live Studio run. |
| Binary `.rbxm` / `.rbxl` | Import: `.rbxm` as a model file; place files not yet | Full for build output | Not yet | Partial | `rovue build` writes binary output, and a `.rbxm`/`.rbxmx` in the tree becomes an instance named after the file. Importing a Rojo project's `.rbxm` assets is still reported as unsupported. |
| XML `.rbxmx` / `.rbxlx` | Same as binary | Full for build output | Not yet | Partial | XML output exists; Rojo XML input conversion is planned separately. |
| Rojo `*.model.json` | Full | Full | Not yet | Full | Built as an instance named after the file; imported as a `meta.yaml` tree, including attributes and children. |
| Terrain / CSG / opaque Studio data | Not yet | Limited | Limited | Unsupported | These require explicit preservation/import strategies rather than lossy conversion. |

## Initial Rojo importer subset

Supported by:

- `tree` nodes;
- `$className`;
- `$properties`;
- `$attributes`;
- `$tags`;
- `$path` pointing to a directory, a script or a `.model.json` file;
- service inference: a `DataModel` child named after a service class becomes
  that service, and `StarterPlayerScripts`, `StarterCharacterScripts` and
  `Workspace.Terrain` keep their special classes, exactly like Rojo;
- project children that refine a `$path` snapshot (an entry without `$path`
  whose name matches a directory from the parent's `$path`): its `$className`,
  `$properties`, `$attributes` and `$tags` override the snapshot instead of
  creating a second instance, which is also how `rovue export rojo` pins a
  `Script`/`LocalScript`;
- folders;
- `init.lua`, `init.luau`;
- `init.server.lua`, `init.server.luau`, `init.client.lua`, `init.client.luau`;
- `init.plugin.lua`, `init.plugin.luau`, and the same suffixes on a file name
  (`Foo.plugin.luau`), which become a `Script` with `RunContext = Plugin`;
- `*.lua`, `*.luau`, `*.server.lua`, `*.server.luau`, `*.client.lua`,
  `*.client.luau`;
- `init.meta.json` and per-file sidecars such as `Foo.meta.json`, applied to the
  instance they sit next to;
- `*.model.json` files, both as a `$path` target and as a sibling asset: the
  file's class, properties, attributes and children become a directory tree,
  named after the file (or after the `$path` node);
- instance names Roblox accepts but a filesystem does not (`Foo/Bar`, `Foo:Bar`,
  `CON`): the directory is sanitized and `meta.yaml` keeps the real Roblox name.

A `$path` on the tree root mirrors that directory's children onto the
`DataModel`. A root `init.luau` has nowhere to live (the DataModel is not a
script), so it is skipped with a warning instead of turning the whole project
into a `ModuleScript`.

A project generated by `rovue export rojo` can be imported again without
`--allow-lossy`: `meta.yaml`, `rovue.yaml` and `default.project.json` files that
sit inside the source directories are Rovue project files, not unsupported Rojo
assets.

The importer currently rejects unsupported files by default. With explicit `--allow-lossy`, unsupported files are copied under `unconverted/` and listed in `.rovue-import-report.json`; they are not presented as synchronized Roblox instances.

A directory that carries its own `default.project.json` (a Wally package, for
instance) is imported through that nested project, so `Packages/<pkg>` stays the
module container Rojo gives it instead of gaining a `src` segment. `rovue build`
and sync read a Rovue tree and do not follow a nested project file, so run
`rovue import rojo` once to flatten such a package (or keep the package in the
Rovue layout).

Not yet converted:

- `.rbxm` and `.rbxmx` source assets, which are reported and not copied (the
  builder reads them already in a Rovue tree);
- localization and arbitrary data files;
- opaque Roblox data such as Terrain and CSG.

## Rojo ecosystem interoperability

| Surface | Rovue | Notes |
|---|---|---|
| `sourcemap.json` | `rovue sourcemap`, kept fresh by `rovue serve` | Rooted at `DataModel` (`game`), honours `tree:`, paths relative to the project. Read by luau-lsp and `wally-package-types`. |
| `default.project.json` | `rovue export rojo` (`--check` for CI) | Generated projection, not source. Read by roblox-ts and `wally publish`. A `$path` mount carries class, `RunContext` and `$attributes` overrides for every descendant where Rovue's metadata disagrees with Rojo's file-name inference, so Rojo builds the same tree `rovue build` does. Other properties keep Rovue's textual forms and are not projected, and storage names that differ from the Roblox name cannot be expressed by the Rojo tree; both are reported as warnings. |
| Plugin installation | `rovue plugin install` | Builds the plugin and copies it to Studio's Plugins folder. |
| Publishing | `rovue upload` | Open Cloud, `place_id:` + `ROVUE_API_KEY`. |
| `servePlaceIds` | `place_id:` | A pinned server refuses a Studio session opened on another place. |
| `rojo syncback` | `rovue syncback <place>` | Writes `.rbxl`/`.rbxlx` back into `tree:` directories; refuses to overwrite without `--force`. |

## Property type support

Every type that appears in Studio's Properties panel has exactly one canonical
spelling, one editor, and one round-trip verdict. The table below covers every
one of the 41 `(scriptType, engineType)` pairs in the bundled Studio snapshot;
the int16 and `uint8` spellings of a family share the row of that family.
`rovue info --types` prints the same data with live row counts and example
properties.

| Canonical type | Catalogue pairs | Editor | Round-trip | Notes |
|---|---|---|---:|---|
| `boolean` | `boolean/bool` | checkbox | Yes | |
| `string` | `string/string`, `string/ProtectedString` | text | Yes | `Source` is captured from the file system, not from the panel. |
| `number` | `number/float`, `number/int`, `number/int64`, `number/double` | number | Yes | Integers are trimmed on export; `int64` keeps full precision in YAML. |
| `Enum` | `EnumItem/Enum` | dropdown | Yes | Options come from the generated reflection database. |
| `Instance` | `Instance/RefType` | reference picker | Yes | Stored as a project-relative path. |
| `ContentId` | `Content/Content`, `string/ContentId` | content URI | Yes | `rbxassetid://` and other asset URIs. |
| `Vector2` | `Vector2/Vector2` | 2 fields | Yes | `Vector2int16` is accepted as an alias. |
| `Vector3` | `Vector3/Vector3`, `Vector3int16/Vector3Int16` | 3 fields | Yes | |
| `UDim` | `UDim/UDim` | 2 fields | Yes | |
| `UDim2` | `UDim2/UDim2` | 4 fields | Yes | |
| `CFrame` | `CFrame/CoordinateFrame`, `CFrame/OptionalCoordinateFrame` | position + rotation | Yes | Euler degrees; `OptionalCFrame` also accepts an empty value. |
| `Color3` | `Color3/Color3`, `nil/Color3uint8` | colour + hex | Yes | |
| `BrickColor` | `BrickColor/BrickColor` | palette dropdown | Yes | On a `BasePart` the row edits `Color`; the panel shows the matching palette name. |
| `Rect` | `Rect/Rect2D` | 4 fields | Yes | |
| `Ray` | `Ray/Ray` | 6 fields | Yes | Origin and direction. |
| `Region3int16` | `Region3int16/Region3Int16` | 6 fields | Yes | Min and max corners; `Region3` is accepted as an alias. |
| `NumberRange` | `NumberRange/NumberRange` | min/max | Yes | Defaults to `0, 1`. |
| `NumberSequence` | `NumberSequence/NumberSequence` | keypoint list | Yes | Time, value and envelope per keypoint. |
| `ColorSequence` | `ColorSequence/ColorSequence` | keypoint list | Yes | At least two keypoints are kept. |
| `PhysicalProperties` | `PhysicalProperties/PhysicalProperties` | `Default` or 5/6 fields | Yes* | Density, friction, elasticity, weights, acoustic absorption. *`rbx-dom`'s current value type has five fields, so acoustic absorption is kept in `meta.yaml` but does not reach a built file yet. |
| `Faces` | `Faces/Faces` | 6 checkboxes | Yes | Empty selection writes `none`. |
| `Axes` | `Axes/Axes` | 3 checkboxes | Yes | |
| `Font` | `Font/Font` | family + weight + style | Yes | `rbxasset://fonts/families/*.json` family URIs. |
| `DateTime` | `DateTime/DateTime` | read-only ISO-8601 | **No** | `rbx-dom` 3.1 has no `DateTime` variant, so a stored value could never be exported. |
| `TweenInfo` | `TweenInfo/TweenInfo` | read-only summary | **No** | Same reason as `DateTime`. |
| `Path2DControlPoint` | `Path2DControlPoint/Path2DControlPoint` | read-only | **No** | Editor-only path state. |
| `BinaryString` | `nil/BinaryString` | read-only | **No** | Opaque engine buffer. |
| `SharedString` | `nil/SharedString` | read-only | **No** | Opaque engine buffer. |
| `SystemAddress` | `nil/SystemAddress` | read-only | **No** | Engine-only handle. |
| `AssetContentMap` | `nil/AssetContentMap` | read-only | **No** | Engine-only map of asset contents. |
| `NetAssetRef` | `nil/NetAssetRef` | read-only | **No** | Internal asset reference. |
| `UniqueId` | `nil/UniqueId` | read-only, `None` hint | **No** | Session identity. Scripts cannot read it and the serializer writes a zeroed id, so the panel shows a locked empty row instead of inventing a value. |
| `SecurityCapabilities` | `SecurityCapabilities/SecurityCapabilities` | read-only | **No** | Engine security bitset. |

A type marked **No** is displayed with its real value but is excluded from
capture, from `rovue set`, and from the build. That is deliberate: the
alternative is writing a string into a property whose engine type is not a
string, which silently produces a wrong-typed instance. Studio instead shows
these rows and simply does not let you edit them.

Read-only values still use their canonical text form rather than a dependency's
debug output: capabilities are the stored bitset (or `None`), and binary handles
are a size plus a short hex preview. `UniqueId` is the exception: no script can
read it, so its row shows a `None` placeholder and never a value that could be
mistaken for something a project stores.

## How to inspect generated reflection coverage

The source of truth for Roblox class and property names is the generated reflection database used by the CLI and builder. Do not add a parallel hand-maintained class allowlist.

Run the automatic audit with:

```bash
rovue info --value-compatibility --json
```

It walks every reflected class and property, reports type/editor coverage, counts explicit defaults, and lists values that still look like raw dependency debug output. This report is intentionally conservative: `dynamic-fallback` values are not proof of a lossless round-trip.

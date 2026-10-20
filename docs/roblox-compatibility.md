# Roblox compatibility matrix

This is the initial compatibility baseline for Rovue. A feature is only marked **full** when it is represented by the current parser, builder, protocol, and plugin paths. Roblox reflection data is generated from the API dump; this document is not a hardcoded list of Roblox classes.

## Project and synchronization features

| Feature | Import | Disk → Studio | Studio → Disk | Status | Notes |
|---|---:|---:|---:|---|---|
| Folders | Full | Full | Full | Full | Represented by Rovue instance directories and `meta.yaml`. |
| `ClassName` | Full | Full | Full | Full | Validated through the generated reflection database. |
| Scalar properties | Full | Full | Partial | Partial | Type conversion depends on the Roblox property descriptor. |
| Complex Roblox values | Partial | Partial | Partial | Partial | Vectors, colors, UDim values, CFrames and related values use textual metadata conversions. |
| Attributes | Not yet from Rojo sidecars | Full | Full | Partial | Supported by Rovue metadata and the sync payload. |
| CollectionService tags | `$tags` supported | Full | Full | Full | Imported from Rojo tree metadata when present. |
| Module scripts | Full | Full | Full | Full | `.lua`, `.luau` and `init.lua` conventions are converted to `init.luau`. |
| Server scripts | Full | Full | Full | Full | `.server.lua` and `init.server.lua` become `Script`. |
| Client scripts | Full | Full | Full | Full | `.client.lua` and `init.client.lua` become `LocalScript`. |
| Initial sync | N/A | Full | N/A | Full | The server sends the parsed disk tree after connection. |
| Bidirectional sync | N/A | Partial | Partial | Partial | Echo suppression and buffering exist; conflict policy and end-to-end coverage are still evolving. |
| Renames and moves | N/A | Full | Full | Partial | A move arrives as a rename rather than a removal plus an addition, so the instance keeps exactly one copy; when the destination already exists (the batch has no order) the two copies are merged instead of failing. The plugin's half still needs a live Studio run. |
| Binary `.rbxm` / `.rbxl` | Not yet | Full for build output | Not yet | Partial | Rovue can build binary output from its own tree; Rojo binary input is not imported by the initial importer. |
| XML `.rbxmx` / `.rbxlx` | Not yet | Full for build output | Not yet | Partial | XML output exists; Rojo XML input conversion is planned separately. |
| Terrain / CSG / opaque Studio data | Not yet | Limited | Limited | Unsupported | These require explicit preservation/import strategies rather than lossy conversion. |

## Initial Rojo importer subset

Supported by:

- `tree` nodes;
- `$className`;
- `$properties`;
- `$tags`;
- `$path` pointing to a directory or script;
- folders;
- `init.lua`, `init.luau`;
- `init.server.lua`, `init.client.lua`;
- `*.lua`, `*.luau`, `*.server.lua`, `*.client.lua`.

The importer currently rejects unsupported files by default. With explicit `--allow-lossy`, unsupported files are copied under `unconverted/` and listed in `.rovue-import-report.json`; they are not presented as synchronized Roblox instances.

Not yet converted:

- per-file Rojo meta sidecars such as `foo.meta.json`;
- `.rbxm`, `.rbxmx` and `.model.json` source assets;
- localization and arbitrary data files;
- opaque Roblox data such as Terrain and CSG.

## How to inspect generated reflection coverage

The source of truth for Roblox class and property names is the generated reflection database used by the CLI and builder. Do not add a parallel hand-maintained class allowlist.

Run the automatic audit with:

```bash
rovue info --value-compatibility --json
```

It walks every reflected class and property, reports type/editor coverage, counts explicit defaults, and lists values that still look like raw dependency debug output. This report is intentionally conservative: `dynamic-fallback` values are not proof of a lossless round-trip.

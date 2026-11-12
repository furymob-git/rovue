# Studio catalogue snapshot

`crates/rovue-core/assets/studio-api.json` is the list of property rows Studio's
Properties panel shows, captured from a live Studio. It is version-pinned on
purpose: a Studio update can add, remove, or deprecate rows, and the bundled
snapshot must not silently describe a different engine.

Rovue reads it through `crates/rovue-core/src/studio_catalog.rs`. The rules the
panel applies are re-derived from Studio's own `CompiledPackages/Properties`
plugin, not from the public API dump:

- a row is shown when `Display.DeprecationMessage` is nil and `Permits.Read` is
  not nil;
- the panel greys a row when `Permits.Write` is nil;
- `filterOutProperties` removes the deny-listed pairs;
- `createGeneralFilter` sorts sections by a fixed category ranking.

## Regenerate

1. In this directory:

   ```sh
   node sink.js
   ```

   It listens on `http://127.0.0.1:8799` and writes `catalog.jsonl` here.

2. Open the target place in Studio (Edit mode), then paste the whole of
   `capture.luau` into the command bar and press Enter. It captures every class,
   including whether `Instance.new` accepts it.

3. Wait for `sent N classes from Studio ...` in Studio's output.

4. In the terminal:

   ```sh
   node build.js
   ```

   This validates the capture and writes
   `crates/rovue-core/assets/studio-api.json`.

5. Stop `sink.js`, delete `catalog.jsonl` (it is a build artifact), and rebuild:

   ```sh
   cargo build
   ```

6. Verify a class against the Studio that captured it:

   ```sh
   rovue get <some-instance-dir> --schema
   ```

   `StudioVersion` must name that Studio build and `Provenance` must be
   `bundled`.

7. Verify the property types. A new Studio build can ship a type Rovue has never
   seen; it would otherwise appear as a plain text box:

   ```sh
   rovue info --types
   ```

   Every row must name a real editor (never an empty string, never a generic
   `opaque` for a type that has a structured control), and `roundTrippable:
   false` must only cover values `rbx-dom` cannot store. Add the pair to
   `ValueKind::from_types` and a control to the VS Code panel when it does not.

## Using a snapshot without rebuilding

A plain `rovue` binary can point at a fresh snapshot with
`ROVUE_STUDIO_CATALOG=/path/to/studio-api.json`. It is read once per process and
reported as `Provenance: live`. A version-pinned `API-Dump.json` can be used with
`ROVUE_API_DUMP`, but that fallback re-derives the rules, so it is less accurate:
the dump deprecates rows Studio still shows, omits engine-only properties, and
declares properties the engine no longer reflects. Prefer the live snapshot.

## Notes

- The sink receives the data over HTTP because Studio's command bar cannot write
  files. No network access outside localhost is involved.
- `capture.luau` mirrors `filterOutProperties`'s deny list and
  `SecurityCapabilities.new(everything except RobloxEngine)`; if Studio's panel
  changes those rules, update the script and `DENIED_PROPERTIES` together.
- `build.js` refuses a capture with fewer than 500 classes or without a Studio
  version, so a half-finished paste cannot silently replace the snapshot.

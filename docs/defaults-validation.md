# Defaults validation

Rovue omits a property from a sync when its value equals what a fresh instance
holds, which is only safe when Studio agrees the value *is* the default. A
capture (`defaults.json`) says what the engine reported; the protected list
(`ReflectionEngine::protected_properties`) names the properties a default
comparison must never remove. A few defaults are built in rather than captured:
`Archivable: true` is what every fresh instance holds and is always treated as
the default, because the public API dump does not describe it and a capture may
omit the row. This document describes the manual harness that finds candidates
for the protected list against the Studio build a project actually uses.

It mirrors `rbx_reflector`'s "defaults place" procedure: write a place with one
instance per creatable class, let Studio resave it, and see which properties
Studio writes even though they equal the default.

## When to run it

After a Studio/Roblox update that could change what the engine serializes. It is
**not** a CI check — CI has no Studio, and the procedure needs a human to open,
save, and close a place.

## Steps

1. Generate the empty place:

   ```
   cargo run -p rovue-dev -- gen-place
   ```

   The default output is `target/defaults-harness/defaults-place.rbxlx`. Every
   class the reflection database reports as creatable (`!NotCreatable`,
   `!Service`, `!Deprecated`) becomes one empty `<Item>`. A short skip list
   (`rovue_dev::gen_place::STUDIO_HOSTILE`) leaves out the settings singletons
   and editor-internal classes a bare place cannot cleanly hold, and a few
   classes that cannot be parented at the root (`Attachment`, `Animator`,
   `Terrain`, the `StarterPlayer` scripts, …) are nested under a host instead.

2. Open the place in Studio and let it finish loading.

3. **Save As a new file** (the generated place is an input, not an output) and
   close Studio. Saving is what makes Studio write every property it insists
   on serializing.

4. Diff the resaved place against the capture:

   ```
   cargo run -p rovue-dev -- diff --saved <the-resaved.rbxlx>
   ```

   Without `--capture`, the machine store capture is used, then a legacy
   `defaults.json` beside the nearest project file above the working directory.
   Pass `--capture <path>` to point at an explicit capture. The reports land in
   `target/defaults-harness/` as
   `diff-report.md` and `diff-report.json` (override with `--out-dir`).

5. Read the report:

   * **Divergences** — properties Studio serialized whose value equals the
     capture. We would omit them; Studio insists on writing them. Each row
     shows whether the property is already protected. **Unprotected rows are
     the candidates** to add to `protected_properties()`.
   * **Context: database vs capture** — where the reflection database's default
     and the capture disagree (best effort; properties the database does not
     describe are not listed). Useful when a divergence looks surprising.
   * **Skipped and uncomparable** — classes Studio did not instantiate (a class
     the engine dropped, or one from the skip list) and properties whose type is
     structural (`Ref`, attributes, tags, …) and so can never be compared with
     a capture. Nothing is dropped silently: every uncomparable value is
     counted here.

6. Add the unprotected divergence candidates to `protected_properties()` in
   `crates/rovue-core/src/reflection.rs`, each with the reason it is protected.
   A property that is already `never_treated_as_default` (its value rides
   another channel) needs no entry.

## Limitations

* Manual and per-Studio-update: it needs a person with Studio, and its result
  describes one engine build.
* Not part of CI, and the generated place and reports live under `target/`, so
  they are never committed.
* Best effort by construction: some classes cannot be instantiated in a bare,
  script-free place, and some values cannot be converted to the capture's JSON
  shape. Both are reported rather than assumed.
* A divergence is a *candidate*, not a verdict: a value can equal the capture
  for an incidental reason. Review each row before adding it.

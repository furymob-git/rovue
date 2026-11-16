# Rovue — Plan: sync schema v1 + editor tooling

Status: **proposal, not implemented.** This document is the reference for the work, written so
that any phase can be picked up independently.

Scope: `rovue.yaml` (project schema), per-path sync policy, binary model sources, safety of every
write path, and the editor experience (completion, diagnostics, greying out) for `rovue.yaml` and
`meta.yaml`.

Non-goals of this document: rewriting the WebSocket protocol (see `docs/protocol.md`), replacing
the reflection database, or supporting Rojo as a runtime dependency (we only interop).

## Verification of the audit (§2, §3)

Every factual claim in the audit was checked against the working tree, not from memory:

* `RovueConfig`/`SyncRule`/`MetaFile` field lists, defaults and `skip_serializing_if` behavior were
  read from `crates/rovue-core/src/config.rs` and `crates/rovue-core/src/yaml.rs`.
* The reflection API names in §2.5 were confirmed present in `crates/rovue-core/src/reflection.rs`
  (including `get_creatable_classes`, `get_valid_properties_for_class`, `get_property_type`,
  `is_shadowed_property`, `canonicalize_property_name`, `get_full_schema_for_path`,
  `all_explorer_orders`).
* CLI verbs and `rovue info --classes --explorer-orders` were confirmed in
  `crates/rovue-cli/src/main.rs`.
* `notify::RecommendedWatcher` + `Config::default()` (no debounce) was confirmed in
  `crates/rovue-core/src/watcher.rs`.
* D1–D6 each have a regression test that failed before the fix and passes after; the full gate at
  the time of writing is `cargo fmt --check`, `cargo clippy --workspace --all-targets`,
  `cargo test --workspace` (13 + 47 tests) and `luau-analyze` over every plugin `.luau`
  (0 syntax errors).
* `rovue check` and `rovue schema` are **proposed** (§10, §12); they do not exist yet.

---

## Table of contents

- [Verification of the audit](#verification-of-the-audit-2-3)
- [Implementation status](#implementation-status)
1. [Why this plan exists](#1-why-this-plan-exists)
2. [Audit: where we are today](#2-audit-where-we-are-today)
3. [Defects and gaps this plan has to fix](#3-defects-and-gaps-this-plan-has-to-fix)
4. [Design principles](#4-design-principles)
5. [Proposed `rovue.yaml` schema v1](#5-proposed-rovueyaml-schema-v1)
6. [Path matching and rule precedence](#6-path-matching-and-rule-precedence)
7. [Binary and XML model sources](#7-binary-and-xml-model-sources)
8. [The use-case catalogue](#8-the-use-case-catalogue)
9. [Conflict, ownership and safety model](#9-conflict-ownership-and-safety-model)
10. [Diagnostics catalogue](#10-diagnostics-catalogue)
11. [Editor tooling: completion, linter, greying out](#11-editor-tooling-completion-linter-greying-out)
12. [`meta.yaml` tooling specification](#12-metayaml-tooling-specification)
13. [Migration and compatibility](#13-migration-and-compatibility)
14. [Implementation phases](#14-implementation-phases)
15. [Test strategy](#15-test-strategy)
16. [Performance budgets](#16-performance-budgets)
17. [Open questions and recommended answers](#17-open-questions-and-recommended-answers)
18. [Appendix A: full key reference](#appendix-a-full-key-reference)
19. [Appendix B: worked example projects](#appendix-b-worked-example-projects)
20. [Appendix C: definition of done for this plan](#appendix-c-definition-of-done-for-this-plan)

---

## Implementation status

Phase 0 (the schema, validation and the editor layer) is implemented. Everything below is
checked against the working tree, and every row has tests.

| Area | Implemented | Where |
|------|-------------|-------|
| Schema | `tree:` with `sync:` as a permanent alias, `mode:` with `sync_mode` as an alias, `watch.debounce`, `watch.ignore`, `rules[]` with `match`/`mode`/`ownership`/`ignore`, `reconcile`, per-rule `mode`/`ownership`/`ignore` | `crates/rovue-core/src/config.rs` |
| Policy | `PolicyMatch` resolution (scope, mode, ownership, ignore) with `Direction`, consulted by the existing choke points: `path_is_in_sync_scope`, `path_is_inside_sync_scope`, `allows_studio_to_disk`, `allows_disk_to_studio` | `config.rs`, `diff.rs`, `server.rs` |
| Path matching | documented glob dialect (`*`, `**`, `?`, `{a,b}`, classes, `!` negation with last-match-wins) | `crates/rovue-core/src/glob.rs` |
| Validation | `rovue check [--strict] [--ci] [--json]`, emitting RV001, RV002, RV003, RV009, RV010, RV011, RV012, RV020, RV021, RV022, RV030, RV050, RV090, RV091, RV099, and RV014/RV015/RV016 for `meta.yaml` | `diagnostics.rs`, `meta_check.rs` |
| Migration | comment-preserving `rovue fmt --migrate`; explicit trees for `rovue init --template service\|place` | `crates/rovue-cli/src/commands/{fmt,init}.rs` |
| Machine schemas | `rovue schema --config`, `rovue schema --meta <Class>`, `rovue schema --meta-file <PATH>` | `crates/rovue-core/src/schema.rs` |
| Watcher | `watch.debounce` collapses a burst per path; `watch.ignore` paths are never watched and never mapped | `crates/rovue-core/src/watcher.rs` |
| Editor | activation gating, completion and diagnostics for `rovue.yaml` and `meta.yaml`, anchor-based squiggle placement, status bar | `editors/vscode/src/{languageFeatures,schemaLanguage}.ts` |
| Defaults | No invented values: `try_resolve_dynamic_default_value` returns `Option`, reads the reflection database (`has_reflection_default` walks the superclass chain) and then the engine capture (`defaults.json`), the editor schema carries `defaultKnown`, and `rovue info --value-compatibility` lists `unknownEditable`. The capture is produced by the plugin (`DefaultsProbe`) and persisted by the server, so offline runs are right; see *Defaults are facts* | `reflection.rs`, `defaults.rs`, `schema.rs`, `server.rs`, `plugin/src/DefaultsProbe`, `languageFeatures`/`schemaLanguage.ts` |
| Path safety | `map_path_to_roblox` returns *nothing* for a path outside the watch directory instead of the raw path, `SyncEngine::is_valid_roblox_path` gates every boundary (disk → Studio, Studio → disk, diff, watcher, reconcile), `map_roblox_to_disk` cannot escape the watch directory, and the plugin refuses to build a segment that is a drive prefix | `sync.rs`, `diff.rs`, `server.rs`, `plugin/src/SyncClient/init.luau` |

`schemaVersion` is the one key that went the other way: it is **accepted, never written**. A config
should describe the project, not carry bookkeeping, so `rovue init`, `rovue fmt` and every
round-trip leave it out; `rovue fmt --migrate` removes it from files that already have it, and the
editor's completion skips it because `rovue schema --config` marks it `deprecated`. A file that
pins a version still gets the forward-compatibility check (`RV001`) — that is the only job the key
ever had, and it survives without the ceremony.

Deliberately **not** shipped yet, and why:

* `watch.followSymlinks` — `notify` 6.1 exposes no such switch; it needs the notify 7 upgrade, so the
  key is refused rather than accepted and silently ignored.
* Per-rule `priority`, `format` (binary/xml sources), `includeContainer`, `attributes`/`tags` filters,
  `locked`, `rovue.local.yaml`, the journal/`rovue undo`, `--dry-run`, `rovue doctor`, `rovue diff`,
  `rovue check --explain` — still Phase 1–4, and each needs the write path it controls.
* Layer A of the editor (injecting `# yaml-language-server: $schema=` / registering `yaml.schemas`),
  RV017 (value types), RV031 (Studio-side scope), `--with-studio`. The ownership and mode refusals
  *are* enforced; what is missing is the RV040/RV041/RV042/RV043 diagnostics that would name them.
* The 13-service fallback is still the behavior when `tree:` is absent, and it is deliberately
  **not** reported: mirroring the whole DataModel is a legitimate setup, so a project without
  `tree:` gets no warning about it. Requiring an explicit tree can only come with a migration
  that rewrites those projects, not with a diagnostic that nags them.

### Path safety: the invariant this release pins down

A path that is not a DataModel path must never cross the wire, in either direction. Three shapes
are refused, and refused at every boundary rather than at the one place that produced them:

* an absolute or drive-lettered path (`C:/…/src/Lighting`, `Workspace/C:`, `Workspace\\C:\…`),
* a path outside the watch directory (no rule maps it, so it has no counterpart),
* `.`/`..`/empty segments, and the DataModel root itself.

`map_path_to_roblox` used to answer with the raw path when nothing matched, which is how a place
ended up holding the absolute path of whichever machine produced the change as `Folder` chains, and
the pull/diff paths then mirrored pieces of that tree back onto disk. The mapping now reports "no counterpart", and
`SyncEngine::is_valid_roblox_path` is consulted by `path_is_in_sync_scope`,
`path_is_inside_sync_scope`, `allows_studio_to_disk` and `allows_disk_to_studio`, which every
create, update, remove, snapshot write and prune already calls. The plugin checks segments before
it creates anything, so a mismatched (older) server cannot rebuild the disk layout in Studio
either. Regression tests: `paths_outside_the_watch_directory_have_no_roblox_path`,
`roblox_path_validation_refuses_filesystem_leaks`,
`studio_paths_with_a_drive_prefix_stay_inside_the_watch_directory`.

Note for a place that already holds the junk: shapes such as `Workspace/Workspace` or
`Workspace/StarterPlayer` are *legal* rule paths (`src/Workspace/Workspace` ↔
`game.Workspace.Workspace`), so no guard can tell them apart from real content. Delete them in
Studio and delete the matching `src/Workspace/...` directories, and the loop stops.

### Defaults are facts, not guesses

A property that holds its class default does not need to travel: the other side reconstructs it
when it creates the instance. That shortcut is only sound if the default is *known*, and Rovue did
not know it. Measured with `rovue info --value-compatibility`: **3 936 properties, 1 774 with a
default in the reflection database, 2 162 without** — and every one of the 2 162 was answered with
an invented value (`false`, `0`, `""`, `#FFFFFF`, the enum item whose ordinal is 0, the identity
`CFrame`). The invention was wrong exactly where it was visible:

| Property | Invented | What a fresh instance really holds |
|---|---|---|
| `Script.Enabled` | `false` (patched to `true` in one code path only) | `true` |
| `Humanoid.Health` | `0` | `100` |
| `ScreenGui.IgnoreGuiInset` | `false` | `true` |
| `Part.BrickColor` | `""` — not a colour at all | a `BrickColor`, derived from `Color` |
| `Model.WorldPivot` / `Origin` | identity | the model's current pivot |
| `*Sequence`, `NumberRange`, `Faces`, `Ref`, `ContentId` | `""` | a real sequence / `nil` |

Inventing a value is worse than admitting ignorance in all four places the answer is consumed, so
the rule is now: **an unknown default is never a reason to drop, flatten or reject a value**.

**Rule 1 — a default is either known or unknown, never plausible.** `try_resolve_dynamic_default_value`
returns `Option<Value>` and reads only the reflection database; `has_reflection_default` walks the
superclass chain (`Part` inherits `Anchored` from `BasePart`). Every consumer takes the `Option`:
the editor schema carries `defaultKnown`, and an unknown default is `null`, not `""`.

**Rule 2 — Studio is the only authority on what a fresh instance holds.** The plugin asks the
engine, at runtime, once per class:

1. `Instance.new(className)` in a `pcall` (the same probe `createChild` already relies on), never
   parented;
2. read every property the handshake listed for that class through
   `Serializer.serializeAllProperties`, i.e. through the *same* serializer the sync uses, so the
   comparison is between identical representations and not between two normalizations;
3. cache `className -> { property -> serialized value }` for the session and `:Destroy()` the
   probe;
4. a class Studio refuses to create (services, `NotCreatable`) has **no** default: properties of
   those instances are always synced. That is correct rather than limiting — a service exists on
   both sides anyway, and its values are the project's, not a default.

This is the 100 % source: it is the user's own Studio build, its own API surface, its own enum
ordinals. Nothing to keep in sync with a Roblox release, nothing to trust.

**Rule 3 — the offline database fills the gap, it does not guess.** The reflection database keeps
answering `Anchored`, `Color = #A3A2A5`, `WalkSpeed = 16`, `Material = Plastic`, … (1 774 properties
as of this release) for the places Studio cannot be asked: `rovue check`, `rovue build`, CI, a
server running with no Studio attached. Where it is silent, the answer stays unknown; the plugin
fills it in as soon as it is connected.

**Rule 4 — a default is only usable when it is versioned.** A default belongs to an engine build,
so any cache of them (the plugin's, or a `defaults.json` captured offline) carries the Studio
version + reflection database version it was taken from and is discarded on mismatch instead of
being served stale. Detecting the drift is what makes “100 %” a claim that stays true after a
Roblox update rather than a claim that was true once.

**Rule 5 — one oracle, four consumers, one direction.** Everything that needs the answer asks the
same two questions (`is this property's default known?`, `does this value equal it?`):

| Consumer | Behaviour when the default is unknown |
|---|---|
| Snapshot / property payload (Studio → server) | property is sent, never omitted |
| `meta.yaml` write (server) | property is written, never silently dropped |
| Diff and reconciliation | a missing key is not equal to a value; the row stays a difference |

**Rule 5b — a value the engine already produces is not part of the project.** The same oracle
answers the question the other way round, and this is what makes a file readable: a property whose
value *equals* its class default is left out, and a property that comes **back** to its default
leaves the file instead of restating it. A fresh instance already holds that value, so writing it
says nothing — and on disk an absent property now means exactly “the default”, which is how
Roblox's own files behave and what makes a one-line change read as a one-line change.

That rule is only as safe as the default it compares against, which is why it is answered by the
engine and by nothing else:

* Roblox's own API dump carries **no property default at all** — 2 459 properties, zero `Default`
  fields on the current Studio build (`version-d0e8cfcd943d4ae2`); the 269 `Default` fields it does
  contain are function parameters. `ReflectionMetadata.xml` and `content/api_docs` carry none
  either. So no published API can answer this.
* The bundled reflection database documents its 1 774 defaults as “values used if not defined in
  serialization or freshly inserted with `Instance.new`”, and that is third-party data: a stale
  table must never be what makes a real value disappear from a project.
* Therefore `ReflectionEngine::is_captured_default` reads a capture (produced by the engine itself,
  through the same serializer the sync uses) and the database is deliberately not consulted; an
  unreported default keeps its value. `never_treated_as_default` names the four properties that
  exempt themselves from the whole rule: `Source` (its content lives in `init.luau`), `Name`,
  `Parent`, `ClassName`.
* The plugin applies the same rule from the live engine before it sends anything, so a pull never
  even carries a default, and it names the properties it watched return to theirs in
  `ResetProperties` — that is what removes the key, with or without a capture on the server side.
| Editor schema (`rovue schema --meta`, VS Code hover) | no default is offered at all |

**Rule 6 — the shortcut has to be provable.** Accuracy is not asserted, it is measured: the plugin
walks every class the reflection database calls creatable, probes it, and reports the values it
observed, and `rovue defaults` reports what the capture covers and where it came from. What is
still missing is the property-by-property comparison of a capture against the database (a finding
worth printing as `rovue info --defaults`, sharing the harness `rovue test` already runs).
A divergence is a bug in the
database *or* in the probe, never something to paper over with a third guess — and a property the
database does not know is reported as unknown instead of compared. The offline half of the same
check runs in CI against a captured `defaults.json` fixture, so a database bump that changes a
default fails a test instead of silently changing what users sync.

**Where this is implemented** (in order):

* *Done —* the server stops inventing: `Option`-based resolution, `defaultKnown` in the schema,
  `unknownDefaults` / `editableUnknownDefaults` / `unknownEditable` in the audit, and the editor
  only names a default it can vouch for.
* *Done —* the capture itself (Rule 2), which is what makes the offline path real: `DEFAULTS_REQUEST`
  / `DEFAULTS_CAPTURE` on the wire, `plugin/src/DefaultsProbe` probing each class with `Instance.new`
  through the sync serializer and yielding between chunks of 8, the server accumulating the chunks
  and writing the machine's single `defaults.json` (in `<cache>/rovue/`, overwritten by
  the newest capture) only when a complete, non-empty capture arrives, and `rovue defaults`
  reporting or importing one. The CLI resolves a capture from `ROVUE_DEFAULTS`, else that machine
  file, else a legacy `defaults.json` at or above the working directory, so a project that still
  commits one stays right for everyone who clones it — with Studio closed.
  Naming the class chain matters here: a capture is keyed by the class Studio instantiated
  (`Part`) while the database declares a property on the class that introduced it (`BasePart`),
  and `captured_pairs` in `reflection.rs` lines the two up so the report moves when a capture is
  installed instead of claiming 2 162 properties are unknown forever.
* *Verified —* `crates/rovue-core/tests/defaults_capture.rs` drives the server over a real
  WebSocket the way the plugin does: a chunked capture must not produce a file before its last
  chunk, must produce one with the exact values after it, and a project that already holds a
  capture must not be asked again. On top of that, `rovue defaults --import` into a scratch
  project makes `rovue schema --meta Script` answer `defaultKnown: true, value: true` for
  `Script.Enabled` with no engine running, and moves the audit from 2 162 to 2 159 unknown
  defaults.
* *Done —* the rule this section is about (Rule 5b): the plugin drops default-equal values from
  every payload it builds and names the properties it watched return to theirs in
  `ResetProperties`, the server removes those keys and applies the same comparison from the
  capture, and the snapshot write path in `diff.rs` filters through the same function. A file now
  holds what the project says, not what the engine already does.
* *Next —* payload minimisation and diff collapsing (the two consumers that need the registry
  first), behind a handshake capability flag so an older plugin and a newer server stay
  interoperable.
* *Optional —* capturing services and `NotCreatable` classes, which today stay unknown by design
  (a service exists on both sides; its values belong to the project, not to a fresh instance).
  A pristine place file would be the source, and it is a source of *authored* values, so it needs
  its own honesty check before it may be called a default.

### Three things called "default"

The word hides three different values, and conflating them is how a real value disappears:

* **Engine default** — what the live engine gives a fresh `Instance.new(Class)`. This is the only
  one Rovue may omit against, and it comes from the capture (Rule 2). `defaultKnown`/`is_captured_default`
  speak about this one.
* **Insert default** — what Studio writes into a *serialized* file when it materialises an object
  (Insert Object, save). It can differ from the engine default, because saving may pin values a
  fresh instance would leave implicit.
* **Serialization default** — what a `.rbxm`/`.rbxl(x)` leaves out when a property is absent, i.e.
  what a loader reconstructs. rbx-dom records some of these in the bundled reflection database's
  `default_properties`, but Roblox's own API dump carries no property default at all, and rbx-dom
  #638 ("null defaults") is still open. The database is therefore the *offline gap filler*
  (Rule 3), never the oracle.

### Protected defaults ("never default")

A fourth, explicitly curated set sits on top: `(class, property)` pairs that must never leave a
project as "just the class default", even when a capture says the value matches. It is kept
separate from `never_treated_as_default` (which names properties with no default *meaning*:
`Source`, `Name`, `Parent`, `ClassName`) because these entries are a compatibility record of
*documented divergence*, with their own sources and lifetime.

* `Instance.UniqueId`, `Instance.HistoryId` — engine-internal identity. `UniqueId` is never
  round-tripped (rbx-dom #385), and the file must not forget the id it holds.
* `Lighting.{Technology, PrioritizeLightingQuality, LightingStyle, Brightness, ExposureCompensation}`
  — a designed look; Rojo #942 and rbx-dom `patches/instance.yml` disagree with the database about
  a fresh value.
* `Workspace.ExplicitAutoJoints` — a serialized default that has moved between releases
  (`patches/instance.yml`).
* `Model.{NeedsPivotMigration, Scale, WorldPivotData}` — migration marker, serialized field
  (rbx-dom #637) and derived pivot data (rbx-dom #385, `patches/model.yml`).
* `Terrain.SmoothVoxelsUpgraded` — a versioned migration flag in opaque terrain data
  (`docs/roblox-compatibility.md`); treating it as a default would silently downgrade voxels.
* `SurfaceAppearance.Color` — a default colour that differs between the database and the engine
  (Rojo #942).

`ScreenGui.DisplayOrder` is deliberately **not** on the list: no documented divergence, so it
stays an ordinary default. The predicate walks the superclass chain, so `Instance` entries cover
every subclass the way `has_reflection_default` resolves an inherited default; the handshake
advertises the pre-expanded map as `protectedProperties`, restricted to the properties it already
serializes. Every omission gate consults it — the snapshot writer (`diff.rs`), the live write path
(`server.rs`), and `ResetProperties`, where a reset for a protected property is a protective no-op
that keeps the current value instead of dropping it to a default this side cannot vouch for.

`Instance.Archivable` is deliberately **not** protected. It is `true` on every fresh instance, so
a file that says `Archivable: true` is restating the engine and loses the key like any other
default; a chosen `false` is a real value and stays. Rovue states this built-in default itself
(`ReflectionEngine::is_builtin_default`), so a capture that happens to omit the row cannot keep
the property alive. The panel shows `UniqueId` as a locked row with a `None` hint: scripts cannot
read it and the serializer writes a zeroed id, so there is nothing safe to show or store.

### Version coherence (Rule 4, made concrete)

A capture belongs to an engine generation. On `CLIENT_HELLO` the plugin now sends
`engineVersion` (raw `Studio.version()`, e.g. `"0.741.19.7411056"`, or `"unknown"`), and the server
compares the **second** component (`741`) with the capture's `studioVersion` — the same shape the
reflection database stores as `[u32; 4]`. Policy:

| Engine version | Capture version | Result |
|---|---|---|
| any | absent | unchanged (no capture to trust or distrust) |
| known | known, same generation | **trusted** — the capture may omit values |
| known | known, different generation | **untrusted** + re-request once per session |
| known | unparseable / `"unknown"` | **untrusted** + re-request once per session |
| `"unknown"` / unparseable | any | **trusted**, with a one-off warning |

The live-unknown choice is deliberate: an older plugin that sends no version must not lose the
project's defaults, so the safer direction is to keep trusting what the project already holds
(and to say so once). A capture from *another* generation gets the opposite benefit of the doubt.

Untrusted is a safe mode: `trusted()` returns `None`, so an untrusted capture behaves exactly like
no capture for `is_captured_default` and `lookup` — nothing is omitted and `defaultKnown` stays
false — while `rovue defaults` still reports the raw file. The registry itself is mutable now
(`RwLock` plus a trust flag, not the old `OnceLock` of the first value): a successful
`DefaultsCapture` hot-swaps in the new registry and trusts it immediately, so a running server
recovers without a restart.

The offline half of this comparison — the database-versus-capture property audit, `databaseVersion`,
`captureStudioVersion`/`captureSource`, and the capped `defaultConflicts` list — is documented in
`docs/defaults-validation.md`.

---

## 1. Why this plan exists

Rovue syncs a Roblox Studio place with a directory tree. Today that relationship is described by
one flat list of `{ src, target }` pairs. Everything else — direction, ownership, ignore lists,
binary models, conflict policy — is either global, implicit, or impossible to express.

Concrete symptoms we already hit while fixing the plugin this week:

* A project with no `sync:` list silently mirrors **13 hardcoded services**, so a first `pull`
  copies `Workspace/Baseplate`, `Terrain`, every `Lighting/…` effect and `Players` into `src/`.
  Nothing in the config says that is going to happen.
* A rule scoped to `game.Workspace.Rovue` and a place-wide walk interacted so that a `pull` wrote
  the whole Service into the project tree, and the following `push` tried to recreate services
  inside the project directory.
* An unowned directory in `src/` had no way to be "not part of the project"; it was mapped anyway.
* There is no way to say "this subtree is disk-owned, never overwrite it from Studio" or "this is a
  vendored binary model, read-only".
* There is no validation: a typo in `target:` or a rule that can never match fails silently.

The outcome we want: **every sync decision is visible in the config, every mistake is reported
before it writes anything, and the editor explains the config while you type it.**

---

## 2. Audit: where we are today

### 2.1 `rovue.yaml` today

Defined by `RovueConfig` in `crates/rovue-core/src/config.rs`.

| Key          | Type                | Default      | Meaning |
|--------------|---------------------|--------------|---------|
| `name`       | string?             | folder name  | Project name shown in the plugin. Absent ⇒ the directory holding `rovue.yaml`. |
| `version`    | string              | `0.0.0`      | Free-form project version, forwarded in the handshake. |
| `root`       | path                | `src`        | Directory the watcher watches. |
| `port`       | u16                 | `7683`       | Server port. |
| `place_id`   | u64                 | `0`          | Advertised to the plugin as a guard (`0` = any place). |
| `sync_mode`  | enum                | `bidirectional` | `bidirectional`, `toStudio`, `toDisk`, `manual`. |
| `priority`   | enum                | `ask`        | `ask`, `disk`, `studio` — who wins a conflict. |
| `sync_roots` | bool                | `true`       | Walk services themselves or only their children. |
| `sync`       | `[{name?, src, target}]` | 13 services | Mapping rules. Absent ⇒ `default_service_sync_rules()`. |

Written by `rovue init`, formatted by `rovue fmt`.

### 2.2 `meta.yaml` today

Defined by `MetaFile` in `crates/rovue-core/src/yaml.rs`:

```yaml
ClassName: Part          # required, canonicalised against the reflection database
Properties:              # optional, alphabetical
  Anchored: true
  Size: [4, 1, 2]
Attributes:              # optional
  HitPoints: 100
Tags:                    # optional
  - Damageable
```

A directory plus `meta.yaml` is one instance; a sibling `init.luau` becomes its script source
(`Script`/`ModuleScript` by `ClassName`) or a `Source` property on certain classes.

### 2.3 Mapping today

* Roblox → disk: `SyncEngine::map_roblox_to_disk` (`crates/rovue-core/src/sync.rs`). First matching
  rule wins; when nothing matches it mirrors the path under the watch dir (this permissive fallback
  is what copied a whole place into `src/`).
* Disk → Roblox: `SyncEngine::map_path_to_roblox`. Resolves the path relative to the watch dir
  (absolute on both sides, see commit notes) and applies rule prefixes.
* Ownership: `path_is_in_sync_scope` / `path_is_inside_sync_scope` in `crates/rovue-core/src/diff.rs`.
  Anything outside every rule is refused, in both directions.

### 2.4 Engines and guards

* Live sync: `crates/rovue-core/src/server.rs` (watcher task) ↔ `plugin/src/SyncClient/init.luau`.
  The filesystem side is a `notify::RecommendedWatcher` built with `Config::default()`
  (`crates/rovue-core/src/watcher.rs`). There is **no** debounce setting today (notify's own
  coalescing only), which is why §5 proposes `watch.debounce`.
* Forced sync: `apply_studio_snapshot_to_disk` (`crates/rovue-core/src/diff.rs`)
  and `overwrite_studio_from_disk` (`crates/rovue-core/src/server.rs`).
* Echo guard: `SyncEngine::lock_path` / `lock_path_with_transaction` / `is_locked` — a write we make
  must not come back as a change. Keys are absolute+canonical (D1); `file_fingerprint` decides
  whether the file is still ours.
* Duplicate notifications: `change_key` + `should_forward_change` in `server.rs`, keyed on
  action+data+content with a 30 s `DUPLICATE_PAYLOAD_WINDOW`. That window is the only burst control
  that exists today; `watch.debounce` (§5) is meant to make it explicit and tunable.
* Reconcile: `SYNC_DIFF_REPORT` → plugin diff modal → `RECONCILE_CHOICE`.

### 2.5 Surfaces

CLI (`crates/rovue-cli/src/main.rs`): `init`, `serve`, `build`, `import`, `sourcemap`, `info`,
`sync`, `push`, `pull`, `test`, plus instance-tree verbs `ls`, `tree`, `mk`, `rm`, `cp`, `mv`,
`set`, `get`, `reset`, `fmt`, `rojo`.

VS Code (`editors/vscode/src/`): explorer, property editor, `serverManager.ts`, `config.ts`
(workspace-derived `root`/`name`/`port`/`target`, `rovue.executablePath`, `rovue.serverPort`),
`cli.ts` (`getEditorInfo()` → `classes`, `explorerOrders`).

Reflection (`crates/rovue-core/src/reflection.rs`) already exposes everything a linter needs:
`get_creatable_classes`, `is_valid_class_name`, `validate_and_canonicalize_class_name`,
`get_valid_properties_for_class`, `get_property_type`, `is_shadowed_property`,
`canonicalize_property_name`, `get_full_schema{,_for_path}`, `all_explorer_orders`,
property tags (`Hidden`, `NotBrowsable`, `Deprecated`, `ReadOnly`).

---

## 3. Defects and gaps this plan has to fix

Fixed during this work (listed as design requirements, so they do not regress):

| # | Defect | Requirement |
|---|--------|-------------|
| D1 | Watcher paths are absolute, writer paths were relative → the echo guard never matched and every pull bounced back into Studio. | Guard keys must be comparable across calling conventions. |
| D2 | Paths outside the watch dir mapped to `game/<absolute path>`, which Studio answers with a flood of failed `Instance.new`. | A path the project does not own must never reach the wire. |
| D3 | One file write produced 6 identical payloads. | Notifications are collapsed on action+data+content. |
| D4 | A partial Studio snapshot pruned the whole disk tree. | Pruning is limited to rule targets the snapshot provably covers. |
| D5 | Hardcoded service list in the plugin (3 places). | Ask the API (`game:GetChildren`, `GetService`, `Instance.new` pcall). |
| D6 | Useless `warn` for non-creatable classes. | Skips are silent by default, verbose-only when asked. |

Still open, addressed by this plan:

| # | Gap | Where it hurts |
|---|-----|----------------|
| G1 | `sync:` absent ⇒ 13 services, silently. | Surprising first pull. |
| G2 | No ignore mechanism. | Vendor dirs, generated files, scratch folders. |
| G3 | No per-rule direction. | "Designers edit this folder in Studio" is inexpressible. |
| G4 | No ownership marker. | Disk-owned files can be overwritten by a Studio snapshot. |
| G5 | No nested/overlapping rule semantics. | Ambiguous configs resolve by list order, undocumented. |
| G6 | No binary/XML model source or output. | `.rbxm` assets are invisible to sync. |
| G7 | No validation or diagnostics. | Typos and dead rules fail silently. |
| G8 | No dry-run / journal / rollback. | A bad config writes before you can see it. |
| G9 | `sync_roots` bool is overloaded. | Cannot express "services but not their children" cleanly. |
| G10 | No editor completion for `rovue.yaml` or `meta.yaml`. | Every property name and enum value is memorised by the user. |
| G11 | Wrong/unknown properties in `meta.yaml` are accepted or dropped silently. | Confusing round-trips. |
| G12 | No CI entry point. | Drift is found by humans. |

---

## 4. Design principles

1. **Explicit beats implicit.** A key that changes what is written must be visible in the file, or
   its default must be documented *in the same breath* (`rovue fmt` writes the default as a comment
   the first time).
2. **Never ask a hardcoded list what the API can answer.** Service names, creatable classes,
   property names, enum items, read-only flags: all come from the reflection database or from the
   live DataModel.
3. **Nothing is written that was not predicted.** `rovue check` prints exactly what a sync would do;
   `--dry-run` performs the whole decision pipeline and writes nothing.
4. **Safe by default, destructive only on request.** Pruning, overwriting a disk-owned file, or
   replacing a binary asset requires an explicit policy or `--force`.
5. **One concept per key.** `mode:` is direction. `ownership:` is who may write. `ignore:` is
   exclusion. They compose instead of overlapping.
6. **Errors teach.** Every diagnostic says what was expected, what was found, and the fix, in one
   sentence, with a stable code (`RV###`).
7. **Config is forward-compatible.** Unknown keys warn, never fail; a *stated* `schemaVersion`
   gates breaking changes, and Rovue never writes one itself.
8. **The editor is part of the product.** Completion and diagnostics are shipped with the schema, not
   bolted on.

---

## 5. Proposed `rovue.yaml` schema v1

### 5.1 Shape

```yaml
# yaml-language-server: $schema=https://rovue.dev/schema/v1/rovue.schema.json
name: MyGame                # optional, defaults to the folder name
version: 0.1.0
root: src                   # disk root for every rule that does not override it
port: 7683
place_id: 0

mode: bidirectional         # bidirectional | toStudio | toDisk | manual
priority: ask               # ask | disk | studio
reconcile: true             # false = never open the Studio diff modal

watch:
  debounce: 120ms           # collapse burst writes before deciding
  followSymlinks: false
  ignore:                   # never watched, never mapped, never reported
    - "**/.DS_Store"
    - "**/*.tmp"
    - "**/node_modules/**"

# The sync tree. Each entry maps one disk directory to one Roblox subtree.
tree:
  - name: shared
    src: src/shared
    target: game.ReplicatedStorage.Shared
    mode: bidirectional
    ownership: shared       # shared | disk | studio   (see §9)
    priority: disk          # per-rule override of the global priority
    ignore:
      - "**/*.spec.luau"

  - name: server
    src: src/server
    target: game.ServerScriptService.App

  # A vendored binary model: read-only, imported as one instance tree.
  - name: ui-kit
    src: vendor/ui-kit.rbxm
    target: game.ReplicatedStorage.UiKit
    mode: toStudio
    ownership: vendor
    format: binary

  # Generated code: the build system owns these files, Studio may not change them.
  - name: api
    src: gen/api
    target: game.ReplicatedStorage.Api
    mode: toStudio
    ownership: disk

# Optional per-path overrides, evaluated after `tree` (§6).
rules:
  - match: "src/shared/third_party/**"
    ownership: vendor
  - match: "src/**/*.legacy.luau"
    mode: toDisk
  - match: "src/server/secrets/**"
    ignore: true
```

### 5.2 New vocabulary

| Key | Replaces / adds | Why |
|-----|-----------------|-----|
| `tree:` | `sync:` (kept as a deprecated alias) | It maps trees, and the word no longer collides with `mode`/`sync` verbs. |
| `mode` per rule | adds | Direction per subtree (G3). |
| `ownership` per rule/path | adds | Who is allowed to write (G4). |
| `ignore` (global, per rule, per path) | adds | Exclusion (G2). |
| `format` + file `src` | adds | Binary/XML sources (G6). |
| `reconcile` | adds (currently a CLI flag) | Config decides whether the modal is possible (G9). |
| `watch.debounce` | adds | Tuning without flags. |
| `rules:` | adds | Path-level refinement without duplicating trees. |
| `schemaVersion` | adds | Migration gate (§13). Superseded: accepted on read, never written (see below). |
| `mode`/`priority` global | keep | Unchanged semantics, now overridable per rule. |

`sync_roots: bool` is **removed** in v1 and replaced by an explicit rule form:

```yaml
tree:
  - src: src/workspace-parts
    target: game.Workspace           # the service itself is included
    includeContainer: true           # default true; false = children only
```

### 5.3 What each rule can block

| Intent | Express it as |
|--------|---------------|
| "Never sync this folder" | global `watch.ignore`, or `ignore: true` on a `rules:` entry |
| "Sync it, but only Studio → disk" | `mode: toDisk` |
| "Sync it, but only disk → Studio" | `mode: toStudio` |
| "Do not let a Studio snapshot overwrite it" | `ownership: disk` |
| "Do not let a disk push overwrite it" | `ownership: studio` |
| "Import a binary model, never write it back" | `format: binary` + `ownership: vendor` |
| "Freeze it entirely" | `mode: manual` (only explicit `push`/`pull` touch it) |

---

## 6. Path matching and rule precedence

### 6.1 Glob dialect

Deliberately a documented subset, not full gitignore:

| Token | Meaning |
|-------|---------|
| `*` | any run of characters except `/` |
| `?` | one character except `/` |
| `**` | zero or more path segments |
| `{a,b}` | alternation |
| `[abc]`, `[a-z]`, `[!abc]` | character class |
| trailing `/` | directories only |
| leading `!` | negate a previous match (last match wins) |

Matching is performed on the **workspace-relative disk path** with `/` separators and no leading
`./`, case-insensitively on Windows (and that insensitivity is documented, because the OS is).

### 6.2 Precedence (must be deterministic and documented)

1. `watch.ignore` — terminal. An ignored path is invisible to every other stage.
2. `rules:` entries — **last match wins** (gitignore semantics), applied to the rule chosen in 3.
3. `tree:` entries — the entry whose `src`/`target` is the **longest matching prefix** of the path.
4. Global `mode` / `priority` — fallback for whatever the above leaves unset.

Two `tree:` entries whose `src` prefixes are equal and whose `target` differs ⇒ `RV020` (ambiguous
config), not silent list-order resolution.

### 6.3 Mapping invariants (must hold for every path, in both directions)

* Round trip: `map_path_to_roblox(map_roblox_to_disk(p)) == p` for every path in a rule's scope.
* A path outside every rule is **refused** (`RV030`), never mirrored.
* A mapped path always starts with the rule target; it never contains a filesystem separator, a
  drive prefix, `..`, or a segment Roblox cannot name (`sanitize_path_segment` handles the last).
* Mapping is a pure function of (path, config, cwd); no hidden state, so it is property-testable.

---

## 7. Binary and XML model sources

### 7.1 Reading (disk → Studio)

```yaml
- src: vendor/ui-kit.rbxm
  target: game.ReplicatedStorage.UiKit
  format: binary          # binary | xml | auto (by extension)
  ownership: vendor
  mode: toStudio
```

* `rovue build`/`push` load the model with the existing builder
  (`crates/rovue-core/src/builder.rs`) and create the subtree in Studio.
* Binary sources are **opaque**: we never write back into them, never partially update them, and
  report `RV040` if a rule tries (`mode` allowing disk writes + `format: binary`).
* A directory source with `format: binary` means "each file in this directory is one model named
  after the file" — useful for an asset folder.

### 7.2 Writing (Studio → disk)

```yaml
- src: export/ui-kit
  target: game.ReplicatedStorage.UiKit
  format: xml            # .rbxmx, diffable in git
```

* Export happens only on an explicit `pull` (or `mode: toDisk`), never on a live change, so a
  designer cannot accidentally produce a 3 MB binary blob on every keystroke.
* Round-trip fidelity is reported: classes/properties that the writer cannot represent produce a
  `RV041` warning with the path, and the export is skipped rather than written lossily unless
  `--allow-lossy`.

### 7.3 Interaction with the live watcher

`format: binary|xml` sources are watched as any other file: a change to `vendor/ui-kit.rbxm` pushes
the whole subtree. There is no per-instance diff inside a binary, so the diff modal treats it as one
atomic "replace subtree" item, and `priority/ownership` decide the outcome.

---

## 8. The use-case catalogue

Each entry: the config, what Rovue must do, and the failure mode it prevents. These become
integration tests in Phase 6.

### UC1 — One service, simple project

```yaml
root: src
tree:
  - src: src
    target: game.ReplicatedStorage.Shared
```
Behavior: everything under `src/` mirrors `ReplicatedStorage.Shared`. Nothing else is touched.
Prevents: the 13-service surprise (G1).

### UC2 — Whole place mirror

```yaml
tree:
  - src: src
    target: game
```
Behavior: every service is a top-level folder, exactly today's default rules but explicit.
`path_is_in_sync_scope` is permissive here, so the mapping guards (D2) are the only protection.

### UC3 — Scoped subtree in a busy place

```yaml
tree:
  - src: src
    target: game.Workspace.Rovue
```
Behavior: a `pull` never walks `Workspace.Terrain`, `Camera`, map parts, or other plugins' models.
Prevents: pulling a 200k-instance place because one plugin lives in it.

### UC4 — Monorepo with shared packages

```yaml
tree:
  - { src: packages/*, target: game.ReplicatedStorage.Packages/{dir} }
  - { src: apps/game/src, target: game.ServerScriptService.Game }
```
Behavior: `{dir}` expands to the matched directory name; `packages/` becomes a `Folder` of packages.
Prevents: duplicating one rule per package (G5).

### UC5 — Models only, never scripts

```yaml
tree:
  - { src: models, target: game.ReplicatedStorage.Models, ignore: ["**/*.luau", "**/init.luau"] }
```
Behavior: scripts inside the tree are skipped and reported once as ignored.

### UC6 — Designers own a UI folder (Studio → disk only)

```yaml
tree:
  - { src: src/ui, target: game.StarterGui.App, mode: toDisk, ownership: studio }
```
Behavior: live changes from Studio write to disk; disk edits never reach Studio; a forced `push`
explains that it is skipped unless `--force`.

### UC7 — Generated code (disk → Studio only)

```yaml
tree:
  - { src: gen/api, target: game.ReplicatedStorage.Api, mode: toStudio, ownership: disk }
```
Behavior: a Studio snapshot can never overwrite generated files (`RV042` if attempted).

### UC8 — Ignore list for vendor/scratch

```yaml
watch:
  ignore: ["**/_scratch/**", "**/*.bak"]
```
Behavior: invisible in mapping, in the diff modal, in `rovue ls`, and in `rovue check` output.

### UC9 — Never overwrite another tool's files

```yaml
rules:
  - match: "src/shared/wally.toml"
    ignore: true
  - match: "src/shared/Packages/**"
    ownership: vendor
```
Behavior: a `pull` leaves them alone; `rovue check` lists them as unmanaged.

### UC10 — Vendored binary dependency

Covered by §7.1. Prevents: someone opening `vendor/*.rbxm` in Studio, editing it, and the sync
writing a lossy text representation next to it.

### UC11 — Two roots with different policy

```yaml
root: src
tree:
  - { src: assets/models, target: game.ReplicatedStorage.Models }
  - { src: src, target: game.ServerScriptService.App }
```
Behavior: `root` is only the default for rules that omit `src`; rules outside `root` are legal and
watched individually.

### UC12 — Case and separator hazards on Windows

`src/Shared` and `src/shared` must not become two Roblox instances. Requirement: instance names are
compared case-insensitively in the diff (`RV050` when both exist on disk), and the mapping resolves
through the canonical filesystem path (already true after D1/D2).

### UC13 — Cross-rule instance references

```yaml
tree:
  - { src: src/world, target: game.Workspace.World }
  - { src: src/shared, target: game.ReplicatedStorage.Shared }
```
A `WorldSpawn` property pointing at `ReplicatedStorage.Shared.Target` is stored workspace-relative
in `meta.yaml`:

```yaml
ClassName: Part
Properties:
  WorldSpawn: src/shared/Target
```

Behavior: `instance_reference_to_roblox`/`_to_workspace` keep it resolvable across rules;
`rovue check` reports dangling references (`RV060`) instead of writing `nil`.

### UC14 — Attributes and tags

```yaml
- { src: src/units, target: game.ReplicatedStorage.Units, attributes: [HitPoints, Team], tags: [Damageable] }
```
Behavior: only listed attributes/tags sync, so unrelated tooling attributes do not churn files.

### UC15 — Conflicts

| global `priority` | rule `priority` | outcome |
|---|---|---|
| `ask` | — | Studio diff modal, user chooses per run |
| `disk` | — | disk always wins; UI only reports |
| `studio` | — | Studio always wins |
| `ask` | `disk` | this rule never opens the modal, disk wins |

### UC16 — Deletions

Three distinct events, three different rules:

| Event | Behavior |
|-------|----------|
| Disk file deleted | `REMOVE_INSTANCE` in Studio, after the rule's `mode` allows disk → Studio |
| Studio instance deleted | disk directory pruned **only inside a rule target the snapshot provably covered** (D4) |
| Rule removed from config | nothing is deleted; `rovue check` reports the now-unmanaged paths |

### UC17 — Renames and moves

A reparent in Studio emits `RENAME_INSTANCE` with old and new paths, and the disk side answers with a
`rename` (references kept valid by `rewrite_instance_references`). The other direction is not a
rename yet: `rovue mv` moves the directory, and the watcher describes the result as a removal plus a
creation, which Studio applies as a delete and a rebuild. That asymmetry is open — the protocol
action exists, nothing on the disk side sends it.

**A move is a move, not a deletion plus a creation.** Reparenting an instance makes Studio report
three things at once — the parent change, plus the `DescendantRemoving` and `DescendantAdded` a
reparent is — and none of the three may be read as "the instance is gone":

* `DescendantRemoving` fires as soon as the instance stops being a descendant of a container, which
  includes being moved elsewhere. The plugin therefore decides on the only honest signal there is,
  one step later: an instance that still has a parent was moved (`Changed("Parent")` owns the
  rename), and one whose parent is `nil` is gone. Reading it as a deletion wrote a remove for the
  old path *and* unbound the instance, which disconnected the listener that would have sent the
  rename — the old directory stayed behind in full while the new path was only ever described by an
  addition, so a script arrived without its `init.luau`.
* The rename lives in its own buffer slot (`renameSlot`), because all three events land inside one
  debounce window and the instance's ordinary slot holds whichever arrived last. An addition that
  finds a queued rename for the same instance is skipped: the rename already carries the whole
  instance.
* A batch carries no order, so the server cannot assume the destination is free. When it exists —
  the addition got there first — the two copies are **merged** instead of renamed over: a file the
  destination lacks comes from the source (this is what carries `init.luau`), and the two `meta.yaml`
  files are unioned with the destination winning key by key, so no property, attribute or tag
  either side wrote is dropped. `fs::rename` refuses that destination (on Windows, even an empty
  directory), and a failure here used to end the whole websocket session.
* Scope is judged on either side: a move *into* the project from a path no rule owns has to be
  acted on (only the source used to be checked, which dropped it), and a move *out* removes the
  disk copy rather than carrying the files to a mirrored path no rule describes.

### UC18 — Multiple places

```yaml
place_id: 1234567890
```
Behavior: the handshake advertises the id; the plugin refuses to sync a different place (`RV070`) so
a stale Studio window cannot corrupt another project. Per-rule `place_id` is explicitly out of scope
(one project = one place) — the alternative is documented in the Open Questions.

### UC19 — CI drift check

```bash
rovue check --ci --json
```
Exit 0 when the config validates and disk matches the committed revision; non-zero with a machine
readable diff otherwise. No Studio connection required (`--offline`).

### UC20 — Per-developer overrides

```yaml
# rovue.local.yaml — gitignored, merged over rovue.yaml
tree:
  - { src: src, target: game.ReplicatedStorage.Shared, mode: toDisk }
```
Behavior: merge is key-wise for scalars, append-with-`name` for `tree`, append for `rules`. `rovue
check` prints which file contributed each effective value.

### UC21 — Large places

Behavior: chunked snapshots (already), virtualised diff UI (already), and a mapping cache keyed by
the config hash. Targets: see §16.

### UC22 — Client-only and non-creatable instances

`Workspace.Camera`, `Terrain`, `PlayerScripts`, `CoreGui` contents. Requirement: no hardcoded list
in the plugin (D5). The ignore set is *config* (`watch.ignore`, `rules[].ignore`) plus one
data-driven rule: an instance is only created when `Instance.new(className)` succeeds or the
instance already exists (`GetService`/`FindFirstChild`).

### UC23 — Roblox API drift

A new service or property must work without a Rovue release. Requirement: everything derives from the
reflection database (`rovue info --classes`) and the live DataModel; the plugin has no service list.

### UC24 — Protocol drift / offline

Plugin and server disagree on `protocolVersion`: the connection is refused with a readable message
(both sides state theirs) instead of partial syncing. Server down: the plugin keeps the last known
good state and shows "unreachable, retrying" once — not once per second.

### UC25 — Ownership handover

```yaml
- { src: src/ui, target: game.StarterGui.App, ownership: shared }
```
`shared` = last writer wins with the modal offering both sides (today's behavior), and every
overwrite of a file whose content changed since the last read is reported (`RV080`) with the
previous hash so the user can recover it from git.

---

## 9. Conflict, ownership and safety model

### 9.1 Who may write

| `ownership` | disk → Studio | Studio → disk |
|-------------|---------------|---------------|
| `shared` (default) | yes | yes |
| `disk` | yes | refused (`RV042`) |
| `studio` | refused (`RV043`) | yes |
| `vendor` | yes (import) | refused, and the file is never rewritten |

Forced operations (`push`/`pull`) behave the same; `--force` turns a refusal into a warning plus the
write, and always prints what it overrode.

### 9.2 Write pipeline (single funnel for every path)

1. **Resolve** the rule + effective policy (dimension: direction, ownership, priority).
2. **Refuse** if direction or ownership forbid it; log the reason with a code.
3. **Plan**: compute the exact list of files/directories to create, modify, delete.
4. **Announce**: `rovue check`/`--dry-run` print the plan; normal runs print the count.
5. **Guard**: echo-guard keys are absolute+canonical, with content fingerprints (D1).
6. **Write** atomically (temp file + rename).
7. **Re-arm** the guard with the written content hash.
8. **Report**: single line per file in verbose, one summary line otherwise.

### 9.3 Destructive operations

| Operation | Guard |
|-----------|-------|
| Prune disk instances | only inside snapshot-covered rule targets (D4) |
| Delete a Studio instance | only for paths inside a rule, and only when the disk file is gone |
| Replace a directory subtree | journal entry + `--force` when it deletes more than one instance |
| Write a binary asset | never implicit (§7) |

### 9.4 Journal and rollback

`rovue sync`/`pull` record a journal under `.rovue/journal/<timestamp>.json`: path, action, previous
content hash, previous bytes for text files under a size cap. `rovue undo` reverses the last journal.
This is the escape hatch that makes aggressive configurations acceptable.

---

## 10. Diagnostics catalogue

Every diagnostic has a stable code, a severity, and a one-sentence fix. `rovue check` prints them
grouped; the editor maps them to VS Code diagnostics (§11).

| Code | Severity | Message (shape) | Fires when |
|------|----------|-----------------|-----------|
| RV001 | error | `schemaVersion 2 is newer than this CLI (1). Update Rovue or pin schemaVersion: 1.` | config newer than the binary |
| RV002 | warning | `Unknown key 'syncRoots'. Did you mean 'includeContainer'?` | unknown top-level key |
| RV010 | error | `tree[2].target 'game.Wrokspace' does not resolve: no service 'Wrokspace'.` | bad target service |
| RV011 | error | `tree[1].src 'src/nope' does not exist.` | missing source dir (with `--strict`) |
| RV012 | warning | `tree[3].src 'src/ui' also matches tree[1] ('src'). Longest prefix wins.` | overlapping rules |
| RV013 | error | `tree[1] and tree[2] both own 'src/shared' but target different subtrees.` | ambiguous config |
| RV020 | error | `Two rules claim the same src prefix with different targets.` | §6.2 step 3 |
| RV030 | warning | `Ignoring 'src/scratch/x.luau': outside every sync rule.` | unowned disk path |
| RV031 | warning | `Ignoring 'game.Workspace.Terrain': outside every sync rule.` | unowned Studio path |
| RV040 | error | `tree[4] is a binary source with mode bidirectional: binary models cannot be written back.` | §7.1 |
| RV041 | warning | `Cannot represent 'MeshPart.MeshContent' in `.rbxmx`; export skipped unless --allow-lossy.` | lossy export |
| RV042 | warning | `Skipped 'gen/api/x.luau': rule 'api' is disk-owned.` | ownership refusal |
| RV043 | warning | `Skipped 'src/ui/x.luau': rule 'ui' is Studio-owned.` | ownership refusal |
| RV050 | error | `'src/Shared' and 'src/shared' both map to 'Shared' on a case-insensitive filesystem.` | UC12 |
| RV060 | warning | `WorldSpawn points at 'src/shared/Target' which does not exist.` | dangling instance reference |
| RV070 | error | `Place id mismatch: project 1234, Studio 9876.` | UC18 |
| RV080 | warning | `Overwrote 'src/ui/x.luau' (changed since last sync; previous hash ab12cd).` | UC25 |
| RV090 | warning | `watch.ignore pattern 'src/**/x' matches nothing.` | dead pattern |
| RV091 | error | `Rule 'shared' has no matching files.` | rule that can never fire |

---

## 11. Editor tooling: completion, linter, greying out

### 11.1 Activation rules (must not leak into non-Rovue projects)

The extension contributes a language feature only when **all** of:

1. A `rovue.yaml` was found anywhere in the workspace (`discoverRovueProjects`, which stops at the
   first project directory and skips `.git`/`target`/`node_modules`/`build`), **and**
2. The opened file is inside that project — the `rovue.yaml` itself or a `meta.yaml` under it, **and**
3. the CLI resolves (`rovue.executablePath`, a workspace `target/release|debug` build, or `PATH`).

This is the implementation as shipped: the features are registered by `activateRovueProject`, and
that function is only reached when (1) and (3) hold, so a folder that is not a Rovue project never
registers a provider at all. Otherwise: no schema injection, no diagnostics, no greyed properties, no
status bar item.

### 11.2 Two layers

* **Layer A — declarative JSON Schema.** `rovue schema --config` emits
  `https://rovue.dev/schema/v1/rovue.schema.json`; the extension injects
  `# yaml-language-server: $schema=…` (or registers `yaml.schemas` via the YAML extension when
  present) so completion, hover and validation work even without our own provider. This is the
  cheap, robust baseline and it covers 80% of the value.
* **Layer B — dynamic provider.** Completion and validation that depend on the reflection database
  and on the *current* project (rule names, `src` paths, `{dir}` expansions, enum items, property
  types, instance-reference targets).

### 11.3 `rovue.yaml` provider

| Feature | Behavior |
|---------|----------|
| Key completion | Every key in Appendix A, with a one-line doc and its default. |
| `mode` / `priority` / `ownership` / `format` | Enum item completion. |
| `target:` | Segments after `game.`: services from the reflection database + directory names discovered under the matched `src`, so `game.ReplicatedStorage.Shared` completes from the disk tree. |
| `src:` | Path completion relative to the config file; directories and `.rbxm`/`.rbxmx` files only. |
| `ignore:` / `rules[].match:` | Pattern help + inline preview: "matches 12 files" (computed live, debounced). |
| Hover | Renders the effective policy: which direction, who owns it, what wins a conflict, the resolved files. |
| Diagnostics | RV### catalogue, mapped to `DiagnosticSeverity`. |
| Code actions | Remove a legacy `schemaVersion`, rename `sync:` → `tree:`, create `src`, remove a dead `ignore` pattern, split an overlapping rule. |
| Status bar | `rovue: 12 rules · valid` (click = run `rovue check`). |

### 11.4 Greying out and property completion for `meta.yaml`

This is where the reflection database pays off. For a `meta.yaml` at path `P`:

1. Resolve the class: explicit `ClassName:` if present, otherwise inferred from the directory
   (script vs folder) exactly like `ProjectParser` does.
2. Build the valid property set from `ReflectionEngine::get_valid_properties_for_class(class)`.
3. For each key under `Properties:`:
   * Not valid ⇒ `DiagnosticSeverity.Error` + `DiagnosticTag.Unnecessary` (**greyed out**) +
     quick fix "Remove property" / "Did you mean `<canonical>`?"
     (`canonicalize_property_name` supplies the suggestion).
   * Valid but `ReadOnly`/`NotBrowsable`/`Deprecated` ⇒ `Hint` + `DiagnosticTag.Deprecated`
     (greyed, with an explanation) and a quick fix "Remove".
   * Valid, wrong type ⇒ `Error` with the expected type from `get_property_type` and a value fix
     ("expected a Color3, found a boolean").
   * Enum value not in the class's enum ⇒ `Error`, with the item list as a completion.
4. Completion inside `Properties:` offers only the missing valid properties, sorted like `rovue fmt`
   writes them, with the type and default in the detail line; `Attributes:` is free-form (with
   completion from existing attribute names in the project); `Tags:` completes from the project's
   tag set.
5. Value completion: booleans, numbers, `Color3`/`BrickColor` names, `Vector3`/`UDim2`/`CFrame`
   shapes, enum item lists, and `src/…` paths for instance references (UC13).
6. `ClassName:` completion lists `get_creatable_classes()` filtered to what can live under the
   parent implied by the path, and flags non-creatable choices (`RV014`).

The property list, types, tags and enum items all come from the reflection database, cached per CLI
version and invalidated when `rovue --version` changes. No list is written into the extension.

---

## 12. `meta.yaml` tooling specification

* File shape, order and formatting are owned by `rovue fmt`; the linter never reformats.
* Diagnostic positions map to YAML nodes (key and value ranges), so squiggles are tight.
* Every diagnostic carries fix-all metadata so "Remove all invalid properties" works on a folder.
* Schema of `meta.yaml` (generated per class): `rovue schema --meta <Class> --json` returns
  `{ properties: { name: { type, enum?, default?, readOnly, tags } }, attributes: "free", tags: [] }`.
  The extension uses it; the CLI uses the same function, so the two can never disagree.
* `rovue check` runs the same validation headlessly, so CI and the editor report identical codes.

---

## 13. Migration and compatibility

| Old | New | Handling |
|-----|-----|----------|
| `sync:` | `tree:` | Accepted forever as an alias; `rovue check` emits `RV003` ("deprecated, run `rovue fmt --migrate`"). |
| `sync_roots: false` | `includeContainer: false` on each rule | Translated on load; `RV004` suggests the explicit form. |
| `sync: [{src, target}]` | same inside `tree:` | Field names unchanged, so most configs migrate by renaming one key. |
| No `schemaVersion` | `1` | Assumed on load. The key is never written; a file that states one keeps it until `rovue fmt --migrate` removes it. |
| Default 13 services | documented fallback | Without `tree:`, the 13 place services are mirrored and nothing is reported: syncing everything is a supported choice (G1 is answered by *documenting* the fallback, not by refusing it). `rovue init` still writes an explicit tree so new projects never depend on it. |

Deprecations stay for at least one minor cycle; the VS Code extension offers a one-click migration
that rewrites the file and opens a diff.

---

## 14. Implementation phases

Each phase is independently shippable and testable.

### Phase 0 — Foundations (no behavior change)
* `crates/rovue-core/src/config.rs`: add `tree` (alias `sync`), `watch`, `rules`,
  `reconcile`; keep every current default so existing projects behave identically.
* Add `rovue schema --config` (JSON) and `rovue check` (validate only).
* Emit `RV001`–`RV004`, `RV010`, `RV030`.
* Acceptance: existing test suite green; a project with today's `sync:` produces byte-identical
  plans after Phase 0.

### Phase 1 — Explicit tree + direction + ownership
* Rule-level `mode`, `ownership`, `priority`, `includeContainer`.
* Enforce in `map_roblox_to_disk`, the watcher, `apply_studio_snapshot_to_disk`,
  `overwrite_studio_from_disk`, `handle_incoming_payload`.
* Update `rovue init --template` so new projects always get an explicit tree (the implicit
  13-service default stays for projects that never wrote one, and is never flagged).
* Acceptance: UC1, UC3, UC6, UC7, UC16 as integration tests; D1–D6 regression tests stay green.

### Phase 2 — Ignore and matching engine
* Glob matcher (§6.1) in `rovue-core` with property tests; `watch.ignore`, rule `ignore`,
  `rules:` overrides with last-match-wins; `RV012`, `RV013`, `RV020`, `RV090`, `RV091`.
* `rovue check --explain <path>` prints the full decision chain for one file.
* Acceptance: every UC8/UC9 example, plus a fuzz test proving invariants in §6.3.

### Phase 3 — Binary and XML
* `format`, file/dir sources, `rovue build`/`push` importing models, explicit export on `pull`.
* `RV040`, `RV041`; `--allow-lossy`.
* Acceptance: UC10 golden files (a small `.rbxm` and `.rbxmx` fixture committed under
  `crates/rovue-core/tests/fixtures/`), round-tripped through Studio in the E2E suite.

### Phase 4 — Safety
* Journal + `rovue undo`; `--dry-run` everywhere; prune guard already shipped (D4) extended with
  `RV080` reporting and per-rule "expected instance count" sanity check.
* Acceptance: kill a sync mid-way and `rovue undo` restores the previous tree; a dry-run writes
  nothing (asserted by mtime/hash of the whole tree).

### Phase 5 — Editor layer A
* Generated JSON Schema, `$schema` injection, `yaml.schemas` registration, activation rules (§11.1).
* Diagnostics from `rovue check --json` piped into a `DiagnosticCollection`.
* Acceptance: opening a non-Rovue folder shows nothing; opening a Rovue project completes keys and
  flags a typo'd target; `npm run test:logic` covers the activation predicate.

### Phase 6 — Editor layer B (dynamic completion + greying out)
* Providers for keys, targets, srcs, patterns, classes, properties, enums, values, references (§11.3–§11.4).
* Quick fixes and fix-all; status bar.
* Acceptance: a recorded test harness asserts the completion list and diagnostics for three fixture
  projects; D5-style rule enforced by a test that fails if the extension embeds a class list.

### Phase 7 — CI and team workflows
* `rovue check --ci --json`, `rovue diff`, `rovue doctor` (paths, ports, protocol, permissions,
  ReflectionDB version), `rovue.local.yaml` merge with `--explain`.
* Acceptance: a GitHub Actions job in `docs/ci-example.yml` runs check + test on a fixture repo.

---

## 15. Test strategy

| Level | Scope | Examples |
|-------|-------|----------|
| Unit | mapping, globs, precedence, ownership matrix, diagnostics | `crates/rovue-core/src/{sync,diff,config}.rs` test modules |
| Property | mapping round trip, glob invariants, no path escapes | `proptest` over generated trees |
| Golden | config ⇄ plan, `check --json`, `meta.yaml` diagnostics | `crates/rovue-core/tests/` |
| Regression | D1–D6 (all already have failing-before/passing-after tests) | listed in §3 |
| Integration | live protocol with a fake Studio client (the Node probe pattern used this week) | a new `rovue test --offline` |
| E2E | real Studio through `rovue test` | extended with a binary-model case |
| Editor | activation predicate + completion snapshots | `editors/vscode/tests/` |

Rule: a fix for a defect ships with a test that fails before it and passes after.

---

## 16. Performance budgets

| Operation | Budget | Measured how |
|-----------|--------|--------------|
| Watch event → payload decided | ≤ 10 ms median | criterion bench on 5k files |
| Mapping one path | ≤ 5 µs | bench, cached canonical roots |
| Full `check` on a 5k-instance project | ≤ 1 s | bench |
| Diff modal open with 5k diffs | ≤ 150 ms | plugin-side timing |
| Completion response in the editor | ≤ 50 ms p95 | provider timing (cached schema) |
| Snapshot chunk transfer | ≤ 200 instances/chunk (current) | protocol test |

---

## 17. Open questions and recommended answers

1. **`tree:` vs `sync:`** — recommend `tree:`, alias `sync:` forever (cheap, no breakage).
2. **Default rules when `tree:` is absent** — recommend *error* with templates
   (`rovue init --template service|place|empty`). Silent mirroring is the biggest footgun we have.
3. **One project = one place?** — recommend yes for v1; multi-place via two configs/two ports is
   documented, not built.
4. **Do we write into `.rbxm` sources at all?** — recommend no, ever.
5. **`mode: manual`** — keep, but define it precisely: neither watcher direction emits; only
   `rovue push`/`pull`/`sync` do.
6. **Attribute/tag filtering** — recommend opt-in lists per rule (UC14) rather than "everything",
   so unrelated tooling does not churn files.
7. **Journal retention** — recommend last 10 journals or 7 days, whichever is larger, under
   `.rovue/` (gitignored).
8. **Language of this doc and of new diagnostics** — English in the repo; a translated mirror can
   live in `docs/i18n/` later.
9. **Glob dialect** — recommend closing the set in §6.1 and refusing anything else (`RV092`) so
   behavior is never "whatever the crate did".
10. **Should `check` require Studio?** — no: `--offline` is the default in CI, `--with-studio`
    additionally validates `place_id` and the live tree.

---

## Appendix A: full key reference

### `rovue.yaml`

| Key | Type | Default | Notes |
|-----|------|---------|-------|
| `schemaVersion` | int | `1` | Accepted on read, never written. A newer value than the CLI ⇒ `RV001`; `rovue fmt --migrate` drops the line. |
| `name` | string? | folder name | Shown in the plugin. |
| `version` | string | `0.0.0` | Forwarded in the handshake. |
| `root` | path | `src` | Default `src` for rules that omit it; also the default watch root. |
| `port` | u16 | `7683` | 1–65535. |
| `place_id` | u64 | `0` | `0` = any place. |
| `mode` | enum | `bidirectional` | `bidirectional`, `toStudio`, `toDisk`, `manual`. |
| `priority` | enum | `ask` | `ask`, `disk`, `studio`. |
| `reconcile` | bool | `true` | Whether the diff modal may open. |
| `watch.debounce` | duration | *to be fixed in Phase 2* (proposal: 50–150 ms) | Burst collapse window. Today notify's own coalescing plus the 30 s `DUPLICATE_PAYLOAD_WINDOW` in `server.rs` do this job; the key exists to make it tunable and explicit. |
| `watch.followSymlinks` | bool | *to be fixed in Phase 2* (proposal: `false`) | Today `notify::Config::default()` decides. Loops must be fatal. |
| `watch.ignore` | glob[] | `[]` | Terminal exclusions. |
| `tree[]` | rule[] | **required** | See below. |
| `rules[]` | override[] | `[]` | `{ match, mode?, ownership?, priority?, ignore? }`. |
| `tools` | map | `{}` | Interop hints (`rojo`, `wally`, `luau-lsp` paths). Reserved. |

### `tree[]` entry

| Key | Type | Default | Notes |
|-----|------|---------|-------|
| `name` | string? | generated | Used by `rovue.local.yaml` merges and diagnostics. |
| `src` | path or file | `root` | Directory, or `.rbxm`/`.rbxmx` with `format`. |
| `target` | roblox path | — | `game.<Service>[.<Child>…]`. |
| `mode` | enum | global | Direction. |
| `ownership` | enum | `shared` | `shared`, `disk`, `studio`, `vendor`. |
| `priority` | enum | global | Conflict winner. |
| `format` | enum | `auto` | `luau`, `binary`, `xml`, `auto`. |
| `includeContainer` | bool | `true` | Mirror the target instance itself. |
| `ignore` | glob[] | `[]` | Additional exclusions inside this rule. |
| `attributes` | string[]? | all | Sync only these attributes. |
| `tags` | string[]? | all | Sync only these tags. |
| `locked` | bool | `false` | Read-only in the editor and in operations. |

### `meta.yaml`

| Key | Type | Required | Notes |
|-----|------|----------|-------|
| `ClassName` | string | yes | Canonicalised; validated (RV014). |
| `Properties` | map | no | Validated per class; greyed when invalid (RV015–RV017). |
| `Attributes` | map | no | Free-form names, scalar values. |
| `Tags` | string[] | no | Completed from the project's tag set. |

---

## Appendix B: worked example projects

### B1 — Plugin project (this repository)

```yaml
name: Rovue
root: src
tree:
  - src: src
    target: game.Workspace.Rovue
    ignore:
      - "**/*.rbxm"
watch:
  ignore: ["build/**", "**/*.rbxl.lock"]
```

### B2 — Game with designers and generated code

```yaml
name: SwordGame
root: src
priority: ask
watch:
  ignore: ["**/_scratch/**", "**/*.bak"]
tree:
  - { name: shared,  src: src/shared,  target: game.ReplicatedStorage.Shared }
  - { name: server,  src: src/server,  target: game.ServerScriptService.Game }
  - { name: client,  src: src/client,  target: game.StarterPlayer.StarterPlayerScripts.Game }
  - { name: ui,      src: src/ui,      target: game.StarterGui.App,   mode: toDisk, ownership: studio }
  - { name: gen,     src: gen/api,     target: game.ReplicatedStorage.Api, mode: toStudio, ownership: disk }
  - { name: models,  src: vendor/models, target: game.ReplicatedStorage.Models, ownership: vendor }
rules:
  - { match: "src/shared/Packages/**", ownership: vendor }
  - { match: "gen/**", mode: toStudio, ownership: disk }
```

### B3 — Minimal service sync for a library

```yaml
name: CommonLib
root: src
tree:
  - src: src
    target: game.ReplicatedStorage.CommonLib
    ownership: disk
```

---

## Appendix C: definition of done for this plan

* `rovue check` on all three appendix projects: zero errors, zero unexpected warnings.
* Every UC in §8 has an automated test.
* The editor shows nothing in a non-Rovue folder, and shows completion + diagnostics + greying out
  in all three appendix projects.
* No hardcoded service, class or property list remains anywhere in `crates/**` or `plugin/**`;
  a test fails if one is reintroduced.
* A failed sync is always reversible with `rovue undo`.

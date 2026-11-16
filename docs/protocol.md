# Rovue sync protocol

## Envelope

Every sync message uses the following JSON envelope:

```json
{
  "protocolVersion": 1,
  "transactionId": "uuid",
  "source": "ROVUE_SERVER",
  "action": "CREATE_INSTANCE",
  "data": {}
}
```

`protocolVersion` is required on every message. The version is centralized in the Rust core and the plugin network client and is enforced in both directions: the server drops payloads that advertise an incompatible version, and the plugin aborts the session when the server handshake advertises one it does not speak. There is no leniency for missing or older versions.

## Handshake fields

`SYNC_HANDSHAKE.data` carries the resolved project configuration:

- `protocolVersion` — the server's protocol version;
- `name`, `version`, `placeId` — project identity (a non-zero `placeId` must match the open place);
- `syncMode` — `bidirectional`, `toStudio`, `toDisk`, or `manual`;
- `priority` — `ask`, `disk`, or `studio`;
- `reconcile` — whether Studio should collect an initial snapshot and open the reconciliation
  widget. It is `true` only for `bidirectional` projects with `priority: ask`; forced
  `push`/`pull` runs and automatic conflict policies set it to `false`;
- `syncRoots`, `sync`, and `reflectionProperties` — sync scope and the reflected property map.

## What a connection does

A connection is not a conflict resolution. On connect the server applies the project's
`mode` and `priority` instead of pushing the disk unconditionally:

- `toStudio`, or `bidirectional` with `priority: disk` — the disk tree is sent to Studio;
- `toDisk`, or `bidirectional` with `priority: studio` — the server sends `REQUEST_SNAPSHOT`
  and writes the answer to disk;
- `bidirectional` with `priority: ask` — nothing is written; with `reconcile: true` Studio
  sends its snapshot and the diff modal decides. Without a modal (`reconcile: false` or
  `serve --no-reconcile`) the disk is the default winner;
- `manual` — nothing until an explicit `push`/`pull`.

A server started by a forced `push`, `pull`, or `sync` is headless: it sends nothing on
connect, because the command that started it sends the transfer it wants immediately
afterwards. Acting first would race that decision (a connect push during `pull` would
recreate on Studio what the pull is about to delete on disk).

## Current actions

- `SYNC_HANDSHAKE`
- `CLIENT_HELLO`
- `CREATE_INSTANCE`
- `UPDATE_PROPERTY`
- `UPDATE_SCRIPT`
- `REMOVE_INSTANCE`
- `RENAME_INSTANCE`
- `LOG_MESSAGE`
- `RUN_TESTS` (sent by the CLI test runner to the Studio plugin)
- `TEST_RESULT` (sent by the Studio plugin for each test step)
- `TEST_TRACE` (server-side diagnostic trace delivered to the CLI test runner)
- `PUSH_TRIGGER`
- `ACK`
- `FORCE_OVERWRITE_DISK`
- `FORCE_OVERWRITE_STUDIO`
- `STUDIO_SUPERSEDED` (sent by the server when another Rovue plugin already owns the
  session; the receiver stops syncing. `CLIENT_HELLO` carries `pluginVersion` for this
  arbitration, and the newest version wins; equal versions keep the first connection.)

Unknown actions must be rejected or reported instead of being silently interpreted as a different action.

## Protocol rules

1. Every envelope must carry the current `protocolVersion`; a payload with a missing or different version is rejected before it can touch synchronized state.
2. Existing action names and payload keys must not be renamed without a protocol version change.
3. Envelope fields that both peers exchange are mandatory; they are not made optional "just in case".
4. `transactionId` identifies one logical change and must be preserved in acknowledgements.
5. Path mapping belongs to the configuration/path-mapping layer, not to individual plugin features.
6. Conflict resolution and acknowledgement semantics are still being hardened; the current version is a compatibility baseline, not a claim of complete distributed transaction semantics.

## Studio test runner

`rovue test` starts an isolated local server session, creates a temporary fixture under `src`, and sends `RUN_TESTS` steps through the same WebSocket connection used by the plugin. The plugin replies with a `TEST_RESULT` carrying the step identifier, pass/fail status, and diagnostic message. Filesystem and Studio-originated sync events are mirrored as `TEST_TRACE` messages so the CLI can assert anti-echo behavior as well as final state. A trace contains the direction, action, path, original transaction id, and a deterministic payload fingerprint:

```json
{
  "direction": "STUDIO_TO_DISK",
  "action": "UpdateProperty",
  "path": "game.Workspace.Part",
  "transactionId": "uuid",
  "fingerprint": "0123456789abcdef"
}
```

The runner refuses to start when port 7683 is already occupied, and only terminates the server process it spawned.

The handshake carries a `verbose` boolean. It is `false` by default and becomes `true` only when the server was started with `rovue serve --verbose` or the test runner was started with `rovue test --verbose`. The plugin, including its network, sync, and test-runner diagnostics, stays silent when this flag is false. Roblox scripts can still write their own messages to Studio's native Output window; Rovue does not intercept or suppress application-level logging.

The fixture covers initial disk-to-Studio sync, properties and Roblox value types, scripts and source, attributes, tags, instance references, Studio-to-disk persistence, rename/move/delete propagation, conflict timing, reconnect handling, sync-scope isolation, and cleanup. Suites can be selected with `--suite orchestration,cleanup,multi-scope,windows-paths,advanced-types,references,diagnostics`; `--suite all` runs every suite. Windows-path scenarios normalize extended (`\\?\\`) paths, separators, spaces, and Unicode before comparing workspace references. Use `rovue test --timeout <seconds>` to change the per-step timeout (the complete session also has a bounded global deadline), `--verbose` to enable plugin/server diagnostics, or `--keep-fixture` to retain the disk fixture for debugging. A persistent `.rovue-e2e-cleanup.json` guard records the active fixture and is removed only after a successful session; the next run detects guarded or `__rovue_e2e_*` directories, removes their disk copies, and asks Studio to remove matching orphan instances before starting new scenarios. Use `rovue test --cleanup-only` to perform only that cleanup. A connected Studio plugin is required when orphan Studio instances need removal; the command also attempts Roblox cleanup after a failed scenario.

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

`protocolVersion` is optional when reading messages so older plugin messages remain valid. New server messages advertise the current version. The protocol version is centralized in the Rust core and the plugin network client.

## Current actions

- `SYNC_HANDSHAKE`
- `CLIENT_HELLO`
- `CREATE_INSTANCE`
- `UPDATE_PROPERTY`
- `UPDATE_SCRIPT`
- `REMOVE_INSTANCE`
- `RENAME_INSTANCE`
- `LOG_MESSAGE`
- `TEST_RESULT`
- `PUSH_TRIGGER`
- `ACK`
- `FORCE_OVERWRITE_DISK`
- `FORCE_OVERWRITE_STUDIO`

Unknown actions must be rejected or reported instead of being silently interpreted as a different action.

## Compatibility rules

1. New envelope fields must be optional when reading.
2. Existing action names and payload keys must not be renamed without a protocol version change.
3. `transactionId` identifies one logical change and must be preserved in acknowledgements.
4. Path mapping belongs to the configuration/path-mapping layer, not to individual plugin features.
5. Conflict resolution and acknowledgement semantics are still being hardened; the current version is a compatibility baseline, not a claim of complete distributed transaction semantics.

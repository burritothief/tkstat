# Log ingestion

## Convert source events to requests

Discover Claude JSONL files under the projects directory, including nested subagent logs. Discover Codex JSONL files under the `sessions` directory of the Codex home. Keep the provider in the request identity. Two providers can supply the same request ID.

| Source | Accepted event | Request identity and duplicate rule |
| --- | --- | --- |
| Claude Code | An assistant entry with usage, a timestamp, a nonempty request ID, and a nonempty model ID other than `<synthetic>` | Use the provider and `requestId`. Keep the observation with the greatest output-token count. Keep the existing observation on a tie. |
| Codex | An `event_msg` with a `token_count` payload, a timestamp, a known model ID from context, and per-event usage | Build the ID from the session ID, canonical timestamp, input, cached input, output, reasoning output, and processing mode. Count a repeated event once. |

For Codex, read `info.last_token_usage` first. The parser also accepts `response.usage` and top-level payload `usage`. Do not add cumulative session counters to per-event usage. Session metadata and turn context supply the current session, project directory, model, and processing mode. If session metadata omits the ID, derive it from the filename. Use the 36-byte suffix if it starts at a character boundary and contains four hyphens. Otherwise, use the full file stem.

For Claude, a later observation can replace a request from an earlier sync. Replace its billing components and derived cost in the same transaction. Report the count of newly inserted request IDs. A replacement adds zero to that count.

## Resume a file

1. Look up the checkpoint by provider and path. Skip a fully consumed file if its size and modification time in seconds match the checkpoint.
2. Resume at the first unread byte of an appended file. Read from the start if the file is smaller than the saved size or offset. Also restart if a fully consumed file keeps its size but changes its modification time. A same-size replacement with the same modification time can escape detection.
3. Consume complete JSONL records. Accept a valid final record without a newline. Keep an incomplete trailing record for the next sync. An ordinary sync can advance past a malformed newline-terminated record and report a warning.
4. Save the offset and any Codex parser context with the usage rows. The context must describe the same byte position as the offset. For a legacy Codex checkpoint without context, replay the prefix and emit only events at or beyond the saved offset.

A normal sync retains cached requests when the source disappears. A file read failure produces a finding and leaves that file's checkpoint in place. A discovery or database error aborts the sync transaction.

## Rebuild selected providers

A CLI sync uses one transaction for all selected providers. A forced rebuild replaces their usage and checkpoints from the current source files. Preserve pricing and the usage of other providers. Roll back if a selected scan fails, contains a malformed line, or ends with an incomplete record. Roll back if a provider has cached usage and discovery finds no source files. An unavailable provider with no cache can be skipped during an all-provider rebuild. An explicitly selected unavailable provider causes the rebuild to fail.

A successful rebuild removes requests that no longer have a source record.

## Acceptance cases

- Ingest a request at 12 output tokens. Append an observation at 37, then one at 20. The final cache must have one request with 37 output tokens and the same cost as a single pass over the file.
- Cache both providers. Rebuild only Claude. The Codex requests and checkpoints must survive.
- Rebuild both providers. Make the second scan fail. Verify the first provider's original data as well.
- Append a Codex token event with no repeated model metadata. A saved context and a legacy offset must produce the same request.

The [sync implementation](../src/ingest/mod.rs) owns the transaction. The [cross-run CLI tests](../tests/e2e_cache.rs) exercise these cases with synthetic logs.

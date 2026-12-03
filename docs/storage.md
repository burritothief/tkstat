# Storage and upgrades

## Ownership of stored data

SQLite is the local store. A sync needs request-level uniqueness, durable file positions, and a transaction that covers both. Report queries aggregate stored rows. A warm report can skip unchanged source files.

| Table | Meaning | Rule for changes |
| --- | --- | --- |
| `token_usage` | One request per provider and request ID | Keep the exact model ID and the model family in separate fields. SQLite generates `total_tokens`. |
| `file_state` | File size, modification time, committed offset, and optional parser context per provider and path | Commit a checkpoint with the requests it covers. |
| `usage_billing_components` | Billable token counts and pricing dimensions for each request | Replace these records when a newer observation wins. |
| `pricing_intervals` and `pricing_sources` | Effective-dated rates and their source metadata | Preserve the local catalog during a usage rebuild. |
| `usage_costs` and `pricing_state` | Derived request cost, status, and provider pricing generation | Reprice affected requests after a usage change. Reprice the affected provider after a catalog change. |
| `integrity_state` | Status of the billing components | Preserve a pre-existing dirty state unless the repair verifies integrity. |
| `schema_version` | Version of the database layout | Commit the version with the migration. |

Store usage timestamps and pricing boundaries in canonical UTC RFC 3339 form. Use the shared timestamp formatter for writes. Accept stored timestamps only in the representation that the formatter produces, including its `+00:00` offset. Apply the report time zone only when computing dates and labels.

## Open and upgrade

| Initial state | Required result |
| --- | --- |
| New on-disk database | Create the schema and seed bundled pricing in the same migration transaction. |
| New in-memory database | Create the schema with an empty catalog. Tests can install specific rates or seed the bundled catalog. |
| Current schema | Keep the usage and local catalog. |
| Version 15 | Add a nullable parser-context column. Preserve usage, file offsets, and pricing. Commit version 16. |
| Earlier schema | Apply the migration for that version. Versions before 8 rebuild the usage cache. Version 8 backfills billing components from stored usage. |
| Version above the supported version | Return an upgrade error before changing journal mode or writing data. |
| Version read error | Propagate the error. Only an absent version table or empty version row set represents an uninitialized version. |

Use a transaction for schema and data changes. A failure must leave the old version and its data together. For a new migration, test the transition from a database that has the previous layout and actual rows. Include an assertion about the data that must survive.

## Verification

The [migration tests](../src/db/schema.rs) check old schemas, normalization, and rollback. The [cache tests](../tests/e2e_cache.rs) check the v15 checkpoint upgrade and compare the database bytes before and after a refused write. The [component integrity test](../tests/e2e_component_integrity.rs) checks the CLI response to damaged billing data.

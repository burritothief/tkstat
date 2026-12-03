# AGENTS.md

## Project

`tkstat` reports Claude Code and Codex usage from local JSONL session logs. It stores request records in SQLite and renders terminal tables, charts, and structured reports.

## Build and test

Run these checks before each commit.

```sh
cargo build --release --locked
cargo test --locked
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo fmt --all -- --check
```

The release binary is `target/release/tkstat`. Use in-memory SQLite for database tests. Use synthetic logs in isolated temporary directories for filesystem and CLI tests.

## Architecture

- `main.rs` parses a command. `cli.rs` resolves flags, columns, report format, and table pricing requirements before database access. `app.rs` executes the command and routes its output.
- `ingest/` discovers sources and adapts provider-specific JSONL records. Claude keeps the observation with the largest output count for each request across syncs. Codex keeps session and turn context with the safe byte offset. A pre-v16 cursor replays the prefix once on the next append.
- `domain/` defines usage records, periods, normalized billing components, and provider identity.
- `db/` owns migrations, transactions, pricing, and aggregation. A sync commits usage, billing components, costs, and offsets together. A forced rebuild replaces the selected providers inside that transaction. Unavailable cached sources and scan failures roll the rebuild back.
- `db/query.rs` selects the displayed periods and calculates table totals. Count distinct sessions across the displayed groups when reporting sessions. Preserve local calendar boundaries and daylight-saving transitions.
- `render/` formats reports. JSON and CSV use numeric costs when requested. Tables with default columns can display `N/A` when a rate is missing.
- `diagnostics.rs` gathers read-only inventory for `--doctor`. `budget.rs` evaluates thresholds against priced periods.

New on-disk databases include the bundled catalog. Effective-dated pricing intervals and normalized components determine the cost. A provider generation identifies the materialized request costs that belong to that catalog. See [the pricing design](docs/pricing-architecture.md).

## Code Standards

### Naming

- Use `creation`/`read` terminology for cache tokens, matching the Anthropic API. The API field `cache_creation_input_tokens` maps to our `cache_creation_tokens`. The column header abbreviation is `cache cr`.
- Field names should be concise: `cost_usd` not `estimated_cost_usd`, `period` not `period_label`.
- Module names should be specific: `domain/` not `model/`, `usage.rs` not `tokens.rs`, `pricing.rs` not `cost.rs`.
- Serde deserialization types for JSONL use the `Jsonl` prefix (`JsonlEntry`, `JsonlMessage`, `JsonlUsage`), not `Raw`.
- Public API functions should be descriptive at the call site: `ingest::sync()` not `ingest::run()`.

### Error Handling

- Use `anyhow::Result` everywhere. The crate is a CLI, not a library consumed by others, so structured error types add no value. Use `anyhow::bail!` for early returns with context.
- **Never swallow errors**: no `.filter_map(|r| r.ok())` on iterators of Results. Use `.collect::<Result<Vec<_>, _>>()?` to propagate.
- **No `.expect()` or `.unwrap()` in non-test code** unless the invariant is trivially provable (e.g., `NaiveDate::from_ymd_opt(2026, 1, 1).unwrap()`). Prefer returning `Option`/`Result` or using `match`-based static lookups.

### Types and Traits

- Implement `FromStr` instead of inherent `from_str` methods. This enables `.parse::<T>()` and clap integration.
- Implement `Display` for types that need string representation.
- Derive `Serialize` on types that need JSON output rather than manually constructing `serde_json::Value`.
- Use enums with `clap::ValueEnum` for CLI options with fixed choices. Never match on raw strings from CLI args.
- Prefer static dispatch (`&'static T`, match arms) over HashMap for small fixed lookup tables (e.g., pricing).

### Performance

- No async. This is a sync CLI targeting <50ms response time.
- Minimize allocations in hot paths. Process complete JSONL records and keep the trailing partial record for the next sync.
- Let SQLite do aggregation (`GROUP BY`, `SUM`). Don't fetch all rows into Rust and aggregate in-memory.
- Pre-compute derived values at ingest/refresh time so report queries can aggregate materialized rows directly.

### Dependencies

Keep dependencies small. Use the existing synchronous stack. SQLite is bundled with the binary. The default `network-pricing` feature enables HTTP for explicit pricing refreshes. Reports and bundled catalog operations must work offline. See `Cargo.toml` for the dependency list.

## Testing

- Every module has inline `#[cfg(test)]` tests. If you add a function, add tests for it.
- Keep tests isolated from the network and user data. Use `Database::open_in_memory()` for DB tests. Use synthetic JSONL byte strings for parser tests.
- Tests must not contain personal information, real usernames, or real local paths. Use generic names like `/home/alice/.claude/projects/...`.
- Test edge cases: empty data, single row, malformed JSON lines, zero values, missing fields.
- Run `cargo test` before every commit. Zero failures, zero warnings.
- Run `cargo clippy -- -D warnings` before every commit.

## SQLite Schema

Schema version is tracked in a `schema_version` table. Add a migration for each supported upgrade path. Preserve user pricing and cached usage when the schema permits it. Refuse to write a newer schema. Bump the version constant in `schema.rs` if you change the schema.

The `total_tokens` column is `GENERATED ALWAYS AS (...) STORED` — never write to it directly.

## Version Control

- Prefer Jujutsu (`jj`) over Git whenever `jj` is available. This project uses a colocated Jujutsu/Git checkout. For an existing Git checkout without `.jj`, run `jj git init --colocate` first.
- Use `jj status`, `jj diff`, `jj log`, and `jj commit` for routine work. Fall back to Git when `jj` is unavailable or an operation is not supported by Jujutsu.
- Use `jj git fetch --remote origin` to fetch. Track the relevant remote bookmark with `jj bookmark track <name>@origin`, move the local bookmark to the completed revision, and push it explicitly with `jj git push --remote origin --bookmark <name>`.
- Run the required build, test, and Clippy checks explicitly before committing with `jj`; do not rely on Git commit hooks to run them.

## Commit Style

- Write commits in imperative mood: "Add heatmap renderer" not "Added heatmap renderer".
- Keep commits focused. One logical change per commit.
- Run tests before committing.

# Contributor instructions

`tkstat` is a synchronous Rust CLI. It reads Claude Code and Codex session logs, stores usage in SQLite, and reports tokens and cost.

## Before a change

Read the [specification index](docs/README.md). Use the specification for the behavior you will change. For example, a new provider needs rules for request identity, display totals, and billable components. When a change affects a specified result, update the specification and its acceptance test in the same change.

| Area | Implementation | Specification |
| --- | --- | --- |
| Commands and output | `src/cli.rs` validates arguments. `src/app.rs` dispatches commands. `src/main.rs` returns the process exit status. `src/render/` formats results. | [Command interface](docs/command-interface.md) |
| Source logs | `src/ingest/` discovers files, parses events, and coordinates sync. `src/db/ingest.rs` stores requests and billing components. | [Ingestion](docs/ingestion.md) |
| Database | `src/db/schema.rs` owns migrations. `src/db/mod.rs` opens the database. | [Storage and upgrades](docs/storage.md) |
| Reports | `src/db/query.rs` selects and aggregates rows. `src/budget.rs` evaluates thresholds. `src/diagnostics.rs` gathers the doctor inventory. | [Reports](docs/reports.md) and [command interface](docs/command-interface.md) |
| Rates and costs | `src/domain/` defines provider identity, usage, and billing components. `src/db/` stores rates and computes request costs. | [Pricing rules](docs/pricing-architecture.md) and [catalog maintenance](docs/pricing-catalog.md) |

## Names and Rust documentation

- Use the same term at each boundary. A *model family* groups models for a filter. A *model ID* identifies the exact model used for pricing. Use *provider selection* for the CLI choice that can include all providers.
- Include units when the value could be ambiguous. Examples include `cost_usd`, `size_bytes`, and `mtime_secs`. Use `cache_creation_tokens` and `cache_read_tokens` for Claude counts. Use `cached_input_tokens` for the Codex subset of input.
- Choose public names that read clearly at the call site, such as `ingest::sync`. Check CLI spellings, JSON fields, and existing Rust callers before a rename. Use the `Jsonl` prefix for Claude JSONL deserialization types.
- Use `//!` to explain a module boundary. Use `///` to document a public contract. Document units, failure conditions, side effects, or an example when the signature leaves them unclear. Use `//` for a local constraint, such as why a checkpoint and its parser context must match.
- Use short, active sentences in code comments and specifications. Omit comments that only repeat the code.

## Implementation

- Keep argument validation ahead of database access. Use typed enums for fixed choices. Use `clap::ValueEnum`, `FromStr`, `Display`, and Serde derives where they match the interface.
- Use `anyhow::Result` at I/O and command boundaries. Add context that identifies the failing operation. Propagate unexpected errors. Represent expected absence with `Option`. Handle malformed log lines as specified for the current sync mode.
- Avoid `unwrap` and `expect` outside tests unless the invariant is evident at the call site.
- Keep the synchronous startup path short. Aim for a warm report in under 50 ms. Limit allocations while parsing logs. Use SQLite for grouping and summation. Read materialized costs for reporting. Prefer static dispatch for small fixed sets.
- Keep dependencies small. Keep HTTP behind the `network-pricing` feature. Reports, bundled pricing, and catalog import must work offline.
- For a schema change, increment `SCHEMA_VERSION` and implement the upgrade for supported versions. Test which data survives. Let SQLite compute generated columns such as `total_tokens`.

## Verification

Run these checks before each commit. CI also checks the minimum Rust version declared in [Cargo.toml](Cargo.toml) and runs tests on Linux, macOS, and Windows.

```sh
cargo fmt --all -- --check
cargo build --release --locked
cargo test --locked
cargo clippy --all-targets --all-features --locked -- -D warnings
```

Check both feature configurations when a change affects them. Build the Rust documentation when you change public API docs or links.

```sh
cargo check --all-targets --all-features --locked
cargo check --all-targets --no-default-features --locked
RUSTDOCFLAGS="-D warnings" cargo doc --all-features --no-deps --locked
```

Test new functions in the affected module. Use in-memory SQLite and synthetic JSONL for unit tests. Use isolated temporary directories for file operations and black-box CLI tests. Keep the suite independent of live providers, personal paths, and user logs. Cover the relevant empty, malformed, missing, and zero-value cases. See the [integration test guide](tests/README.md). For packaging changes, verify the [release artifacts](docs/releases.md).

## Version control

Use Jujutsu in this repository. Fetch the target with `jj git fetch --remote origin`. Use a separate workspace for a nontrivial change. Inspect the revision and diff before each commit.

Keep one logical change per commit. Use `<scope>: <imperative summary>` with a lowercase summary. For an authorized PR, verify the base and head, push its bookmark explicitly, and use `gh` to create or update the draft.

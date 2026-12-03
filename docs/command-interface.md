# Command interface

## Validate a command

Parse flags and resolve the action, report format, columns, and cost policy before opening the database. Reject an unknown column or an inverted date range before a forced rebuild can change stored data. Keep report mode and output format separate when adding a flag. For example, `--by-model --json` selects model groups and renders them as JSON.

The default command synchronizes both providers and prints a daily table. `--provider claude` and `--provider claude-code` select the same source. Store and emit the canonical ID `claude-code`. The other canonical ID is `codex`. The CLI selection `all` includes both providers. The aggregate display label is `all providers`.

## Resolve paths

Use the first applicable entry in each row. An explicit environment override selects that path even when the source is missing.

| Path | Resolution order |
| --- | --- |
| Claude projects | `--data-dir`, then `CLAUDE_CONFIG_DIR/projects`, then an existing `claude/projects` under the platform config directory, then an existing `~/.claude/projects` |
| Codex home | `CODEX_HOME`, then an existing `~/.codex` |
| SQLite file | `--db`, then `TKSTAT_DB`, then `tkstat/tkstat.db` under the platform local data directory |

For a report, `--data-dir` must identify an existing projects directory. `--doctor` can inspect an explicitly supplied missing path. If the platform local data directory is unavailable, use `.local/share` under the home directory. If the home directory is also unavailable, use the current directory as its base.

## Output and exit status

Write the requested output to stdout. Write sync progress, budget warnings, and runtime errors to stderr. A pricing failure in a strict report must leave stdout empty. Diagnostic commands can print their findings before returning a failure status.

| Exit status | Condition |
| --- | --- |
| 0 | Successful command, help, version, or a broken output pipe |
| 1 | Runtime failure, a blocking doctor finding, or a pricing audit error |
| 2 | Invalid command-line arguments |

`--doctor` and `--pricing-audit` inspect the database without creating it or ingesting logs. An absent database is a warning for the doctor and an error for the pricing audit. A doctor warning about an unavailable source alone does not cause a failing exit status.

## Machine-readable reports

- For tabular JSON, emit an array of rows. Use `period` for the group label, including a project or model group. Omit optional group metadata when it is absent. An empty report is `[]`.
- For CSV, emit `period` first. Include `provider`, `model_id`, and `project` in that order when any displayed row supplies the field. Then emit the requested metric columns in order. Use raw integer counts and six decimal places for USD. Quote fields that contain a comma, quote, or line break. Double each quote inside a quoted field.
- For a nonempty text table, show a footer beneath the displayed rows. JSON and CSV contain the rows only. Keep the human-readable units and dollar sign out of numeric export fields.
- Preserve the order of the nine fields in `--oneline` output. They contain the provider label, total tokens, input, output, cache reads, cache creation, cost, requests, and sessions. This format uses display units.
- The JSON result depends on the action. The doctor emits an inventory object. The pricing audit emits an array of findings. The budget report emits an array of budget rows. Cost explanation emits an object with the cost, component count, confidence, and assumptions.

### Tabular field names

| Values | Fields | Representation |
| --- | --- | --- |
| Group identity | `period`, `provider`, `model_id`, `project` | Text. Only `period` is required in every row. |
| Token counts | `input_tokens`, `output_tokens`, `cache_creation_tokens`, `cache_read_tokens`, `cached_input_tokens`, `reasoning_output_tokens`, `total_tokens` | Integers. The provider determines which counts overlap. |
| Price | `cost_usd` | Numeric USD. |
| Activity | `request_count`, `session_count` | Integers. See the [session counting rule](reports.md). |

JSON includes all metric fields. CSV includes the selected metrics. For example, read the [Claude API fixture](../tests/fixtures/claude/api) into a new database. With `--provider claude --utc --csv --columns total,reqs,sessions`, stdout must contain these two lines.

```csv
period,provider,total_tokens,request_count,session_count
2026-02-02,claude-code,36,1,1
```

## Verification

Check validation in [the CLI parser](../src/cli.rs) and dispatch in [the application](../src/app.rs). Run `cargo test --test e2e_output_modes --test e2e_provider_diagnostics --test e2e_cache --locked`. For a format change, check the exit status, stdout, and stderr separately.

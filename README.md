# tkstat

A terminal-based token usage monitor for Claude Code and Codex, inspired by [vnstat](https://github.com/vergoh/vnstat).

Claude Code and Codex write session logs as JSONL files, but there's no built-in way to see how many tokens you're burning across days, weeks, or months. `tkstat` parses JSONL logs into a local SQLite database, then queries it.

## Install

Download a prebuilt archive for macOS, Linux, or Windows from the
[latest GitHub release](https://github.com/burritothief/tkstat/releases/latest), or install the
current release with Cargo:

```
cargo install --git https://github.com/burritothief/tkstat --tag v0.4.4 --locked tkstat
```

To build a local checkout from source:

```
cargo build --release
./target/release/tkstat
```

## Usage

```
tkstat              # daily usage (default)
tkstat -5           # 5-minute resolution
tkstat -h           # hourly
tkstat -m           # monthly
tkstat -y           # yearly
tkstat -t 10        # top 10 days by token volume
tkstat -s           # short summary
tkstat --heatmap    # GitHub-style contribution calendar
tkstat --chart      # braille time-series chart
tkstat --by-model   # usage grouped by exact model id
tkstat --by-provider # usage grouped by provider
tkstat --by-project # usage grouped by project
tkstat --provider codex --by-model  # Codex usage by exact model id
tkstat --utc -d      # daily usage with UTC calendar buckets
```

### Useful examples

A first run installs bundled pricing offline and ingests the available logs.

```
tkstat
tkstat --by-provider
tkstat --pricing-audit
```

Compare where usage is coming from:

```
tkstat --by-provider
tkstat --by-model --limit 20
tkstat --by-project --columns total,cost,reqs,sessions
```

Focus on one provider, model, project, or date range:

```
tkstat --provider codex --by-model --columns input,cached_input,output,reasoning_output,total,cost
tkstat --provider claude --model sonnet -d
tkstat --project tkstat --begin 2026-05-01 --end 2026-05-31
tkstat --utc --begin 2026-05-01 --end 2026-05-31
```

Use machine-readable output for scripts:

```
tkstat --provider all --by-model --json
tkstat --provider codex -d --csv --columns total,cost,reqs
tkstat --oneline
```

Watch budgets and pricing health:

```
tkstat --daily-budget-usd 10 --monthly-budget-usd 200
tkstat --budget --provider all --monthly-budget-usd 200
tkstat --pricing-refresh
tkstat --pricing-audit --json
```

Daily:
```
$ tkstat -d --limit 10
 claude-code / daily
                input |    output |  cache rd |  cache cr |     total |      cost
 ---------------------+-----------+-----------+-----------+-----------+----------
 2026-03-30     1.2 K |    80.2 K |    36.8 M |     1.6 M |    38.4 M |     $84.5
 2026-03-31     4.2 K |     151 K |    66.3 M |     4.3 M |    70.7 M |      $185
 2026-04-01    23.3 K |     207 K |    29.4 M |     2.4 M |    32.0 M |     $87.2
 2026-04-02     5.3 K |    30.2 K |     3.9 M |     605 K |     4.6 M |     $16.1
 2026-04-03        90 |    62.2 K |     3.3 M |     346 K |     3.7 M |     $15.8
 2026-04-04         - |         - |         - |         - |         - |         -
 2026-04-05         - |         - |         - |         - |         - |         -
 2026-04-06     1.6 K |     182 K |    36.4 M |     3.1 M |    39.6 M |      $117
 2026-04-07    14.8 K |     612 K |     150 M |     7.4 M |     158 M |      $389
 2026-04-08     1.2 K |     269 K |    77.7 M |     8.2 M |    86.1 M |      $286
 ---------------------+-----------+-----------+-----------+-----------+----------
      total    51.8 K |     1.6 M |     404 M |    27.8 M |     434 M |     $1181
```


Hourly:
```
$ tkstat -h --limit 12
 claude-code / hourly
                input |    output |  cache rd |  cache cr |     total |      cost
 ---------------------+-----------+-----------+-----------+-----------+----------
 2026-04-08
      03:00         - |         - |         - |         - |         - |         -
      04:00         - |         - |         - |         - |         - |         -
      05:00         - |         - |         - |         - |         - |         -
      06:00         - |         - |         - |         - |         - |         -
      07:00        14 |     8.3 K |     116 K |    29.3 K |     154 K |     $1.34
      08:00         - |         - |         - |         - |         - |         -
      09:00       301 |    68.4 K |    12.9 M |     1.8 M |    14.8 M |     $58.0
      10:00       177 |    32.6 K |    28.4 M |     2.9 M |    31.4 M |     $95.3
      11:00        38 |     8.7 K |    14.7 M |     963 K |    15.7 M |     $40.8
      12:00         4 |       131 |     947 K |       292 |     948 K |     $1.44
      13:00       421 |     6.2 K |     3.8 M |     909 K |     4.7 M |     $23.2
      14:00        65 |    45.8 K |     3.1 M |     148 K |     3.3 M |     $10.8
 ---------------------+-----------+-----------+-----------+-----------+----------
      total     1.0 K |     170 K |    64.1 M |     6.7 M |    70.9 M |      $231
```

Top Days:

```
$ tkstat -t 5
 claude-code / top days
                input |    output |  cache rd |  cache cr |     total |      cost
 ---------------------+-----------+-----------+-----------+-----------+----------
 2026-04-07    14.8 K |     612 K |     150 M |     7.4 M |     158 M |      $389
 2026-03-20     5.4 K |     250 K |    90.7 M |     5.5 M |    96.5 M |      $245
 2026-03-31     4.2 K |     151 K |    66.3 M |     4.3 M |    70.7 M |      $185
 2026-03-18    14.0 K |     184 K |    50.5 M |     3.1 M |    53.8 M |      $131
 2026-03-17    12.0 K |     138 K |    39.1 M |     3.2 M |    42.5 M |      $117
 ---------------------+-----------+-----------+-----------+-----------+----------
      total    50.5 K |     1.3 M |     397 M |    23.5 M |     422 M |     $1067
```

### Filters

```
tkstat --model opus         # only opus usage (family alias)
tkstat --model claude-sonnet-4-5-20250929  # exact model id
tkstat --model-family sonnet  # explicit family filter
tkstat --by-model           # compare exact model ids
tkstat --by-provider        # compare providers
tkstat --by-project         # compare projects
tkstat --model sonnet       # only sonnet usage
tkstat --provider claude-code  # only Claude Code usage (`claude` is accepted as an alias)
tkstat --provider codex        # only Codex usage
tkstat -p myproject         # filter by project name (substring match)
tkstat -b 2026-03-01 -e 2026-03-31   # date range
tkstat --utc -b 2026-03-01 -e 2026-03-31  # date range using UTC days
tkstat --no-subagents       # exclude subagent usage
```

Report buckets and `--begin`/`--end` date filters use the system local timezone by default. This means a raw log event at `2026-05-24T00:40:00Z` appears in the `2026-05-23` daily bucket on a machine set to America/Los_Angeles. Use `--utc` when you want report periods and date filters to use UTC calendar boundaries instead.

### Column selection

Default columns: `input`, `output`, `cache_rd`, `cache_cr`, `total`, `cost`.

Use `--columns` to pick exactly which columns to show:

```
tkstat --columns cost,reqs,sessions
tkstat --columns in,out,total,cost,reqs
tkstat --provider codex --columns input,cached_input,output,reasoning_output,total,cost
```

Available columns: `input` (`in`), `output` (`out`), `cache_rd` (`crd`), `cache_cr` (`ccr`), `cached_input` (`cached`), `reasoning_output` (`reason`), `total` (`tot`), `cost`, `reqs` (`req`), `sessions` (`sess`).

These map to provider usage fields from Claude Code and Codex/OpenAI logs:

| Column | API field | What it is |
|--------|-----------|------------|
| `input` | `input_tokens` | Tokens sent to Claude — prompts, system messages, tool results. Small in Claude Code because most input is cached. |
| `output` | `output_tokens` | Tokens Claude generates — responses, code, tool calls, chain-of-thought. |
| `cache rd` | `cache_read_input_tokens` | Input tokens served from Anthropic's [prompt cache](https://docs.anthropic.com/en/docs/build-with-claude/prompt-caching). 90% cheaper than regular input. This is the bulk of Claude Code token volume — the full conversation is resent each turn, but unchanged portions hit cache. |
| `cache cr` | `cache_creation_input_tokens` | Input tokens written to cache for the first time. 25% more expensive than regular input. |
| `cached in` | `cached_input_tokens` | Codex/OpenAI input tokens served from prompt cache; this is a subset of `input_tokens`. |
| `reason` | `reasoning_output_tokens` | Codex/OpenAI reasoning tokens; this is a subset of `output_tokens`. |
| `total` | — | Display total. Claude Code sums input, output, cache read, and cache creation; Codex/OpenAI totals use input plus output so cached and reasoning subcategories are not double-counted. |
| `cost` | — | Estimated cost in USD, calculated from token counts and published provider pricing. |
| `reqs` | — | Number of API requests. |
| `sessions` | — | Number of distinct provider sessions. |


### Output formats

```
tkstat --json -d        # JSON array
tkstat --csv -d         # CSV rows with raw numeric values for table-shaped reports
tkstat --oneline        # semicolon-delimited single line
tkstat -s               # short summary
```

### Budget warnings

```
tkstat --daily-budget-usd 5.00
tkstat --monthly-budget-usd 100.00 --provider codex
tkstat --budget --daily-budget-usd 5.00 --monthly-budget-usd 100.00
```

Budget warnings are printed to stderr and use the active provider/model/project/date filters. Structured stdout formats such as JSON and CSV remain machine-readable.

## How it works

Claude Code stores session logs under its projects directory. Codex stores session logs under its dated sessions directory. Each provider adapter normalizes its own token records into UTC instants in the local database.

`tkstat` maintains a SQLite database in the operating system's local data directory and caches parsed token records there. On each run it checks which JSONL files have changed since the last read (by file size and mtime) and resumes at the last complete record. Codex also checkpoints its session context. On the first append after an upgrade from v15, tkstat reads the old prefix once to recover that context.

Normalized billing components remain the auditable source for cost calculation. A one-row-per-request materialized cost cache makes normal reports fast; ingestion prices only new requests, and an explicit pricing refresh reprices the affected provider. Full component and coverage validation runs during mutations and `--pricing-audit`, while mutation triggers ensure direct database corruption still fails closed.

Use `--force-update` to rebuild usage for the selected providers from their current logs. A successful rebuild drops cached history for files that have been removed. Scan errors roll the rebuild back. Pricing refreshes reprice cached usage directly.

## Database

```
tkstat --db /path/to/my.db      # custom database path
tkstat --data-dir /path/to/logs # custom Claude log directory
tkstat --provider all           # ingest/query all discoverable providers
tkstat --provider codex         # ingest/query Codex only
tkstat --pricing-seed           # install bundled offline pricing intervals
tkstat --pricing-refresh        # fetch official provider pricing and reprice usage
tkstat --provider codex --pricing-refresh # refresh one provider independently
tkstat --pricing-audit          # audit local pricing coverage
tkstat --force-update           # full re-ingest
```

The default database is `tkstat/tkstat.db` under the platform's local data directory: typically `~/.local/share` on Linux, `~/Library/Application Support` on macOS, and `%LOCALAPPDATA%` on Windows. `tkstat --doctor` prints the resolved path. You can also set the `TKSTAT_DB` environment variable.

Schema v16 stores provider plus exact model identity for every usage row, normalized billing components, effective-dated pricing, provider pricing generations, and materialized request costs. `token_usage.timestamp` and `pricing_intervals.effective_from` / `effective_to` are stored as canonical UTC RFC3339 instants. Provider ids are canonical storage keys (`claude-code`, `codex`); friendly CLI aliases such as `--provider claude` are normalized before querying. Because `tkstat` is pre-1.0, older schemas may rebuild or backfill derived caches during the first run after upgrade.

### Timezone model

Raw SQLite timestamp columns are UTC instants. Human-facing table, JSON, CSV, chart, heatmap, top-day, and budget period labels are rendered in the system local timezone by default. `--begin` and `--end` filter those rendered report dates, not raw UTC date strings. `--utc` switches report buckets and date filters to UTC without changing stored timestamps, token totals, or pricing math.

Pricing coverage always uses UTC instants and pricing effective intervals. Changing the report timezone only changes which period label a usage row belongs to.

### Provider and pricing examples

```
tkstat --pricing-seed
tkstat --provider claude-code -d
tkstat --provider codex --by-model
tkstat --provider all --by-model --json
tkstat --pricing-refresh
tkstat --pricing-audit --json
```

Tables with the default columns show `N/A` for a group or total that contains unpriced usage. Explicit cost columns, numeric exports that include cost, and budgets require complete pricing coverage. If you see an error naming a provider, model id, token category, and date range, run `tkstat --pricing-refresh` to fetch that provider's official pricing, then use `tkstat --pricing-audit` if coverage is still unavailable. Token-only reports continue to work without pricing coverage. `--pricing-seed` remains the offline fallback and `--pricing-import` accepts a reviewed override.

`--pricing-refresh` is the only normal workflow that accesses the network. Providers refresh in independent transactions: a successful provider is committed, while a failed parser or validation retains that provider's last-known-good prices and makes the command exit nonzero. Live fetching is compiled by the default `network-pricing` feature; builds using `--no-default-features` retain seed and import workflows.

Run `python3 scripts/benchmark_incremental.py target/release/tkstat` from a checkout to time a short report over sparse history and an append to a large Codex log. The benchmark uses synthetic logs in a temporary directory.

Set `TKSTAT_PROFILE=1` to print stage timings for CLI/configuration, database open, source synchronization, querying/rendering, and output.

Use `--provider codex --force-update` to rebuild Codex usage independently. Existing databases keep their local pricing catalogs on upgrade. Use `--pricing-seed` to fill missing keys in an older catalog. An older binary refuses to write a database created by a newer schema version.

## Project specifications and development

Start with the [project specifications](docs/README.md) for request identity, database upgrades, report output, and pricing rules. The [contributor instructions](AGENTS.md) describe the code layout and required checks. The [test guide](tests/README.md) lists the CLI suites and their fixtures.

See the [release history](https://github.com/burritothief/tkstat/releases) and the [repository security page](https://github.com/burritothief/tkstat/security).

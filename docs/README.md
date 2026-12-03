# Project specifications

Use these specifications when you change an input, a stored record, or a report. Each specification identifies the code that implements the behavior and the tests that check it.

| If you change this area | Read this specification |
| --- | --- |
| Command validation, paths, exit status, or output fields | [Command interface](command-interface.md) |
| Source discovery, request identity, or file checkpoints | [Log ingestion](ingestion.md) |
| Database creation, upgrade, or recovery | [Storage and upgrades](storage.md) |
| Filters, time buckets, limits, totals, or budgets | [Reports](reports.md) |
| Billable components, rate matching, or cached costs | [Pricing rules](pricing-architecture.md) |
| Bundled rates, source formats, or catalog limits | [Pricing catalog](pricing-catalog.md) |
| Release tags, platform archives, and checksums | [Release artifacts](releases.md) |

## Follow one report through the code

1. [Command resolution](../src/cli.rs) validates the flags and selects a cost policy. [Application dispatch](../src/app.rs) opens the database and starts the sync.
2. [Ingestion](../src/ingest/mod.rs) reads new events. The write transaction commits the requests, their costs, and the file positions together.
3. The [table query](../src/db/query.rs) groups matching requests in SQLite. It reads the displayed rows and their footer in one snapshot.
4. A [renderer](../src/render/mod.rs) formats the result. The application writes the report to stdout and warnings to stderr.

A new token category can affect three separate results. Check how the parser reads the count, how the report displays it, and how pricing converts it to billable components. Add a synthetic example that checks each affected result.

Use the [CLI guide](../README.md) for installation and command examples. Use the [contributor instructions](../AGENTS.md) for build and test commands.

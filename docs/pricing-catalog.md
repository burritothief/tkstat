# Pricing Catalog

`pricing/catalog.json` is the bundled offline pricing catalog used by
`tkstat --pricing-seed`. It is a versioned, reviewable snapshot of official provider
pricing pages.

Each catalog source records its official URL, retrieval date, and notes about
how provider pricing is represented. Each catalog entry records provider,
model ids or aliases, token categories, pricing dimensions, currency,
effective interval, rates per 1M tokens, source label, source reference, and
notes. The application expands those entries into effective-dated SQLite
`pricing_intervals` rows.

Bundled prices can become stale when providers change prices or announce new
models. `tkstat --pricing-refresh` explicitly fetches the official Anthropic
pricing and model-identity Markdown documents and OpenAI's structured pricing
document. Each provider is parsed and committed independently; changed source
shapes or invalid rates fail without replacing last-known-good data. Cost-bearing
reports fail closed when exact-model pricing does not cover observed usage.

The September 10, 2026 additions cover GPT-6 Astra, GPT-5.6 Terra and Luna,
GPT-5.4 mini, GPT-5.3 Codex, Claude Opus 4.8 and 5, Sonnet 5, and Fable/Mythos
5 and 5.1. Claude entries include both cache-write TTLs and US inference;
Fable/Mythos 5.1 use their published $0.25/MTok cache-read price.

The October 8, 2026 additions cover GPT-6.1 Sol and Claude Opus 5.5. GPT-6.1
Sol standard short-context rates are $2 input, $0.10 cached input, and $10
output per million tokens. Claude Opus 5.5 rates are $4 input, $20 output,
$5 for 5-minute cache writes, $8 for 1-hour cache writes, and $0.20 for cache
reads per million tokens. Claude entries also cover US inference at 1.1x.

The November 11, 2026 additions cover Claude Sonnet 5.5, Haiku 5.5, Fable 5.2,
and Mythos 5.2. Each entry is effective from the model's release date. Rates
per million tokens:

| Model | Input | 5m cache write | 1h cache write | Cache read | Output |
| --- | --- | --- | --- | --- | --- |
| Sonnet 5.5 | $2 | $2.50 | $4 | $0.10 | $10 |
| Haiku 5.5 | $0.10 | $0.125 | $0.20 | $0.01 | $0.50 |
| Fable 5.2 / Mythos 5.2 | $8 | $10 | $16 | $0.20 | $40 |

US inference is covered at 1.1x. Haiku 5.5 rates are for prompts up to 100,000
tokens. Anthropic bills longer Haiku 5.5 prompts at 5x these rates. tkstat does
not price by prompt length, so it underestimates the cost of those requests.

The November 20, 2026 additions cover GPT-6.2 Astra, GPT-6.2 Sol, GPT-6.1
Terra, GPT-6 Sol, and GPT-6 Luna. Each entry is effective from the model's
release date in the OpenAI API changelog. Standard short-context rates per
million tokens:

| Model | Released | Input | Cached input | Output |
| --- | --- | --- | --- | --- |
| GPT-6.2 Astra | 2026-11-17 | $8 | $0.40 | $40 |
| GPT-6.2 Sol | 2026-11-17 | $2 | $0.10 | $10 |
| GPT-6.1 Terra | 2026-10-26 | $1 | $0.05 | $5 |
| GPT-6 Sol | 2026-09-22 | $2 | $0.20 | $10 |
| GPT-6 Luna | 2026-09-22 | $0.10 | $0.01 | $0.50 |

After upgrading, run `tkstat --pricing-seed` to add bundled coverage, or
`tkstat --pricing-refresh` to fetch current prices for both providers. Both
commands extend brand-new, previously unpriced exact keys to their earliest
observed usage. Existing priced history is preserved. Older bundled snapshots
remain dated as originally reviewed; refresh to pick up subsequent price changes.

OpenAI refresh accepts the Markdown pricing tables and the earlier structured
table. It reads every table in the "Standard pricing data" section and stops at
the next heading, so Batch, Flex, Fast, and Ultrafast rates are never used. It
finds the input, cached input, and output columns by exact header name, so a
change in column order does not change the parsed rates. Refresh fails, and
keeps the last-known-good prices, if a table lacks one of these columns, a
column name occurs twice, or a model occurs in more than one row. Codex
estimates currently exclude long-context premiums and separately billed 30-minute
and 12-hour cache writes because ingestion does not retain those billing
dimensions.

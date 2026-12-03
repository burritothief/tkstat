# Pricing catalog

## Select an update method

New on-disk databases include the [bundled catalog](../pricing/catalog.json). This file is a dated snapshot of official provider prices. The loader expands its entries into effective-dated SQLite rows. Each catalog source has a URL, a retrieval date, and notes. Each entry identifies models or aliases, billable categories, pricing dimensions, currency, rates per million tokens, and effective dates.

| Command | Source | Effect |
| --- | --- | --- |
| `--pricing-seed` | Bundled catalog, offline | Add keys that have no stored interval. Preserve rates for existing keys. |
| `--pricing-refresh` | Official documents for each selected provider | Fetch and parse current rates. Apply and reprice one provider per transaction. Live fetching requires the `network-pricing` build feature. |
| `--pricing-import FILE` | Reviewed catalog file, offline | Validate the supplied catalog and apply its rates in one transaction. Use the dates from the file. |

Seed and live refresh can extend a new key back to its earliest matching usage. They do this only if the usage precedes the first new rate and the key has no stored price history. During refresh, a changed rate with the same start time corrects the open interval. A later change closes the open interval at the new start time.

A failed fetch, parse, or transaction preserves the previous rates for that provider. Other providers can still succeed. Live refresh also audits each provider after the commit. If that audit finds an error, the command reports a failure and retains the committed update. Run `tkstat --pricing-audit` to inspect the finding. See the [pricing rules](pricing-architecture.md) for the effect on reports.

## Provider documents and coverage

Live refresh uses the Anthropic pricing and model identity documents. For OpenAI, the parser accepts Markdown pricing tables and the earlier structured table. In Markdown, read each table under “Standard pricing data” up to the next heading. Exclude Batch, Flex, Fast, and Ultrafast rates. Identify the input, cached input, and output columns by exact header name. Reject a missing or repeated required header. Reject duplicate model rows.

Codex estimates exclude long-context premiums and separate 30-minute and 12-hour cache creation charges. The stored usage does not distinguish those billing dimensions.

## Historical catalog additions

The following figures describe the dated snapshots. Use each entry’s source and effective interval to review a rate change.

The 2026-09-10 snapshot added GPT-6 Astra, GPT-5.6 Terra and Luna,
GPT-5.4 mini, GPT-5.3 Codex, Claude Opus 4.8 and 5, Sonnet 5, and Fable/Mythos
5 and 5.1. The Claude entries include both cache creation lifetimes and US inference.
The Fable/Mythos 5.1 cache read rate was $0.25 per million tokens.

The 2026-10-08 snapshot added GPT-6.1 Sol and Claude Opus 5.5. GPT-6.1
Sol standard short-context rates are $2 input, $0.10 cached input, and $10
output per million tokens. Claude Opus 5.5 rates are $4 input, $20 output,
$5 for 5-minute cache writes, $8 for 1-hour cache writes, and $0.20 for cache
reads per million tokens. Claude entries also cover US inference at 1.1x.

The 2026-11-11 snapshot added Claude Sonnet 5.5, Haiku 5.5, Fable 5.2,
and Mythos 5.2. Each entry is effective from the model's release date. The table gives the rates in USD per million tokens.

| Model | Input | 5m cache write | 1h cache write | Cache read | Output |
| --- | --- | --- | --- | --- | --- |
| Sonnet 5.5 | $2 | $2.50 | $4 | $0.10 | $10 |
| Haiku 5.5 | $0.10 | $0.125 | $0.20 | $0.01 | $0.50 |
| Fable 5.2 / Mythos 5.2 | $8 | $10 | $16 | $0.20 | $40 |

US inference is covered at 1.1x. Haiku 5.5 rates are for prompts up to 100,000
tokens. The source specifies five times the listed rates for longer Haiku 5.5 prompts.
The catalog has no prompt-length dimension. Reports underestimate these requests.

The 2026-11-20 snapshot added GPT-6.2 Astra, GPT-6.2 Sol, GPT-6.1
Terra, GPT-6 Sol, and GPT-6 Luna. Each entry is effective from the model's
release date in the OpenAI API changelog. The table gives the standard short-context rates in USD per million tokens.

| Model | Released | Input | Cached input | Output |
| --- | --- | --- | --- | --- |
| GPT-6.2 Astra | 2026-11-17 | $8 | $0.40 | $40 |
| GPT-6.2 Sol | 2026-11-17 | $2 | $0.10 | $10 |
| GPT-6.1 Terra | 2026-10-26 | $1 | $0.05 | $5 |
| GPT-6 Sol | 2026-09-22 | $2 | $0.20 | $10 |
| GPT-6 Luna | 2026-09-22 | $0.10 | $0.01 | $0.50 |

Check catalog parsing, seed, refresh, and import in the [pricing tests](../src/db/pricing/tests.rs). Check the official source formats in the [provider parser](../src/db/pricing_fetch.rs).

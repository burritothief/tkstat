# Report calculation

## Select and group usage

Apply the active provider, model, project, session, date, and subagent filters before aggregation. The CLI includes subagents by default. `--no-subagents` excludes them. `--model` accepts an exact model ID or a recognized family name. A model group uses the pair of provider and exact model ID. The model family alone cannot identify a price or a model group.

Use the system local time zone by default. Use UTC when the user specifies `--utc`. Interpret `--begin` and `--end` as inclusive calendar dates in the report time zone. Use the same date rule for daily tables, charts, heatmaps, and budgets. A change in the report time zone can change the date of a request. It must preserve the token count and the rate for that request.

| Report | Selection and order |
| --- | --- |
| Five-minute, hourly, daily, monthly | Fill empty buckets between the first and last matching usage. Return the most recent requested buckets in chronological order. Do not extend the series to today. |
| Yearly | Return the most recent populated years in chronological order. |
| Top days | Rank populated days by total token count in descending order. |
| By provider, model, or project | Rank groups by total token count in descending order. Use the group key to resolve ties. |
| Summary | Aggregate all matching requests. Count each provider and session ID pair once. |

The default row limits are 40 five-minute buckets, 30 hours, 30 days, 12 months, and 10 years. A bare `--top` selects ten days. An explicit `--limit` takes precedence over the top count.

Empty input produces no period rows. An empty bucket between two populated buckets has zero requests. A small row limit must bound the gap calculation, even if the history spans years.

Local subdaily labels represent wall-clock time. During spring clock changes, omit labels for times that do not exist. During autumn clock changes, combine both occurrences of the same label. Include the latest populated bucket in a zone with a half-hour offset.

## Totals and budgets

Compute table rows and their footer in one database snapshot. Sum the displayed token counts, request counts, and available costs. Count distinct provider and session ID pairs **across the displayed groups**. For example, one session with requests on two displayed days has a daily session count of one on each day. Its footer also has a session count of one. Sessions from days outside the limit must have no effect on the footer.

For budget warnings, compare each matching daily or monthly cost with the corresponding threshold. Emit a warning at equality and above. Send it to stderr. The display row limit must not suppress a threshold warning. The budget report includes today and the month to date. Include a selected-range row when both date bounds are present. Rank the top contributors by token count.

## Verification

Use the [query tests](../src/db/query/tests.rs) for sparse history, local and UTC boundaries, daylight-saving changes, and half-hour zones. Use [output mode tests](../tests/e2e_output_modes.rs) to compare CLI formats and budget warnings. The [session footer test](../tests/e2e_cache.rs) checks both overlap and exclusion by the row limit.

# Pricing rules

## Convert display counts to billable counts

A display count can contain a smaller count that has a different rate. Convert each request to billable components before looking up prices. Keep the wide token columns for display. Use the normalized components for billing.

| Provider | Display total | Billable components |
| --- | --- | --- |
| Claude Code | Input + output + cache read + cache creation | Price each positive category separately. Split cache creation by the reported five-minute and one-hour lifetimes. If the reported aggregate exceeds the split sum, price the remainder under the generic cache creation category. |
| Codex | Input + output | Bill uncached input at the input rate, cached input at its own rate, and all output at the output rate. Reasoning output is already included in output. |

For example, 100 Codex input tokens, including 40 cached tokens, and 20 output tokens, including 7 reasoning tokens, give a display total of **120**. The billable counts are **60 input, 40 cached input, and 20 output**. Subtraction for uncached input has a lower bound of zero.

The following Rust example checks the counts for that request.

```rust
use tkstat::domain::pricing::{billable_token_categories, TokenCategory, TokenCounts};
use tkstat::domain::provider::ProviderId;

let counts = TokenCounts {
    input_tokens: 100,
    output_tokens: 20,
    cached_input_tokens: 40,
    reasoning_output_tokens: 7,
    cache_creation_tokens: 0,
    cache_read_tokens: 0,
};
let billable = billable_token_categories(ProviderId::Codex, counts);
assert_eq!(billable.len(), 3);
assert!(billable.contains(&(TokenCategory::Input, 60)));
assert!(billable.contains(&(TokenCategory::CachedInput, 40)));
assert!(billable.contains(&(TokenCategory::Output, 20)));
```

## Match a rate

Match the provider, exact model ID, token category, currency, and normalized dimensions. Dimensions include service tier, speed, region, processing mode, and source detail. Source detail distinguishes Claude cache creation lifetimes. A missing dimension matches only another missing dimension.

Use the UTC request timestamp. A rate applies from its start time, inclusive, to its end time, exclusive. A null end time keeps the interval open. At the boundary between adjacent intervals, use the later rate. For each component, multiply the token count by the USD rate per million tokens and divide by one million.

Keep display counts in `token_usage`, billable components in `usage_billing_components`, and rates in `pricing_intervals`. Store one derived cost record per request in `usage_costs`. Record the price status and the provider pricing generation with it. Read this record when aggregating costs. The legacy `token_usage.cost_usd` field cannot supply a current report cost. Repricing must use the stored billable components so that a rate correction can apply after a source log disappears.

A database trigger marks derived data as dirty when its inputs change. Normal ingestion updates affected request costs. A catalog change updates the affected provider. A clean report can use the indexed costs without scanning all billing components. An explicit audit can inspect coverage and component integrity.

## Missing rates and invalid data

| Request | Behavior |
| --- | --- |
| Text table with default columns | Show `N/A` for each displayed group with a missing rate and for a footer that includes that group. Keep the token counts. |
| Explicit cost column, numeric export with cost, summary, cost chart, budget, or cost explanation | Require complete pricing for matching usage. Return an error before emitting a numeric result if a rate is missing. Tabular JSON always includes cost. |
| Token-only query without a budget threshold | Return usage without requiring pricing coverage. |
| Cost query with ambiguous rates, invalid billing components, or a stale cost cache | Return an error. The default table also requires these checks. |

A zero price is valid when one applicable interval specifies a zero rate. A missing price must never become a numeric zero in user output. Pricing audit findings about a bundled or stale source can affect confidence while its intervals still cover the usage.

## Verification

Check token normalization in [the domain pricing tests](../src/domain/pricing.rs). Check interval boundaries and catalog updates in [the database pricing tests](../src/db/pricing/tests.rs). Use the [pricing CLI tests](../tests/e2e_pricing.rs) and [cache tests](../tests/e2e_cache.rs) for strict numeric output, mixed coverage, and default table output. See the [catalog specification](pricing-catalog.md) for maintenance commands and coverage limits.

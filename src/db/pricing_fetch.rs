//! Provider-owned pricing document loaders.
//!
//! Network access is explicit (`tkstat --pricing-refresh`) and feature-gated.
//! Parsing deliberately targets small, identifiable Markdown structures so a
//! provider documentation change fails without replacing last-known-good data.

use std::collections::HashSet;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, NaiveDate, Utc};

use crate::db::pricing::{PricingSnapshot, PricingSourceMetadata, bundled_pricing_snapshot};
use crate::domain::pricing::{PricingDimensions, PricingInterval, TokenCategory};
use crate::domain::provider::ProviderId;

pub const ANTHROPIC_PRICING_URL: &str =
    "https://docs.anthropic.com/en/docs/about-claude/pricing.md";
pub const ANTHROPIC_MODELS_URL: &str =
    "https://docs.anthropic.com/en/docs/about-claude/models/overview.md";
pub const OPENAI_PRICING_URL: &str = "https://developers.openai.com/api/docs/pricing.md";

const MAX_DOCUMENT_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy)]
pub struct LivePricing;

impl LivePricing {
    pub fn fetch(provider: ProviderId) -> Result<PricingSnapshot> {
        let retrieved_at = Utc::now().date_naive();
        match provider {
            ProviderId::ClaudeCode => {
                let pricing = fetch_document(ANTHROPIC_PRICING_URL)?;
                let models = fetch_document(ANTHROPIC_MODELS_URL)?;
                Self::from_anthropic_documents(&pricing, &models, retrieved_at)
            }
            ProviderId::Codex => {
                let pricing = fetch_document(OPENAI_PRICING_URL)?;
                Self::from_openai_document(&pricing, retrieved_at)
            }
        }
    }

    pub fn from_anthropic_documents(
        pricing: &str,
        models: &str,
        retrieved_at: NaiveDate,
    ) -> Result<PricingSnapshot> {
        let source = format!("provider:anthropic-pricing-{retrieved_at}");
        let intervals = parse_anthropic_pricing(pricing, models, retrieved_at, &source)?;
        Ok(PricingSnapshot::new(
            intervals,
            vec![source_metadata(
                source,
                ANTHROPIC_PRICING_URL,
                retrieved_at,
                "Official Anthropic pricing and model-identity documents fetched by tkstat.",
            )],
        ))
    }

    pub fn from_openai_document(pricing: &str, retrieved_at: NaiveDate) -> Result<PricingSnapshot> {
        let source = format!("provider:openai-pricing-{retrieved_at}");
        let intervals = parse_openai_pricing(pricing, retrieved_at, &source)?;
        Ok(PricingSnapshot::new(
            intervals,
            vec![source_metadata(
                source,
                OPENAI_PRICING_URL,
                retrieved_at,
                "Official OpenAI standard token-pricing document fetched by tkstat.",
            )],
        ))
    }
}

fn fetch_document(url: &str) -> Result<String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent(concat!("tkstat/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let mut response = agent
        .get(url)
        .call()
        .with_context(|| format!("fetching official pricing document {url}"))?;
    let contents = response
        .body_mut()
        .with_config()
        .limit(MAX_DOCUMENT_BYTES + 1)
        .read_to_string()
        .with_context(|| format!("reading official pricing document {url}"))?;
    if contents.len() as u64 > MAX_DOCUMENT_BYTES {
        bail!("official pricing document {url} exceeds the 2 MiB safety limit");
    }
    Ok(contents)
}

fn source_metadata(
    source: String,
    url: &str,
    retrieved_at: NaiveDate,
    notes: &str,
) -> PricingSourceMetadata {
    PricingSourceMetadata {
        catalog_version: retrieved_at.to_string(),
        source: source.clone(),
        source_url: url.into(),
        source_retrieved_at: retrieved_at.to_string(),
        source_kind: "reviewed".into(),
        notes: notes.into(),
    }
}

fn parse_anthropic_pricing(
    pricing: &str,
    models: &str,
    retrieved_at: NaiveDate,
    source: &str,
) -> Result<Vec<PricingInterval>> {
    let mut model_ids = extract_model_ids(models, "claude-");
    if model_ids.is_empty() {
        bail!("Anthropic model document contains no Claude API model ids");
    }
    // The overview only lists the current lineup. Keep reviewed exact identities
    // for older and limited-availability models whose prices remain published.
    model_ids.extend(
        bundled_pricing_snapshot()?
            .intervals()
            .iter()
            .filter(|interval| interval.provider == ProviderId::ClaudeCode)
            .map(|interval| interval.model_id.clone()),
    );

    let effective_from = midnight_utc(retrieved_at)?;
    let mut in_model_table = false;
    let mut intervals = Vec::new();
    let mut matched_rows = 0usize;
    for line in pricing.lines() {
        if line.trim() == "## Model pricing" {
            in_model_table = true;
            continue;
        }
        if in_model_table && line.starts_with("<Note") {
            break;
        }
        if !in_model_table || !line.trim_start().starts_with("| Claude ") {
            continue;
        }
        if !anthropic_row_is_current(line, retrieved_at)? {
            continue;
        }
        let cells = markdown_cells(line);
        if cells.len() != 6 {
            bail!(
                "Anthropic model pricing row has {} columns; expected 6: {line}",
                cells.len()
            );
        }
        let label_key = anthropic_label_key(&cells[0]);
        let exact_ids: Vec<&String> = model_ids
            .iter()
            .filter(|model_id| anthropic_id_key(model_id) == label_key)
            .collect();
        if exact_ids.is_empty() {
            // Pricing may retain retired cloud-only models that are no longer
            // valid Claude API identities. Never synthesize an id from a label.
            continue;
        }
        let input = parse_mtok_rate(&cells[1])?;
        let cache_5m = parse_mtok_rate(&cells[2])?;
        let cache_1h = parse_mtok_rate(&cells[3])?;
        let cache_read = parse_mtok_rate(&cells[4])?;
        let output = parse_mtok_rate(&cells[5])?;
        for model_id in exact_ids {
            intervals.extend(anthropic_intervals(
                model_id,
                input,
                cache_5m,
                cache_1h,
                cache_read,
                output,
                effective_from,
                source,
            ));
        }
        matched_rows += 1;
    }
    if matched_rows == 0 || intervals.is_empty() {
        bail!("Anthropic pricing document did not contain the expected model pricing table");
    }
    Ok(intervals)
}

#[allow(clippy::too_many_arguments)]
fn anthropic_intervals(
    model_id: &str,
    input: f64,
    cache_5m: f64,
    cache_1h: f64,
    cache_read: f64,
    output: f64,
    effective_from: DateTime<Utc>,
    source: &str,
) -> Vec<PricingInterval> {
    let mut intervals = vec![
        interval(
            ProviderId::ClaudeCode,
            model_id,
            TokenCategory::Input,
            input,
            PricingDimensions::default(),
            effective_from,
            source,
        ),
        interval(
            ProviderId::ClaudeCode,
            model_id,
            TokenCategory::Output,
            output,
            PricingDimensions::default(),
            effective_from,
            source,
        ),
        interval(
            ProviderId::ClaudeCode,
            model_id,
            TokenCategory::CacheRead,
            cache_read,
            PricingDimensions::default(),
            effective_from,
            source,
        ),
        interval(
            ProviderId::ClaudeCode,
            model_id,
            TokenCategory::CacheCreation,
            cache_5m,
            PricingDimensions::default(),
            effective_from,
            source,
        ),
    ];
    for (source_detail, rate) in [("ephemeral_5m", cache_5m), ("ephemeral_1h", cache_1h)] {
        intervals.push(interval(
            ProviderId::ClaudeCode,
            model_id,
            TokenCategory::CacheCreation,
            rate,
            PricingDimensions {
                source_detail: Some(source_detail.into()),
                ..Default::default()
            },
            effective_from,
            source,
        ));
    }
    if supports_claude_us_inference(model_id) {
        let us_intervals = intervals
            .iter()
            .cloned()
            .map(|mut interval| {
                interval.dimensions.region = Some("us".into());
                interval.rate_per_1m_tokens *= 1.1;
                interval
            })
            .collect::<Vec<_>>();
        intervals.extend(us_intervals);
    }
    intervals
}

fn supports_claude_us_inference(model_id: &str) -> bool {
    let key = anthropic_id_key(model_id);
    if key.starts_with("claude-fable-") || key.starts_with("claude-mythos-") {
        return true;
    }
    let parts: Vec<&str> = key.split('-').collect();
    match parts.as_slice() {
        ["claude", "opus", major, minor, ..] | ["claude", "sonnet", major, minor, ..] => {
            major.parse::<u32>().ok().zip(minor.parse::<u32>().ok()) >= Some((4, 6))
        }
        ["claude", "opus", major] | ["claude", "sonnet", major] => {
            major.parse::<u32>().ok().is_some_and(|major| major >= 5)
        }
        _ => false,
    }
}

fn parse_openai_pricing(
    pricing: &str,
    retrieved_at: NaiveDate,
    source: &str,
) -> Result<Vec<PricingInterval>> {
    let effective_from = midnight_utc(retrieved_at)?;
    if pricing
        .lines()
        .any(|line| line.trim() == "### Standard pricing data")
    {
        return parse_openai_markdown_pricing(pricing, effective_from, source);
    }
    let standard = pricing
        .split_once("data-content-switcher-pane data-value=\"standard\"")
        .map(|(_, rest)| rest)
        .and_then(|rest| {
            rest.split_once("data-content-switcher-pane")
                .map(|(pane, _)| pane)
        })
        .ok_or_else(|| anyhow!("OpenAI pricing document lacks the standard pricing pane"))?;
    let rows = standard
        .split_once("rows={[")
        .map(|(_, rest)| rest)
        .and_then(|rest| rest.split_once("]}").map(|(rows, _)| rows))
        .ok_or_else(|| anyhow!("OpenAI standard pricing pane lacks the expected rows array"))?;

    let mut intervals = Vec::new();
    for line in rows.lines().map(str::trim) {
        if !line.starts_with("[\"") {
            continue;
        }
        let (model_id, values) = parse_openai_row(line)?;
        let dimensions = PricingDimensions {
            processing_mode: Some("standard".into()),
            ..Default::default()
        };
        intervals.push(interval(
            ProviderId::Codex,
            &model_id,
            TokenCategory::Input,
            values[0].ok_or_else(|| anyhow!("OpenAI model {model_id} lacks input pricing"))?,
            dimensions.clone(),
            effective_from,
            source,
        ));
        if let Some(cached) = values[1] {
            intervals.push(interval(
                ProviderId::Codex,
                &model_id,
                TokenCategory::CachedInput,
                cached,
                dimensions.clone(),
                effective_from,
                source,
            ));
        }
        let output = values
            .last()
            .copied()
            .flatten()
            .ok_or_else(|| anyhow!("OpenAI model {model_id} lacks output pricing"))?;
        intervals.push(interval(
            ProviderId::Codex,
            &model_id,
            TokenCategory::Output,
            output,
            dimensions.clone(),
            effective_from,
            source,
        ));
        intervals.push(interval(
            ProviderId::Codex,
            &model_id,
            TokenCategory::ReasoningOutput,
            output,
            dimensions,
            effective_from,
            source,
        ));
    }
    if intervals.is_empty() {
        bail!("OpenAI pricing document contained no standard text-token rows");
    }
    Ok(intervals)
}

fn parse_openai_row(line: &str) -> Result<(String, Vec<Option<f64>>)> {
    let remainder = &line[2..];
    let quote = remainder
        .find('"')
        .ok_or_else(|| anyhow!("malformed OpenAI pricing row: {line}"))?;
    let model_label = &remainder[..quote];
    let model_id = model_label
        .split(" (")
        .next()
        .unwrap_or(model_label)
        .trim()
        .to_string();
    if model_id.is_empty() {
        bail!("OpenAI pricing row has an empty model id");
    }
    let values: Vec<Option<f64>> = remainder[quote + 1..]
        .trim()
        .trim_start_matches(',')
        .trim()
        .trim_end_matches(',')
        .trim_end_matches(']')
        .split(',')
        .map(|value| {
            let value = value.trim().trim_matches('"');
            if matches!(value, "-" | "null") {
                Ok(None)
            } else {
                value
                    .parse::<f64>()
                    .map(Some)
                    .with_context(|| format!("invalid OpenAI price '{value}' for {model_id}"))
            }
        })
        .collect::<Result<Vec<_>>>()?;
    if !matches!(values.len(), 3 | 4) {
        bail!(
            "OpenAI pricing row for {model_id} has {} values; expected 3 or 4",
            values.len()
        );
    }
    Ok((model_id, values))
}

/// Input, cached-input and output header names for each OpenAI standard table
/// layout. Flagship tables split rates by context length. The table of older
/// models has one rate per category.
const OPENAI_RATE_HEADERS: [[&str; 3]; 2] = [
    [
        "Short context input",
        "Short context cached input",
        "Short context output",
    ],
    ["Input", "Cached input", "Output"],
];

/// Positions of the rate columns that tkstat reads from one OpenAI table.
#[derive(Debug, Clone, Copy)]
struct OpenAiRateColumns {
    width: usize,
    input: usize,
    cached_input: usize,
    output: usize,
}

impl OpenAiRateColumns {
    /// Find rate columns by exact header name, not by position. OpenAI has
    /// reordered columns and split cache writes into 30-minute and 12-hour
    /// columns, so a position has no stable meaning.
    fn from_header(header: &[String]) -> Result<Self> {
        let columns = || header.join(" | ");
        if header.first().map(String::as_str) != Some("Model") {
            bail!(
                "OpenAI standard pricing table does not start with a Model column: {}",
                columns()
            );
        }
        let [input, cached_input, output] = OPENAI_RATE_HEADERS
            .iter()
            .find(|names| header.iter().any(|cell| cell == names[0]))
            .ok_or_else(|| {
                anyhow!(
                    "OpenAI standard pricing table has unexpected columns: {}",
                    columns()
                )
            })?;
        let position = |name: &str| -> Result<usize> {
            let mut positions = header
                .iter()
                .enumerate()
                .filter(|(_, cell)| *cell == name)
                .map(|(index, _)| index);
            match (positions.next(), positions.next()) {
                (Some(index), None) => Ok(index),
                _ => bail!(
                    "OpenAI standard pricing table needs exactly one '{name}' column: {}",
                    columns()
                ),
            }
        };
        Ok(Self {
            width: header.len(),
            input: position(input)?,
            cached_input: position(cached_input)?,
            output: position(output)?,
        })
    }
}

fn parse_openai_markdown_pricing(
    pricing: &str,
    effective_from: DateTime<Utc>,
    source: &str,
) -> Result<Vec<PricingInterval>> {
    // The Standard section can hold more than one table. It ends at the next
    // heading, so Batch, Flex, Fast and Ultrafast rates are never read as
    // standard rates.
    let mut lines = pricing
        .lines()
        .skip_while(|line| line.trim() != "### Standard pricing data")
        .skip(1)
        .take_while(|line| !line.trim_start().starts_with('#'))
        .peekable();
    let mut intervals = Vec::new();
    let mut model_ids = HashSet::new();
    while let Some(header) = lines.next() {
        if !is_markdown_row(header) {
            continue;
        }
        let columns = OpenAiRateColumns::from_header(&markdown_cells(header))?;
        let separator = markdown_cells(lines.next().unwrap_or_default());
        if separator.len() != columns.width
            || separator.iter().any(|cell| {
                cell.trim_matches(':').len() < 3
                    || !cell.trim_matches(':').bytes().all(|byte| byte == b'-')
            })
        {
            bail!("OpenAI standard pricing table lacks a Markdown separator");
        }
        while let Some(line) = lines.next_if(|line| is_markdown_row(line)) {
            let cells = markdown_cells(line);
            if cells.len() != columns.width {
                bail!(
                    "OpenAI standard pricing row has {} columns; expected {}",
                    cells.len(),
                    columns.width
                );
            }
            let model_id = cells[0].split(" (").next().unwrap_or_default().trim();
            if model_id.is_empty() {
                bail!("OpenAI pricing row has an empty model id");
            }
            // Two rows for one model would make the refreshed rate depend on
            // row order.
            if !model_ids.insert(model_id.to_owned()) {
                bail!("OpenAI standard pricing lists model {model_id} more than once");
            }
            // Codex usage currently carries no context-pricing dimension.
            // Preserve the existing base-rate estimate; never mistake
            // long-context output or cache-write prices for the short-context
            // output price.
            for (category, column) in [
                (TokenCategory::Input, columns.input),
                (TokenCategory::CachedInput, columns.cached_input),
                (TokenCategory::Output, columns.output),
                (TokenCategory::ReasoningOutput, columns.output),
            ] {
                if category == TokenCategory::CachedInput && cells[column] == "-" {
                    continue;
                }
                let row = interval(
                    ProviderId::Codex,
                    model_id,
                    category,
                    parse_mtok_rate(&cells[column])?,
                    PricingDimensions {
                        processing_mode: Some("standard".into()),
                        ..Default::default()
                    },
                    effective_from,
                    source,
                );
                crate::db::pricing::validate_interval(&row)?;
                intervals.push(row);
            }
        }
    }
    if intervals.is_empty() {
        bail!("OpenAI pricing document contained no standard text-token rows");
    }
    Ok(intervals)
}

fn is_markdown_row(line: &str) -> bool {
    line.trim_start().starts_with('|')
}

fn interval(
    provider: ProviderId,
    model_id: &str,
    token_category: TokenCategory,
    rate: f64,
    dimensions: PricingDimensions,
    effective_from: DateTime<Utc>,
    source: &str,
) -> PricingInterval {
    PricingInterval {
        provider,
        model_id: model_id.into(),
        token_category,
        dimensions,
        currency: "USD".into(),
        rate_per_1m_tokens: rate,
        effective_from,
        effective_to: None,
        source: source.into(),
    }
}

fn markdown_cells(line: &str) -> Vec<String> {
    line.trim()
        .trim_matches('|')
        .split('|')
        .map(|cell| cell.trim().to_string())
        .collect()
}

fn parse_mtok_rate(cell: &str) -> Result<f64> {
    let value = cell
        .trim()
        .strip_prefix('$')
        .and_then(|value| value.split_whitespace().next())
        .ok_or_else(|| anyhow!("invalid MTok price cell '{cell}'"))?;
    value
        .parse::<f64>()
        .with_context(|| format!("invalid MTok price cell '{cell}'"))
}

fn extract_model_ids(document: &str, prefix: &str) -> HashSet<String> {
    let mut ids = HashSet::new();
    let mut rest = document;
    while let Some(start) = rest.find(prefix) {
        let candidate = &rest[start..];
        let len = candidate
            .bytes()
            .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'-')
            .count();
        if len > prefix.len() {
            ids.insert(candidate[..len].to_ascii_lowercase());
        }
        rest = &candidate[len.max(1)..];
    }
    ids
}

fn anthropic_label_key(label: &str) -> String {
    let mut label = label;
    for marker in [" ([", " [", " through ", " starting "] {
        if let Some((before, _)) = label.split_once(marker) {
            label = before;
        }
    }
    label
        .to_ascii_lowercase()
        .replace('.', "-")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("-")
}

fn anthropic_id_key(model_id: &str) -> String {
    let mut parts: Vec<&str> = model_id.split('-').collect();
    if parts
        .last()
        .is_some_and(|part| part.len() == 8 && part.bytes().all(|byte| byte.is_ascii_digit()))
    {
        parts.pop();
    }
    parts.join("-")
}

fn anthropic_row_is_current(line: &str, today: NaiveDate) -> Result<bool> {
    for marker in [" starting ", " [starting "] {
        if let Some((_, date)) = line.split_once(marker) {
            return Ok(today >= parse_english_date(date)?);
        }
    }
    for marker in [" through ", " [through "] {
        if let Some((_, date)) = line.split_once(marker) {
            return Ok(today <= parse_english_date(date)?);
        }
    }
    Ok(true)
}

fn parse_english_date(value: &str) -> Result<NaiveDate> {
    let value = value.split(['[', ']', '|']).next().unwrap_or(value).trim();
    NaiveDate::parse_from_str(value, "%B %e, %Y")
        .with_context(|| format!("invalid effective date '{value}' in Anthropic pricing row"))
}

fn midnight_utc(date: NaiveDate) -> Result<DateTime<Utc>> {
    date.and_hms_opt(0, 0, 0)
        .map(|value| value.and_utc())
        .ok_or_else(|| anyhow!("invalid UTC pricing date {date}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Database;
    use crate::domain::usage::{ModelFamily, TokenRecord};

    #[test]
    fn parses_anthropic_model_table_with_exact_api_ids() {
        let pricing = r#"
## Model pricing
| Model | Base Input Tokens | 5m Cache Writes | 1h Cache Writes | Cache Hits & Refreshes | Output Tokens |
| --- | --- | --- | --- | --- | --- |
| Claude Opus 4.8 | $5 / MTok | $6.25 / MTok | $10 / MTok | $0.50 / MTok | $25 / MTok |
<Note>done</Note>
"#;
        let models = "Claude API ID | claude-opus-4-8 | `claude-opus-4-8`";
        let fetcher = LivePricing::from_anthropic_documents(
            pricing,
            models,
            NaiveDate::from_ymd_opt(2026, 7, 15).unwrap(),
        )
        .unwrap();
        assert_eq!(fetcher.intervals.len(), 12);
        assert!(
            fetcher
                .intervals
                .iter()
                .all(|row| row.model_id == "claude-opus-4-8")
        );
        assert!(fetcher.intervals.iter().any(|row| {
            row.token_category == TokenCategory::CacheCreation
                && row.dimensions.source_detail.as_deref() == Some("ephemeral_1h")
                && row.rate_per_1m_tokens == 10.0
        }));
        assert!(fetcher.intervals.iter().any(|row| {
            row.token_category == TokenCategory::Input
                && row.dimensions.region.as_deref() == Some("us")
                && (row.rate_per_1m_tokens - 5.5).abs() < f64::EPSILON
        }));
    }

    #[test]
    fn rejects_anthropic_price_without_official_model_identity() {
        let pricing = r#"
## Model pricing
| Claude Unknown 9 | $1 / MTok | $1 / MTok | $2 / MTok | $0.1 / MTok | $5 / MTok |
<Note>done</Note>
"#;
        let err = LivePricing::from_anthropic_documents(
            pricing,
            "`claude-opus-4-8`",
            NaiveDate::from_ymd_opt(2026, 7, 15).unwrap(),
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("did not contain the expected model pricing table"));
    }

    #[test]
    fn parses_openai_standard_rows_with_optional_extra_input_price() {
        let pricing = r#"
<div data-content-switcher-pane data-value="standard">
rows={[
  ["gpt-5.6-sol", 5, 0.5, 6.25, 30],
  ["gpt-5.4 (<272K context length)", 2.5, 0.25, "-", 15],
]}
</div>
<div data-content-switcher-pane data-value="batch">
"#;
        let fetcher = LivePricing::from_openai_document(
            pricing,
            NaiveDate::from_ymd_opt(2026, 7, 15).unwrap(),
        )
        .unwrap();
        assert_eq!(fetcher.intervals.len(), 8);
        let sol_output = fetcher
            .intervals
            .iter()
            .find(|row| {
                row.model_id == "gpt-5.6-sol" && row.token_category == TokenCategory::Output
            })
            .unwrap();
        assert_eq!(sol_output.rate_per_1m_tokens, 30.0);
        assert_eq!(
            sol_output.dimensions.processing_mode.as_deref(),
            Some("standard")
        );
    }

    #[test]
    fn rejects_changed_openai_document_shape() {
        let err = LivePricing::from_openai_document(
            "# Pricing without structured rows",
            NaiveDate::from_ymd_opt(2026, 7, 15).unwrap(),
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("standard pricing pane"));
    }

    const OPENAI_MARKDOWN: &str = r#"
# Pricing
### Standard pricing data

| Model | Short context input | Short context cached input | Short context cache writes | Short context output | Long context input | Long context cached input | Long context cache writes | Long context output |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| gpt-6-astra | $10.00 | $1.00 | $12.50 | $50.00 | $20.00 | $2.00 | $25.00 | $75.00 |
| gpt-6.1-sol | $2.00 | $0.10 | $2.50 | $10.00 | $4.00 | $0.20 | $5.00 | $15.00 |
| gpt-5.6-sol | $4.00 | $0.40 | $5.00 | $20.00 | $8.00 | $0.80 | $10.00 | $30.00 |
| gpt-5.4-pro (<272K context length) | $30.00 | - | - | $180.00 | $60.00 | - | - | $270.00 |
| gpt-5.4-mini | $0.75 | $0.075 | - | $4.50 | - | - | - | - |

### Batch pricing data
| Model | Input | Cached input | Output |
| --- | --- | --- | --- |
| gpt-6-astra | $5.00 | $0.50 | $25.00 |
"#;

    /// Current layout: output precedes cached input, cache writes have
    /// 30-minute and 12-hour columns, and older models are in a second table in
    /// the same Standard section.
    const OPENAI_MARKDOWN_SPLIT_CACHE_WRITES: &str = r#"
# Pricing
### Standard pricing data

| Model | Short context input | Short context output | Short context cached input | Short context 30m write | Short context 12h write | Long context input | Long context output | Long context cached input | Long context 30m write | Long context 12h write |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| gpt-6.2-astra | $8.00 | $40.00 | $0.40 | $10.00 | $20.00 | $16.00 | $60.00 | $0.80 | $20.00 | $40.00 |
| gpt-6.2-sol | $2.00 | $10.00 | $0.10 | $2.50 | $5.00 | $4.00 | $15.00 | $0.20 | $5.00 | $10.00 |
| gpt-5.4 (<272K context length) | $2.50 | $15.00 | $0.25 | - | - | $5.00 | $22.50 | $0.50 | - | - |
| gpt-5.4-pro (<272K context length) | $30.00 | $180.00 | - | - | - | $60.00 | $270.00 | - | - | - |

| Model | Input | Output | Cached input |
| --- | --- | --- | --- |
| gpt-5.4-mini | $0.75 | $4.50 | $0.075 |
| gpt-5.2-pro | $21.00 | $168.00 | - |

Batch

### Batch pricing data

| Model | Short context input | Short context output | Short context cached input | Short context 30m write | Short context 12h write | Long context input | Long context output | Long context cached input | Long context 30m write | Long context 12h write |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| gpt-6.2-sol | $1.00 | $5.00 | $0.05 | $1.25 | $2.50 | $2.00 | $7.50 | $0.10 | $2.50 | $5.00 |
| gpt-6-luna | $0.05 | $0.25 | $0.005 | $0.0625 | $0.125 | $0.10 | $0.375 | $0.01 | $0.125 | $0.25 |
"#;

    /// Assert standard `(model, input, cached input, output)` rates. Reasoning
    /// output uses the output rate.
    fn assert_openai_standard_rates(
        snapshot: &PricingSnapshot,
        expected: &[(&str, f64, Option<f64>, f64)],
    ) {
        for &(model, input, cached, output) in expected {
            for (category, rate) in [
                (TokenCategory::Input, Some(input)),
                (TokenCategory::CachedInput, cached),
                (TokenCategory::Output, Some(output)),
                (TokenCategory::ReasoningOutput, Some(output)),
            ] {
                let row = snapshot
                    .intervals()
                    .iter()
                    .find(|row| row.model_id == model && row.token_category == category);
                assert_eq!(
                    row.map(|row| row.rate_per_1m_tokens),
                    rate,
                    "{model} {category}"
                );
            }
        }
        assert!(
            snapshot
                .intervals()
                .iter()
                .all(|row| row.dimensions.processing_mode.as_deref() == Some("standard"))
        );
    }

    #[test]
    fn parses_openai_markdown_short_context_columns_only() {
        let snapshot = LivePricing::from_openai_document(
            OPENAI_MARKDOWN,
            NaiveDate::from_ymd_opt(2026, 9, 10).unwrap(),
        )
        .unwrap();
        assert_eq!(snapshot.intervals().len(), 19);
        assert_openai_standard_rates(
            &snapshot,
            &[
                ("gpt-6-astra", 10.0, Some(1.0), 50.0),
                ("gpt-6.1-sol", 2.0, Some(0.1), 10.0),
                ("gpt-5.6-sol", 4.0, Some(0.4), 20.0),
                ("gpt-5.4-pro", 30.0, None, 180.0),
                ("gpt-5.4-mini", 0.75, Some(0.075), 4.5),
            ],
        );
    }

    #[test]
    fn parses_openai_markdown_rate_columns_by_header_name() {
        let snapshot = LivePricing::from_openai_document(
            OPENAI_MARKDOWN_SPLIT_CACHE_WRITES,
            NaiveDate::from_ymd_opt(2026, 11, 20).unwrap(),
        )
        .unwrap();
        assert_eq!(snapshot.intervals().len(), 22);
        assert_openai_standard_rates(
            &snapshot,
            &[
                ("gpt-6.2-astra", 8.0, Some(0.4), 40.0),
                ("gpt-6.2-sol", 2.0, Some(0.1), 10.0),
                ("gpt-5.4", 2.5, Some(0.25), 15.0),
                ("gpt-5.4-pro", 30.0, None, 180.0),
                ("gpt-5.4-mini", 0.75, Some(0.075), 4.5),
                ("gpt-5.2-pro", 21.0, None, 168.0),
            ],
        );
        assert!(
            !snapshot
                .intervals()
                .iter()
                .any(|row| row.model_id == "gpt-6-luna"),
            "Batch rows must not supply standard rates"
        );
    }

    #[test]
    fn rejects_ambiguous_or_unknown_openai_markdown_tables() {
        let pricing = OPENAI_MARKDOWN_SPLIT_CACHE_WRITES;
        let flat_header = "| Model | Input | Output | Cached input |";
        for (pricing, expected) in [
            (
                pricing.replace("| gpt-5.2-pro |", "| gpt-6.2-sol |"),
                "lists model gpt-6.2-sol more than once",
            ),
            (
                pricing.replacen("Short context 30m write", "Short context output", 1),
                "exactly one 'Short context output' column",
            ),
            (
                pricing.replace(flat_header, "| Model | Input | Output | Cached |"),
                "exactly one 'Cached input' column",
            ),
            (
                pricing.replace(flat_header, "| Model | Price | Unit | Note |"),
                "unexpected columns: Model | Price | Unit | Note",
            ),
            (
                pricing.replace(flat_header, "| Name | Input | Output | Cached input |"),
                "does not start with a Model column",
            ),
        ] {
            let err = LivePricing::from_openai_document(
                &pricing,
                NaiveDate::from_ymd_opt(2026, 11, 20).unwrap(),
            )
            .unwrap_err();
            assert!(format!("{err:#}").contains(expected), "{err:#}");
        }
    }

    #[test]
    fn refresh_from_split_cache_write_layout_prices_new_model_usage() {
        let db = Database::open_in_memory().unwrap();
        let usage = TokenRecord {
            provider: ProviderId::Codex,
            request_id: "gpt-6-2-sol-request".into(),
            session_id: "gpt-6-2-sol-session".into(),
            uuid: "gpt-6-2-sol-request".into(),
            timestamp: "2026-11-19T01:14:33.044Z".parse().unwrap(),
            model: ModelFamily::Unknown,
            model_id: "gpt-6.2-sol".into(),
            input_tokens: 2_000_000,
            output_tokens: 1_000_000,
            cache_creation_tokens: 0,
            cache_read_tokens: 0,
            cached_input_tokens: 1_000_000,
            reasoning_output_tokens: 200_000,
            cache_creation_5m_tokens: 0,
            cache_creation_1h_tokens: 0,
            service_tier: None,
            speed: None,
            region: None,
            processing_mode: Some("standard".into()),
            cost_usd: 0.0,
            project: "test".into(),
            source_file: "/tmp/gpt-6-2-sol.jsonl".into(),
            is_subagent: false,
        };
        db.insert_records(std::slice::from_ref(&usage)).unwrap();
        assert!(crate::db::pricing::calculate_record_cost(db.conn(), &usage).is_err());

        // The retrieval date is after the usage. Backdating must cover it.
        let snapshot = LivePricing::from_openai_document(
            OPENAI_MARKDOWN_SPLIT_CACHE_WRITES,
            NaiveDate::from_ymd_opt(2026, 11, 20).unwrap(),
        )
        .unwrap()
        .cover_unpriced_observed_usage(db.conn())
        .unwrap();
        db.refresh_pricing(&snapshot).unwrap();

        // 1M uncached input at $2, 1M cached input at $0.10 and 1M output at
        // $10. Reasoning tokens are part of output.
        let cost = crate::db::pricing::calculate_record_cost(db.conn(), &usage).unwrap();
        assert!((cost - 12.1).abs() < 1e-9, "{cost}");
        let summary = crate::db::query::query_summary(db.conn(), &Default::default()).unwrap();
        assert!((summary.cost_usd - 12.1).abs() < 1e-9);
    }

    #[test]
    fn rejects_malformed_openai_markdown_without_using_another_table() {
        for pricing in [
            OPENAI_MARKDOWN.replace("Short context output", "Different output"),
            OPENAI_MARKDOWN.replace("| $75.00 |", "|"),
            OPENAI_MARKDOWN.replace("$50.00", "-"),
            OPENAI_MARKDOWN.replace("$50.00", "$NaN"),
            OPENAI_MARKDOWN.replace("$50.00", "$-1"),
            OPENAI_MARKDOWN.replace("| gpt-6-astra |", "| |"),
            "### Standard pricing data\n".into(),
        ] {
            assert!(
                LivePricing::from_openai_document(
                    &pricing,
                    NaiveDate::from_ymd_opt(2026, 9, 10).unwrap()
                )
                .is_err()
            );
        }
    }

    #[test]
    fn rejects_ambiguous_legacy_openai_price_columns() {
        assert!(parse_openai_row(r#"["gpt-6-astra", 10, 1, 12.5, 50, 20, 2, 25, 75],"#).is_err());
    }

    #[test]
    fn parses_new_claude_models_with_reviewed_legacy_ids_and_cache_read_footnotes() {
        let pricing = r#"
## Model pricing
| Claude Fable 5.1 | $10 / MTok | $12.50 / MTok | $20 / MTok | $0.25 / MTok1 | $50 / MTok |
| Claude Mythos 5.1 ([limited availability](https://anthropic.com/glasswing)) | $10 / MTok | $12.50 / MTok | $20 / MTok | $0.25 / MTok1 | $50 / MTok |
| Claude Opus 5 | $5 / MTok | $6.25 / MTok | $10 / MTok | $0.50 / MTok | $25 / MTok |
| Claude Opus 4.8 | $5 / MTok | $6.25 / MTok | $10 / MTok | $0.50 / MTok | $25 / MTok |
| Claude Sonnet 5 | $2 / MTok | $2.50 / MTok | $4 / MTok | $0.20 / MTok | $10 / MTok |
<Note>done</Note>
"#;
        let snapshot = LivePricing::from_anthropic_documents(
            pricing,
            "`claude-fable-5-1` `claude-opus-5` `claude-sonnet-5`",
            NaiveDate::from_ymd_opt(2026, 9, 10).unwrap(),
        )
        .unwrap();
        assert_eq!(snapshot.intervals().len(), 60);
        for model in ["claude-fable-5-1", "claude-mythos-5-1"] {
            let cache_read = snapshot
                .intervals()
                .iter()
                .find(|row| {
                    row.model_id == model
                        && row.token_category == TokenCategory::CacheRead
                        && row.dimensions.is_default()
                })
                .unwrap();
            assert_eq!(cache_read.rate_per_1m_tokens, 0.25);
        }
        for model in ["claude-opus-5", "claude-opus-4-8", "claude-sonnet-5"] {
            assert!(
                snapshot
                    .intervals()
                    .iter()
                    .any(|row| row.model_id == model
                        && row.dimensions.region.as_deref() == Some("us"))
            );
        }
    }

    #[test]
    fn brand_new_exact_model_is_backdated_to_observed_usage() {
        let db = Database::open_in_memory().unwrap();
        db.insert_records(&[TokenRecord {
            provider: ProviderId::Codex,
            request_id: "new-model-request".into(),
            session_id: "new-model-session".into(),
            uuid: "new-model-request".into(),
            timestamp: "2026-07-01T12:00:00Z".parse().unwrap(),
            model: ModelFamily::Unknown,
            model_id: "gpt-new".into(),
            input_tokens: 100,
            output_tokens: 20,
            cache_creation_tokens: 0,
            cache_read_tokens: 0,
            cached_input_tokens: 10,
            reasoning_output_tokens: 0,
            cache_creation_5m_tokens: 0,
            cache_creation_1h_tokens: 0,
            service_tier: None,
            speed: None,
            region: None,
            processing_mode: Some("standard".into()),
            cost_usd: 0.0,
            project: "test".into(),
            source_file: "/tmp/new-model.jsonl".into(),
            is_subagent: false,
        }])
        .unwrap();
        let pricing = r#"
<div data-content-switcher-pane data-value="standard">
rows={[
  ["gpt-new", 2, 0.2, 10],
]}
</div>
<div data-content-switcher-pane data-value="batch">
"#;
        let fetcher = LivePricing::from_openai_document(
            pricing,
            NaiveDate::from_ymd_opt(2026, 7, 15).unwrap(),
        )
        .unwrap()
        .cover_unpriced_observed_usage(db.conn())
        .unwrap();
        let expected: DateTime<Utc> = "2026-07-01T12:00:00Z".parse().unwrap();
        assert!(fetcher.intervals.iter().all(|interval| {
            interval.token_category == TokenCategory::ReasoningOutput
                || interval.effective_from == expected
        }));
    }
}

use chrono::{DateTime, Utc};
use serde::Serialize;
use std::fmt;

use crate::domain::provider::ProviderId;

/// Model family used for filtering. Pricing uses the exact model ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ModelFamily {
    Opus,
    Sonnet,
    Haiku,
    Fable,
    Mythos,
    Unknown,
}

impl ModelFamily {
    pub fn classify(model_id: &str) -> Self {
        let model_id = model_id.to_ascii_lowercase();
        if model_id.contains("opus") {
            Self::Opus
        } else if model_id.contains("sonnet") {
            Self::Sonnet
        } else if model_id.contains("haiku") {
            Self::Haiku
        } else if model_id.contains("fable") {
            Self::Fable
        } else if model_id.contains("mythos") {
            Self::Mythos
        } else {
            Self::Unknown
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Opus => "opus",
            Self::Sonnet => "sonnet",
            Self::Haiku => "haiku",
            Self::Fable => "fable",
            Self::Mythos => "mythos",
            Self::Unknown => "unknown",
        }
    }
}

impl fmt::Display for ModelFamily {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for ModelFamily {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_ascii_lowercase().as_str() {
            "opus" => Ok(Self::Opus),
            "sonnet" => Ok(Self::Sonnet),
            "haiku" => Ok(Self::Haiku),
            "fable" => Ok(Self::Fable),
            "mythos" => Ok(Self::Mythos),
            _ => Err(format!("unknown model family '{s}'")),
        }
    }
}

/// A single deduplicated API request's token usage.
#[derive(Debug, Clone)]
pub struct TokenRecord {
    pub provider: ProviderId,
    pub request_id: String,
    pub session_id: String,
    pub uuid: String,
    pub timestamp: DateTime<Utc>,
    /// Family used by the model filter. See [`Self::model_id`] for the provider identifier.
    pub model: ModelFamily,
    pub model_id: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_creation_tokens: u64,
    pub cache_read_tokens: u64,
    pub cached_input_tokens: u64,
    pub reasoning_output_tokens: u64,
    pub cache_creation_5m_tokens: u64,
    pub cache_creation_1h_tokens: u64,
    pub service_tier: Option<String>,
    pub speed: Option<String>,
    pub region: Option<String>,
    pub processing_mode: Option<String>,
    /// Legacy storage field. Report queries read prices from the derived request cost cache.
    pub cost_usd: f64,
    pub project: String,
    pub source_file: String,
    pub is_subagent: bool,
}

/// A single row in an aggregated report.
#[derive(Debug, Clone, Default, Serialize)]
pub struct AggregatedRow {
    /// Group label in public output. This can be a time bucket, provider, project, or provider/model ID.
    pub period: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_creation_tokens: u64,
    pub cache_read_tokens: u64,
    pub cached_input_tokens: u64,
    pub reasoning_output_tokens: u64,
    pub total_tokens: u64,
    pub cost_usd: f64,
    /// If true, some usage in this group has no applicable rate. Display the cost as unavailable.
    #[serde(skip)]
    pub cost_unavailable: bool,
    pub request_count: u64,
    pub session_count: u64,
}

impl AggregatedRow {
    /// Sum the fields of the supplied rows. Session counts are additive only for disjoint sessions.
    /// Use [`crate::db::query::query_table_report`] for a footer across overlapping groups.
    pub fn sum(rows: &[Self]) -> Self {
        let mut total = Self {
            period: "total".into(),
            provider: None,
            model_id: None,
            project: None,
            ..Default::default()
        };
        for row in rows {
            total.input_tokens += row.input_tokens;
            total.output_tokens += row.output_tokens;
            total.cache_creation_tokens += row.cache_creation_tokens;
            total.cache_read_tokens += row.cache_read_tokens;
            total.cached_input_tokens += row.cached_input_tokens;
            total.reasoning_output_tokens += row.reasoning_output_tokens;
            total.total_tokens += row.total_tokens;
            total.cost_unavailable |= row.cost_unavailable;
            total.cost_usd += row.cost_usd;
            total.request_count += row.request_count;
            total.session_count += row.session_count;
        }
        total
    }
}

/// Format a token count for display: 0, 856, 52.3 K, 1.2 M, etc.
pub fn format_tokens(tokens: u64) -> String {
    match tokens {
        0 => "0".into(),
        1..=999 => format!("{tokens}"),
        1_000..=99_999 => format!("{:.1} K", tokens as f64 / 1_000.0),
        100_000..=999_999 => format!("{} K", tokens / 1_000),
        1_000_000..=99_999_999 => format!("{:.1} M", tokens as f64 / 1_000_000.0),
        100_000_000..=999_999_999 => format!("{} M", tokens / 1_000_000),
        _ => format!("{:.1} B", tokens as f64 / 1_000_000_000.0),
    }
}

/// Format a USD cost for display.
pub fn format_cost(usd: f64) -> String {
    if usd < 0.01 {
        "$0.00".into()
    } else if usd < 10.0 {
        format!("${usd:.2}")
    } else if usd < 100.0 {
        format!("${usd:.1}")
    } else {
        format!("${usd:.0}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_model_family_classify() {
        assert_eq!(ModelFamily::classify("claude-opus-4-6"), ModelFamily::Opus);
        assert_eq!(
            ModelFamily::classify("claude-sonnet-4-5-20250929"),
            ModelFamily::Sonnet
        );
        assert_eq!(
            ModelFamily::classify("claude-haiku-4-5-20251001"),
            ModelFamily::Haiku
        );
        assert_eq!(ModelFamily::classify("sonnet"), ModelFamily::Sonnet);
        assert_eq!(ModelFamily::classify("gpt-4"), ModelFamily::Unknown);
    }

    #[test]
    fn test_model_family_from_str_trait() {
        assert_eq!("opus".parse::<ModelFamily>().unwrap(), ModelFamily::Opus);
        assert_eq!(
            "Sonnet".parse::<ModelFamily>().unwrap(),
            ModelFamily::Sonnet
        );
        assert!("gpt-4".parse::<ModelFamily>().is_err());
    }

    #[test]
    fn test_new_claude_families() {
        for (name, family) in [
            ("fable", ModelFamily::Fable),
            ("mythos", ModelFamily::Mythos),
        ] {
            assert_eq!(ModelFamily::classify(&format!("claude-{name}-5-1")), family);
            assert_eq!(name.to_uppercase().parse::<ModelFamily>().unwrap(), family);
            assert_eq!(family.to_string(), name);
        }
        assert_eq!(ModelFamily::classify("claude-opus-5"), ModelFamily::Opus);
        assert_eq!(
            ModelFamily::classify("claude-sonnet-5"),
            ModelFamily::Sonnet
        );
        assert_eq!(ModelFamily::classify("gpt-6-astra"), ModelFamily::Unknown);
    }

    #[test]
    fn test_aggregated_row_sum() {
        let rows = vec![
            AggregatedRow {
                input_tokens: 100,
                output_tokens: 50,
                cost_usd: 1.0,
                request_count: 2,
                ..Default::default()
            },
            AggregatedRow {
                input_tokens: 200,
                output_tokens: 80,
                cost_usd: 2.0,
                request_count: 3,
                ..Default::default()
            },
        ];
        let total = AggregatedRow::sum(&rows);
        assert_eq!(total.input_tokens, 300);
        assert_eq!(total.output_tokens, 130);
        assert_eq!(total.request_count, 5);
        assert!((total.cost_usd - 3.0).abs() < 0.001);
    }

    #[test]
    fn test_format_tokens() {
        assert_eq!(format_tokens(0), "0");
        assert_eq!(format_tokens(500), "500");
        assert_eq!(format_tokens(1500), "1.5 K");
        assert_eq!(format_tokens(150_000), "150 K");
        assert_eq!(format_tokens(1_500_000), "1.5 M");
    }

    #[test]
    fn test_format_cost() {
        assert_eq!(format_cost(0.005), "$0.00");
        assert_eq!(format_cost(1.23), "$1.23");
        assert_eq!(format_cost(45.6), "$45.6");
        assert_eq!(format_cost(123.0), "$123");
    }

    #[test]
    fn test_format_tokens_all_ranges() {
        assert_eq!(format_tokens(0), "0");
        assert_eq!(format_tokens(999), "999");
        assert_eq!(format_tokens(1_000), "1.0 K");
        assert_eq!(format_tokens(99_999), "100.0 K");
        assert_eq!(format_tokens(100_000), "100 K");
        assert_eq!(format_tokens(999_999), "999 K");
        assert_eq!(format_tokens(1_000_000), "1.0 M");
        assert_eq!(format_tokens(99_999_999), "100.0 M");
        assert_eq!(format_tokens(100_000_000), "100 M");
        assert_eq!(format_tokens(1_000_000_000), "1.0 B");
    }

    #[test]
    fn test_format_cost_edge_cases() {
        assert_eq!(format_cost(0.0), "$0.00");
        assert_eq!(format_cost(0.009), "$0.00");
        assert_eq!(format_cost(0.01), "$0.01");
        assert_eq!(format_cost(9.99), "$9.99");
        assert_eq!(format_cost(10.0), "$10.0");
        assert_eq!(format_cost(99.9), "$99.9");
        assert_eq!(format_cost(100.0), "$100");
        assert_eq!(format_cost(1000.5), "$1000");
    }

    #[test]
    fn test_model_family_display() {
        assert_eq!(ModelFamily::Opus.to_string(), "opus");
        assert_eq!(ModelFamily::Unknown.to_string(), "unknown");
    }

    #[test]
    fn test_model_family_classify_case_insensitive() {
        assert_eq!(ModelFamily::classify("Claude-OPUS-4-6"), ModelFamily::Opus);
        assert_eq!(ModelFamily::classify("SONNET"), ModelFamily::Sonnet);
    }

    #[test]
    fn test_aggregated_row_sum_empty() {
        let total = AggregatedRow::sum(&[]);
        assert_eq!(total.total_tokens, 0);
        assert_eq!(total.period, "total");
    }
}

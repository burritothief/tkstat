//! Parse command-line arguments and resolve the report, output format, and cost policy.

use chrono::NaiveDate;
use clap::{ArgGroup, Parser, ValueEnum};

use crate::db::query::QueryFilter;
use crate::domain::period::{ReportTimeZone, TimePeriod};
use crate::domain::provider::{
    ALL_PROVIDERS_LABEL, CLAUDE_CODE_PROVIDER, CODEX_PROVIDER, ProviderId,
};

/// Metric to use for chart/heatmap rendering.
#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ChartMetric {
    Tokens,
    Cost,
    Input,
    Output,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ProviderSelection {
    All,
    #[value(name = "claude-code", alias = "claude")]
    ClaudeCode,
    Codex,
}

/// Earlier name for [`ProviderSelection`].
pub use ProviderSelection as ProviderArg;

impl ProviderSelection {
    /// Return the database filter. An unrestricted selection has no provider predicate.
    pub const fn single_provider(self) -> Option<ProviderId> {
        match self {
            Self::All => None,
            Self::ClaudeCode => Some(ProviderId::ClaudeCode),
            Self::Codex => Some(ProviderId::Codex),
        }
    }

    /// Compatibility spelling for [`Self::single_provider`].
    pub const fn provider(self) -> Option<ProviderId> {
        self.single_provider()
    }

    pub fn providers(self) -> &'static [ProviderId] {
        match self {
            Self::All => &ProviderId::ALL,
            Self::ClaudeCode => &[ProviderId::ClaudeCode],
            Self::Codex => &[ProviderId::Codex],
        }
    }
}

/// Resolved output mode from CLI flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputMode {
    Table(TimePeriod),
    TopDays,
    ByModel,
    ByProvider,
    ByProject,
    Budget,
    CostExplain,
    Summary,
    Heatmap,
    Chart,
    Json(TimePeriod),
    Oneline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputFormat {
    Text,
    Json,
    Csv,
}

#[derive(Debug)]
pub enum CommandAction {
    Doctor,
    AuditPricing,
    SeedPricing,
    RefreshPricing,
    ImportPricing(std::path::PathBuf),
    Report(ReportOptions),
}

pub struct ResolvedCommand {
    pub cli: Cli,
    pub action: CommandAction,
}

#[derive(Debug)]
pub struct ReportOptions {
    pub mode: OutputMode,
    pub columns: Vec<crate::render::columns::Column>,
    pub format: OutputFormat,
    pub cost_policy: crate::db::query::CostPolicy,
}

#[derive(Parser, Debug)]
#[command(
    name = "tkstat",
    about = "vnstat-style monitor for Claude Code and Codex token usage",
    version,
    disable_help_flag = true,
    group(
        ArgGroup::new("period")
            .args(["fiveminutes", "hourly", "daily", "monthly", "yearly"])
            .multiple(false)
    ),
    group(
        ArgGroup::new("report_mode")
            .args([
                "top",
                "summary",
                "budget",
                "heatmap",
                "chart",
                "by_model",
                "by_provider",
                "by_project",
                "oneline",
                "cost_explain"
            ])
            .multiple(false)
            .conflicts_with("period")
    ),
    group(
        ArgGroup::new("maintenance")
            .args([
                "doctor",
                "pricing_audit",
                "pricing_seed",
                "pricing_refresh",
                "pricing_import"
            ])
            .multiple(false)
            .conflicts_with("period")
            .conflicts_with("report_mode")
    ),
    after_help = "Examples:\n  tkstat            Daily token usage (default, system-local dates)\n  tkstat --utc -d   Daily stats with UTC calendar buckets\n  tkstat -5         5-minute resolution\n  tkstat -h         Hourly statistics\n  tkstat -m         Monthly summary\n  tkstat -t 10      Top 10 days by usage\n  tkstat --model opus   Filter by model family alias\n  tkstat --model claude-sonnet-4-5-20250929   Filter by exact model id\n  tkstat --by-model     Group by exact model id\n  tkstat --by-provider  Group by provider\n  tkstat --by-project   Group by project\n  tkstat --budget       Budget consumption\n  tkstat --heatmap  GitHub-style usage calendar\n  tkstat --chart    Braille time-series chart\n  tkstat --json -d  Daily stats as JSON"
)]
pub struct Cli {
    /// Print help
    #[arg(long = "help", action = clap::ArgAction::Help)]
    pub help: Option<bool>,

    // -- Time granularity --
    /// Show 5-minute resolution statistics
    #[arg(short = '5', long = "fiveminutes")]
    pub fiveminutes: bool,

    /// Show hourly statistics
    #[arg(short = 'h', long = "hourly")]
    pub hourly: bool,

    /// Show daily statistics (default)
    #[arg(short = 'd', long = "daily")]
    pub daily: bool,

    /// Show monthly statistics
    #[arg(short = 'm', long = "monthly")]
    pub monthly: bool,

    /// Show yearly statistics
    #[arg(short = 'y', long = "yearly")]
    pub yearly: bool,

    /// Show top N days by usage
    #[arg(
        short = 't',
        long = "top",
        value_name = "N",
        value_parser = parse_positive_u32
    )]
    pub top: Option<Option<u32>>,

    /// Show short summary
    #[arg(short = 's', long = "summary")]
    pub summary: bool,

    /// Show budget consumption report
    #[arg(long = "budget")]
    pub budget: bool,

    // -- Chart modes --
    /// Show GitHub-style contribution heatmap
    #[arg(long = "heatmap")]
    pub heatmap: bool,

    /// Show braille-dot time series chart
    #[arg(long = "chart")]
    pub chart: bool,

    /// Metric for chart/heatmap
    #[arg(
        long = "chart-metric",
        value_name = "METRIC",
        value_enum,
        default_value = "cost"
    )]
    pub chart_metric: ChartMetric,

    // -- Filters --
    /// Filter by exact model id, or family alias (opus, sonnet, haiku, fable, mythos)
    #[arg(long = "model", value_name = "MODEL")]
    pub model: Option<String>,

    /// Ingest/query provider (all, claude-code, codex; alias: claude)
    #[arg(
        long = "provider",
        value_name = "PROVIDER",
        value_enum,
        default_value = "all"
    )]
    pub provider: ProviderSelection,

    /// Filter by model family (opus, sonnet, haiku, fable, mythos)
    #[arg(long = "model-family", value_name = "FAMILY")]
    pub model_family: Option<String>,

    /// Group usage by exact model id
    #[arg(long = "by-model")]
    pub by_model: bool,

    /// Group usage by provider
    #[arg(long = "by-provider")]
    pub by_provider: bool,

    /// Group usage by project
    #[arg(long = "by-project")]
    pub by_project: bool,

    /// Filter by project name (substring match)
    #[arg(short = 'p', long = "project", value_name = "PROJECT")]
    pub project: Option<String>,

    /// Filter by session ID (prefix match)
    #[arg(long = "session", value_name = "SESSION_ID")]
    pub session: Option<String>,

    /// Begin system-local report date for filtering (YYYY-MM-DD); use --utc for UTC
    #[arg(short = 'b', long = "begin", value_name = "DATE")]
    pub begin: Option<NaiveDate>,

    /// End system-local report date for filtering (YYYY-MM-DD); use --utc for UTC
    #[arg(short = 'e', long = "end", value_name = "DATE")]
    pub end: Option<NaiveDate>,

    /// Use UTC calendar boundaries instead of the system local timezone
    #[arg(long = "utc")]
    pub utc: bool,

    /// Maximum number of rows to display
    #[arg(long = "limit", value_name = "N", value_parser = parse_positive_u32)]
    pub limit: Option<u32>,

    // -- Output format --
    /// Output as JSON
    #[arg(
        long = "json",
        conflicts_with_all = [
            "oneline",
            "chart",
            "heatmap",
            "summary",
            "pricing_seed",
            "pricing_refresh",
            "pricing_import"
        ]
    )]
    pub json: bool,

    /// Single-line output
    #[arg(long = "oneline")]
    pub oneline: bool,

    /// Output table-shaped reports as CSV
    #[arg(
        long = "csv",
        conflicts_with_all = [
            "json",
            "oneline",
            "chart",
            "heatmap",
            "summary",
            "doctor",
            "budget",
            "cost_explain",
            "pricing_seed",
            "pricing_refresh",
            "pricing_import",
            "pricing_audit"
        ]
    )]
    pub csv: bool,

    /// Inspect tkstat runtime state without ingesting or refreshing
    #[arg(long = "doctor")]
    pub doctor: bool,

    /// Audit local pricing coverage without ingesting or refreshing
    #[arg(long = "pricing-audit")]
    pub pricing_audit: bool,

    /// Explain cost confidence and pricing assumptions for the selected usage
    #[arg(
        long = "cost-explain",
        conflicts_with_all = [
            "csv",
            "oneline",
            "chart",
            "heatmap",
            "summary",
            "budget",
            "doctor",
            "pricing_seed",
            "pricing_refresh",
            "pricing_import",
            "pricing_audit",
            "by_model",
            "by_provider",
            "by_project"
        ]
    )]
    pub cost_explain: bool,

    /// Columns to display (comma-separated: input,output,cache_rd,cache_cr,cached_input,reasoning_output,total,cost,reqs,sessions)
    #[arg(long = "columns", value_name = "COLS")]
    pub columns: Option<String>,

    /// Disable colors (NO_COLOR=1 is also supported)
    #[arg(long = "no-color")]
    pub no_color: bool,

    // -- Database --
    /// Force full re-ingestion
    #[arg(long = "force-update", conflicts_with = "maintenance")]
    pub force_update: bool,

    /// Path to the SQLite database
    #[arg(long = "db", value_name = "PATH")]
    pub db_path: Option<String>,

    /// Path to Claude data directory
    #[arg(long = "data-dir", value_name = "PATH")]
    pub data_dir: Option<String>,

    /// Seed bundled pricing intervals into the local database and exit
    #[arg(long = "pricing-seed")]
    pub pricing_seed: bool,

    /// Fetch official provider pricing, update intervals, reprice usage, and exit
    #[arg(long = "pricing-refresh")]
    pub pricing_refresh: bool,

    /// Import a reviewed pricing catalog JSON file into the local database and exit
    #[arg(long = "pricing-import", value_name = "PATH")]
    pub pricing_import: Option<String>,

    /// Exclude subagent usage
    #[arg(long = "no-subagents")]
    pub no_subagents: bool,

    /// Warn when any daily filtered cost reaches this USD threshold
    #[arg(
        long = "daily-budget-usd",
        value_name = "AMOUNT",
        value_parser = parse_positive_f64
    )]
    pub daily_budget_usd: Option<f64>,

    /// Warn when any monthly filtered cost reaches this USD threshold
    #[arg(
        long = "monthly-budget-usd",
        value_name = "AMOUNT",
        value_parser = parse_positive_f64
    )]
    pub monthly_budget_usd: Option<f64>,
}

fn parse_positive_u32(value: &str) -> Result<u32, String> {
    let value = value
        .parse::<u32>()
        .map_err(|_| format!("expected a positive integer, got {value:?}"))?;
    if value == 0 {
        return Err("value must be greater than zero".to_string());
    }
    Ok(value)
}

fn parse_positive_f64(value: &str) -> Result<f64, String> {
    let value = value
        .parse::<f64>()
        .map_err(|_| format!("expected a positive number, got {value:?}"))?;
    if !value.is_finite() || value <= 0.0 {
        return Err("value must be finite and greater than zero".to_string());
    }
    Ok(value)
}

impl Cli {
    /// Resolve report defaults and validate the arguments before opening the database.
    ///
    /// # Errors
    ///
    /// Returns the argument error for an inverted date range or an invalid column list.
    pub fn into_command(mut self) -> Result<ResolvedCommand, String> {
        use crate::db::query::CostPolicy;
        use crate::render::columns::{self, Column};
        self.validate()?;
        let columns = self
            .columns
            .as_deref()
            .map(columns::parse_columns)
            .transpose()?
            .unwrap_or_else(columns::default_columns);
        let format = if self.json {
            OutputFormat::Json
        } else if self.csv {
            OutputFormat::Csv
        } else {
            OutputFormat::Text
        };
        let mode = self.output_mode();
        let cost_policy =
            if self.json || self.daily_budget_usd.is_some() || self.monthly_budget_usd.is_some() {
                CostPolicy::Required
            } else {
                match mode {
                    OutputMode::Chart | OutputMode::Heatmap => {
                        matches!(self.chart_metric, ChartMetric::Cost).into()
                    }
                    OutputMode::CostExplain
                    | OutputMode::Budget
                    | OutputMode::Oneline
                    | OutputMode::Summary => CostPolicy::Required,
                    _ if !columns.contains(&Column::Cost) => CostPolicy::Omit,
                    _ if self.columns.is_none() && format == OutputFormat::Text => {
                        CostPolicy::IfAvailable
                    }
                    _ => CostPolicy::Required,
                }
            };
        let action = if self.doctor {
            CommandAction::Doctor
        } else if self.pricing_audit {
            CommandAction::AuditPricing
        } else if self.pricing_seed {
            CommandAction::SeedPricing
        } else if self.pricing_refresh {
            CommandAction::RefreshPricing
        } else if let Some(path) = self.pricing_import.take() {
            CommandAction::ImportPricing(path.into())
        } else {
            CommandAction::Report(ReportOptions {
                mode,
                columns,
                format,
                cost_policy,
            })
        };
        Ok(ResolvedCommand { cli: self, action })
    }

    /// Validate relationships that clap cannot express declaratively.
    pub fn validate(&self) -> Result<(), String> {
        if let (Some(begin), Some(end)) = (self.begin, self.end)
            && begin > end
        {
            return Err(format!(
                "--begin ({begin}) must not be later than --end ({end})"
            ));
        }
        Ok(())
    }

    pub fn provider_label(&self) -> &'static str {
        match self.provider {
            ProviderSelection::All => ALL_PROVIDERS_LABEL,
            ProviderSelection::ClaudeCode => CLAUDE_CODE_PROVIDER,
            ProviderSelection::Codex => CODEX_PROVIDER,
        }
    }

    /// Resolve the time period from CLI flags.
    pub fn period(&self) -> TimePeriod {
        if self.fiveminutes {
            TimePeriod::FiveMinutes
        } else if self.hourly {
            TimePeriod::Hourly
        } else if self.monthly {
            TimePeriod::Monthly
        } else if self.yearly {
            TimePeriod::Yearly
        } else {
            TimePeriod::Daily
        }
    }

    /// Resolve the output mode from CLI flags.
    pub fn output_mode(&self) -> OutputMode {
        let period = self.period();
        if self.cost_explain {
            OutputMode::CostExplain
        } else if self.budget {
            OutputMode::Budget
        } else if self.by_project {
            OutputMode::ByProject
        } else if self.by_provider {
            OutputMode::ByProvider
        } else if self.by_model {
            OutputMode::ByModel
        } else if self.heatmap {
            OutputMode::Heatmap
        } else if self.chart {
            OutputMode::Chart
        } else if self.summary {
            OutputMode::Summary
        } else if self.oneline {
            OutputMode::Oneline
        } else if self.json {
            if self.top.is_some() {
                OutputMode::TopDays
            } else {
                OutputMode::Json(period)
            }
        } else if self.top.is_some() {
            OutputMode::TopDays
        } else {
            OutputMode::Table(period)
        }
    }

    /// Resolve the effective row limit.
    pub fn effective_limit(&self) -> u32 {
        if let Some(limit) = self.limit {
            return limit;
        }
        if let Some(Some(n)) = self.top {
            return n;
        }
        if self.top.is_some() {
            return 10;
        }
        self.period().default_limit()
    }

    /// Build a query filter from CLI flags.
    pub fn query_filter(&self) -> QueryFilter {
        QueryFilter {
            begin: self.begin,
            end: self.end,
            report_timezone: if self.utc {
                ReportTimeZone::Utc
            } else {
                ReportTimeZone::Local
            },
            provider: self.provider.single_provider(),
            model: self.model.clone(),
            model_family: self.model_family.clone(),
            project: self.project.clone(),
            session: self.session.clone(),
            include_subagents: !self.no_subagents,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::{CommandFactory, Parser};

    #[test]
    fn test_by_model_flag_selects_model_report() {
        let cli = Cli::parse_from(["tkstat", "--by-model"]);
        assert!(matches!(cli.output_mode(), OutputMode::ByModel));
    }

    #[test]
    fn test_by_provider_flag_selects_provider_report() {
        let cli = Cli::parse_from(["tkstat", "--by-provider"]);
        assert!(matches!(cli.output_mode(), OutputMode::ByProvider));
    }

    #[test]
    fn test_by_project_flag_selects_project_report() {
        let cli = Cli::parse_from(["tkstat", "--by-project"]);
        assert!(matches!(cli.output_mode(), OutputMode::ByProject));
    }

    #[test]
    fn test_budget_flag_selects_budget_report() {
        let cli = Cli::parse_from(["tkstat", "--budget"]);
        assert!(matches!(cli.output_mode(), OutputMode::Budget));
    }

    #[test]
    fn test_cost_explain_flag_selects_cost_explain_report() {
        let cli = Cli::parse_from(["tkstat", "--cost-explain"]);
        assert!(matches!(cli.output_mode(), OutputMode::CostExplain));
    }

    #[test]
    fn test_model_and_model_family_flags_populate_filter() {
        let cli = Cli::parse_from([
            "tkstat",
            "--model",
            "claude-sonnet-4-5-20250929",
            "--model-family",
            "sonnet",
        ]);
        let filter = cli.query_filter();
        assert_eq!(filter.model.as_deref(), Some("claude-sonnet-4-5-20250929"));
        assert_eq!(filter.model_family.as_deref(), Some("sonnet"));
    }

    #[test]
    fn test_provider_flag_parses_codex() {
        let cli = Cli::parse_from(["tkstat", "--provider", "codex"]);
        assert_eq!(cli.provider.single_provider(), Some(ProviderId::Codex));
        assert_eq!(cli.query_filter().provider, Some(ProviderId::Codex));
    }

    #[test]
    fn test_provider_flag_canonicalizes_claude_code_and_alias() {
        let canonical = Cli::parse_from(["tkstat", "--provider", "claude-code"]);
        assert_eq!(
            canonical.provider.single_provider(),
            Some(ProviderId::ClaudeCode)
        );
        assert_eq!(
            canonical.query_filter().provider,
            Some(ProviderId::ClaudeCode)
        );
        assert_eq!(canonical.provider_label(), "claude-code");

        let alias = Cli::parse_from(["tkstat", "--provider", "claude"]);
        assert_eq!(
            alias.provider.single_provider(),
            Some(ProviderId::ClaudeCode)
        );
        assert_eq!(alias.query_filter().provider, Some(ProviderId::ClaudeCode));
        assert_eq!(alias.provider_label(), "claude-code");
    }

    #[test]
    fn test_report_timezone_defaults_local_and_utc_flag_overrides() {
        let default = Cli::parse_from(["tkstat"]);
        assert_eq!(
            default.query_filter().report_timezone,
            ReportTimeZone::Local
        );

        let utc = Cli::parse_from(["tkstat", "--utc"]);
        assert_eq!(utc.query_filter().report_timezone, ReportTimeZone::Utc);
    }

    #[test]
    fn test_help_mentions_model_report_flags() {
        let help = Cli::command().render_long_help().to_string();
        assert!(help.contains("--by-model"));
        assert!(help.contains("--by-provider"));
        assert!(help.contains("--by-project"));
        assert!(help.contains("--model-family"));
        assert!(help.contains("--provider"));
        assert!(help.contains("--pricing-seed"));
        assert!(help.contains("--pricing-refresh"));
        assert!(help.contains("--pricing-import"));
        assert!(help.contains("--pricing-audit"));
        assert!(help.contains("--cost-explain"));
        assert!(help.contains("--doctor"));
        assert!(help.contains("--csv"));
        assert!(help.contains("--daily-budget-usd"));
        assert!(help.contains("--monthly-budget-usd"));
        assert!(help.contains("--budget"));
        assert!(help.contains("--utc"));
        assert!(help.contains("system-local report date"));
        assert!(help.contains("UTC calendar boundaries"));
        assert!(help.contains("tkstat --utc -d"));
        assert!(help.contains("exact model id"));
    }

    #[test]
    fn test_csv_conflicts_with_json_and_oneline() {
        assert!(Cli::try_parse_from(["tkstat", "--csv", "--json"]).is_err());
        assert!(Cli::try_parse_from(["tkstat", "--csv", "--oneline"]).is_err());
    }

    #[test]
    fn test_csv_conflicts_with_non_table_modes() {
        for flag in [
            "--chart",
            "--heatmap",
            "--summary",
            "--doctor",
            "--budget",
            "--pricing-seed",
            "--pricing-refresh",
            "--pricing-import",
            "--pricing-audit",
            "--cost-explain",
        ] {
            let args = if flag == "--pricing-import" {
                vec!["tkstat", "--csv", flag, "catalog.json"]
            } else {
                vec!["tkstat", "--csv", flag]
            };
            assert!(
                Cli::try_parse_from(args).is_err(),
                "--csv should conflict with {flag}"
            );
        }
    }

    #[test]
    fn test_csv_remains_available_for_table_modes() {
        assert!(Cli::try_parse_from(["tkstat", "--csv", "-d"]).is_ok());
        assert!(Cli::try_parse_from(["tkstat", "--csv", "-t", "5"]).is_ok());
        assert!(Cli::try_parse_from(["tkstat", "--csv", "--by-model"]).is_ok());
        assert!(Cli::try_parse_from(["tkstat", "--csv", "--by-provider"]).is_ok());
        assert!(Cli::try_parse_from(["tkstat", "--csv", "--by-project"]).is_ok());
    }

    #[test]
    fn test_period_and_report_modes_are_mutually_exclusive() {
        assert!(Cli::try_parse_from(["tkstat", "-h", "-m"]).is_err());
        assert!(Cli::try_parse_from(["tkstat", "--by-model", "--by-provider"]).is_err());
        assert!(Cli::try_parse_from(["tkstat", "--chart", "-d"]).is_err());
    }

    #[test]
    fn test_maintenance_commands_are_mutually_exclusive_from_reports() {
        assert!(Cli::try_parse_from(["tkstat", "--doctor", "--pricing-audit"]).is_err());
        assert!(Cli::try_parse_from(["tkstat", "--pricing-seed", "--summary"]).is_err());
    }

    #[test]
    fn test_json_rejects_modes_that_do_not_support_structured_output() {
        for flag in [
            "--oneline",
            "--chart",
            "--heatmap",
            "--summary",
            "--pricing-seed",
            "--pricing-refresh",
        ] {
            assert!(
                Cli::try_parse_from(["tkstat", "--json", flag]).is_err(),
                "--json should conflict with {flag}"
            );
        }
    }

    #[test]
    fn test_numeric_arguments_must_be_positive_and_finite() {
        for args in [
            ["tkstat", "--limit", "0"],
            ["tkstat", "--daily-budget-usd", "-1"],
            ["tkstat", "--monthly-budget-usd", "NaN"],
            ["tkstat", "--monthly-budget-usd", "inf"],
        ] {
            assert!(Cli::try_parse_from(args).is_err());
        }
    }

    #[test]
    fn test_begin_must_not_be_after_end() {
        let cli = Cli::parse_from(["tkstat", "--begin", "2026-07-17", "--end", "2026-07-16"]);
        assert!(cli.validate().is_err());
    }
}

//! Local usage reports for Claude Code and Codex.
//!
//! [`ingest::sync_with_report`] reads new session data into a [`db::Database`].
//! [`db::query::query_table_report`] reads the cached usage and prices in one snapshot.
//! Use a renderer in [`render`] to format the result.
//!
//! # Example
//!
//! ```
//! use tkstat::db::Database;
//! use tkstat::db::query::{query_table_report, CostPolicy, QueryFilter, ReportGrouping};
//! use tkstat::domain::period::TimePeriod;
//!
//! let db = Database::open_in_memory()?;
//! let report = query_table_report(
//!     db.conn(),
//!     ReportGrouping::Period(TimePeriod::Daily),
//!     &QueryFilter::default(),
//!     30,
//!     CostPolicy::Omit,
//! )?;
//! assert!(report.rows.is_empty());
//! # Ok::<(), anyhow::Error>(())
//! ```

pub mod budget;
pub mod cli;
pub mod config;
pub mod db;
pub mod diagnostics;
pub mod domain;
pub mod ingest;
pub mod render;
pub mod timing;

// Run the pricing specification's public API example with the crate doctests.
#[cfg(doctest)]
#[doc = include_str!("../docs/pricing-architecture.md")]
mod pricing_specification {}

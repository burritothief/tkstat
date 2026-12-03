use anyhow::{Result, bail};
use rusqlite::Connection;

use crate::db::schema::insert_billing_components;
use crate::db::{ensure_non_empty, u64_to_sql_i64};
use crate::domain::timestamp::format_utc_rfc3339;
use crate::domain::usage::TokenRecord;

/// Store the requests and their billing components in one transaction.
/// A Claude observation replaces an existing request only when its output count increases.
/// Return the number of new request IDs, excluding replacements.
pub fn batch_insert(conn: &Connection, records: &[TokenRecord]) -> Result<usize> {
    if records.is_empty() {
        return Ok(0);
    }

    let tx = conn.unchecked_transaction()?;
    let count = insert_in_transaction(&tx, records)?;
    tx.commit()?;
    Ok(count)
}

pub(crate) fn insert_in_transaction(
    tx: &rusqlite::Transaction<'_>,
    records: &[TokenRecord],
) -> Result<usize> {
    let mut inserted = 0;
    let mut inserted_id_range: Option<(i64, i64)> = None;
    let integrity_was_dirty: bool = tx.query_row(
        "SELECT billing_components_dirty != 0 FROM integrity_state WHERE id = 1",
        [],
        |row| row.get(0),
    )?;

    {
        let mut insert_request = tx.prepare_cached(
            "INSERT INTO token_usage
                (provider, request_id, session_id, uuid, timestamp, model_family, model_id,
                 input_tokens, output_tokens, cache_creation_tokens, cache_read_tokens,
                 cached_input_tokens, reasoning_output_tokens,
                 cost_usd, project, source_file, is_subagent)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17) ON CONFLICT(provider, request_id) DO NOTHING",
        )?;
        let mut delete_smaller_observation = tx.prepare_cached(
            "DELETE FROM token_usage WHERE provider = ?1 AND request_id = ?2 AND output_tokens < ?3",
        )?;
        let mut insert_component = tx.prepare_cached(
            "INSERT INTO usage_billing_components
                (usage_id, provider, request_id, model_id, timestamp, token_category, tokens,
                 service_tier, speed, region, processing_mode, source_detail, component_ordinal)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        )?;

        for record in records {
            validate_record(record)?;
            // A streaming Claude request can finish after the previous sync.
            // Reinsert the winning observation so components and cost share its new usage id.
            let replaced = if record.provider == crate::domain::provider::ProviderId::ClaudeCode {
                let deleted = delete_smaller_observation.execute(rusqlite::params![
                    record.provider.as_str(),
                    record.request_id,
                    u64_to_sql_i64("output_tokens", record.output_tokens)?,
                ])?;
                if deleted > 0 {
                    tx.execute(
                        "DELETE FROM usage_billing_components WHERE provider=?1 AND request_id=?2",
                        rusqlite::params![record.provider.as_str(), record.request_id],
                    )?;
                }
                deleted > 0
            } else {
                false
            };
            let changed = insert_request.execute(rusqlite::params![
                record.provider.as_str(),
                record.request_id,
                record.session_id,
                record.uuid,
                format_utc_rfc3339(record.timestamp),
                record.model.as_str(),
                record.model_id,
                u64_to_sql_i64("input_tokens", record.input_tokens)?,
                u64_to_sql_i64("output_tokens", record.output_tokens)?,
                u64_to_sql_i64("cache_creation_tokens", record.cache_creation_tokens)?,
                u64_to_sql_i64("cache_read_tokens", record.cache_read_tokens)?,
                u64_to_sql_i64("cached_input_tokens", record.cached_input_tokens)?,
                u64_to_sql_i64("reasoning_output_tokens", record.reasoning_output_tokens)?,
                record.cost_usd,
                record.project,
                record.source_file,
                record.is_subagent as i32,
            ])?;
            if changed == 0 {
                continue;
            }
            let usage_id = tx.last_insert_rowid();
            insert_billing_components(&mut insert_component, usage_id, record)?;
            inserted_id_range = Some(match inserted_id_range {
                Some((first, _)) => (first, usage_id),
                None => (usage_id, usage_id),
            });
            inserted += usize::from(!replaced);
        }
    }

    if let Some((first, last)) = inserted_id_range {
        crate::db::cost::reprice_usage_range(tx, first, last)?;
    }

    if !integrity_was_dirty {
        tx.execute(
            "UPDATE integrity_state SET billing_components_dirty = 0 WHERE id = 1",
            [],
        )?;
    }

    Ok(inserted)
}

fn validate_record(record: &TokenRecord) -> Result<()> {
    ensure_non_empty("request_id", &record.request_id)?;
    ensure_non_empty("model_id", &record.model_id)?;
    ensure_non_empty("source_file", &record.source_file)?;
    if !record.cost_usd.is_finite() {
        bail!("cost_usd must be finite");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Database;
    use crate::domain::usage::ModelFamily;
    use chrono::{DateTime, Utc};

    fn make_record(request_id: &str, output_tokens: u64) -> TokenRecord {
        TokenRecord {
            provider: crate::domain::provider::ProviderId::ClaudeCode,
            request_id: request_id.into(),
            session_id: "sess1".into(),
            uuid: "uuid1".into(),
            timestamp: Utc::now(),
            model: ModelFamily::Opus,
            model_id: "claude-opus-4-6".into(),
            input_tokens: 10,
            output_tokens,
            cache_creation_tokens: 100,
            cache_read_tokens: 500,
            cached_input_tokens: 0,
            reasoning_output_tokens: 0,
            cache_creation_5m_tokens: 0,
            cache_creation_1h_tokens: 0,
            service_tier: None,
            speed: None,
            region: None,
            processing_mode: None,
            cost_usd: 0.05,
            project: "test".into(),
            source_file: "/test.jsonl".into(),
            is_subagent: false,
        }
    }

    #[derive(Debug)]
    struct ComponentRow {
        category: String,
        tokens: i64,
        service_tier: Option<String>,
        speed: Option<String>,
        region: Option<String>,
        processing_mode: Option<String>,
        source_detail: Option<String>,
    }

    #[test]
    fn test_batch_insert_basic() {
        let db = Database::open_in_memory().unwrap();
        let records = vec![make_record("r1", 10), make_record("r2", 20)];
        let count = db.insert_records(&records).unwrap();
        assert_eq!(count, 2);

        let total: i64 = db
            .conn()
            .query_row("SELECT COUNT(*) FROM token_usage", [], |row| row.get(0))
            .unwrap();
        assert_eq!(total, 2);

        let components: i64 = db
            .conn()
            .query_row("SELECT COUNT(*) FROM usage_billing_components", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(components, 8);
    }

    #[test]
    fn test_batch_insert_dedup_ignores_existing() {
        let db = Database::open_in_memory().unwrap();
        let records = vec![make_record("r1", 10)];
        assert_eq!(db.insert_records(&records).unwrap(), 1);
        assert_eq!(db.insert_records(&records).unwrap(), 0);
        let components: i64 = db
            .conn()
            .query_row("SELECT COUNT(*) FROM usage_billing_components", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(components, 4);
    }

    #[test]
    fn test_batch_insert_empty() {
        let db = Database::open_in_memory().unwrap();
        assert_eq!(db.insert_records(&[]).unwrap(), 0);
    }

    #[test]
    fn test_inserted_values_correct() {
        let db = Database::open_in_memory().unwrap();
        db.insert_records(&[make_record("r1", 42)]).unwrap();

        let (provider, model_id, output, cost): (String, String, i64, f64) = db
            .conn()
            .query_row(
                "SELECT provider, model_id, output_tokens, cost_usd FROM token_usage WHERE request_id = 'r1'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!(provider, "claude-code");
        assert_eq!(model_id, "claude-opus-4-6");
        assert_eq!(output, 42);
        assert!((cost - 0.05).abs() < 0.001);
    }

    #[test]
    fn test_inserted_billing_components_match_claude_display_record() {
        let db = Database::open_in_memory().unwrap();
        db.insert_records(&[make_record("r1", 42)]).unwrap();

        let rows: Vec<(String, i64)> = db
            .conn()
            .prepare(
                "SELECT token_category, tokens
                 FROM usage_billing_components
                 WHERE provider = 'claude-code' AND request_id = 'r1'
                 ORDER BY component_ordinal",
            )
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(
            rows,
            vec![
                ("input".into(), 10),
                ("output".into(), 42),
                ("cache_read".into(), 500),
                ("cache_creation".into(), 100),
            ]
        );
    }

    #[test]
    fn test_inserted_billing_components_match_codex_non_overlapping_billing() {
        let db = Database::open_in_memory().unwrap();
        let mut record = make_record("codex", 20);
        record.provider = crate::domain::provider::ProviderId::Codex;
        record.model = ModelFamily::Unknown;
        record.model_id = "gpt-5.5".into();
        record.input_tokens = 100;
        record.output_tokens = 20;
        record.cache_creation_tokens = 0;
        record.cache_read_tokens = 0;
        record.cached_input_tokens = 40;
        record.reasoning_output_tokens = 7;
        record.processing_mode = Some("batch".into());
        db.insert_records(&[record]).unwrap();

        let rows: Vec<(String, i64, Option<String>)> = db
            .conn()
            .prepare(
                "SELECT token_category, tokens, processing_mode
                 FROM usage_billing_components
                 WHERE provider = 'codex' AND request_id = 'codex'
                 ORDER BY component_ordinal",
            )
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(
            rows,
            vec![
                ("input".into(), 60, Some("batch".into())),
                ("output".into(), 20, Some("batch".into())),
                ("cached_input".into(), 40, Some("batch".into())),
            ]
        );
    }

    #[test]
    fn test_inserted_claude_billing_components_preserve_cache_ttl_and_real_region_modifiers() {
        let db = Database::open_in_memory().unwrap();
        let mut record = make_record("r1", 42);
        record.cache_creation_tokens = 150;
        record.cache_creation_5m_tokens = 100;
        record.cache_creation_1h_tokens = 50;
        record.service_tier = Some("standard".into());
        record.speed = Some("fast".into());
        record.region = Some("us".into());
        db.insert_records(&[record]).unwrap();

        let rows: Vec<ComponentRow> = db
            .conn()
            .prepare(
                "SELECT token_category, tokens, service_tier, speed, region, processing_mode, source_detail
                 FROM usage_billing_components
                 WHERE provider = 'claude-code' AND request_id = 'r1'
                 ORDER BY component_ordinal",
            )
            .unwrap()
            .query_map([], |row| {
                Ok(ComponentRow {
                    category: row.get(0)?,
                    tokens: row.get(1)?,
                    service_tier: row.get(2)?,
                    speed: row.get(3)?,
                    region: row.get(4)?,
                    processing_mode: row.get(5)?,
                    source_detail: row.get(6)?,
                })
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();

        assert_eq!(rows.len(), 5);
        assert!(rows.iter().all(|row| {
            row.service_tier.is_none()
                && row.speed.is_none()
                && row.region.as_deref() == Some("us")
                && row.processing_mode.is_none()
        }));
        assert!(rows.iter().any(|row| {
            row.category == "cache_creation"
                && row.tokens == 100
                && row.source_detail.as_deref() == Some("ephemeral_5m")
        }));
        assert!(rows.iter().any(|row| {
            row.category == "cache_creation"
                && row.tokens == 50
                && row.source_detail.as_deref() == Some("ephemeral_1h")
        }));
    }

    #[test]
    fn test_inserted_claude_standard_modifiers_use_default_pricing_dimensions() {
        let db = Database::open_in_memory().unwrap();
        let mut record = make_record("r1", 0);
        record.model = ModelFamily::Haiku;
        record.model_id = "claude-haiku-4-5-20251001".into();
        record.input_tokens = 0;
        record.output_tokens = 0;
        record.cache_creation_tokens = 0;
        record.cache_read_tokens = 1_000_000;
        record.service_tier = Some("standard".into());
        record.speed = Some("standard".into());
        record.region = Some("not_available".into());
        db.insert_records(&[record]).unwrap();

        let row: ComponentRow = db
            .conn()
            .query_row(
                "SELECT token_category, tokens, service_tier, speed, region, processing_mode, source_detail
                 FROM usage_billing_components
                 WHERE provider = 'claude-code' AND request_id = 'r1'",
                [],
                |row| {
                    Ok(ComponentRow {
                        category: row.get(0)?,
                        tokens: row.get(1)?,
                        service_tier: row.get(2)?,
                        speed: row.get(3)?,
                        region: row.get(4)?,
                        processing_mode: row.get(5)?,
                        source_detail: row.get(6)?,
                    })
                },
            )
            .unwrap();

        assert_eq!(row.category, "cache_read");
        assert_eq!(row.tokens, 1_000_000);
        assert!(row.service_tier.is_none());
        assert!(row.speed.is_none());
        assert!(row.region.is_none());
        assert!(row.processing_mode.is_none());
        assert!(row.source_detail.is_none());
    }

    #[test]
    fn test_insert_canonicalizes_utc_timestamp_storage() {
        let db = Database::open_in_memory().unwrap();
        for (request_id, source_timestamp, expected_stored) in [
            ("z", "2026-04-07T10:00:00Z", "2026-04-07T10:00:00+00:00"),
            (
                "utc-offset",
                "2026-04-07T10:00:00+00:00",
                "2026-04-07T10:00:00+00:00",
            ),
            (
                "local-offset",
                "2026-04-07T03:00:00-07:00",
                "2026-04-07T10:00:00+00:00",
            ),
        ] {
            let mut record = make_record(request_id, 42);
            record.timestamp = source_timestamp
                .parse::<DateTime<chrono::FixedOffset>>()
                .unwrap()
                .with_timezone(&Utc);
            db.insert_records(&[record]).unwrap();

            let stored: String = db
                .conn()
                .query_row(
                    "SELECT timestamp FROM token_usage WHERE request_id = ?1",
                    [request_id],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(stored, expected_stored);
        }
    }

    #[test]
    fn test_same_request_id_from_different_providers_do_not_collide() {
        let db = Database::open_in_memory().unwrap();
        let claude = make_record("shared-request", 42);
        let mut codex = make_record("shared-request", 84);
        codex.provider = crate::domain::provider::ProviderId::Codex;
        codex.model = ModelFamily::Unknown;
        codex.model_id = "gpt-5.1-codex".into();

        assert_eq!(db.insert_records(&[claude, codex]).unwrap(), 2);

        let count: i64 = db
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM token_usage WHERE request_id = 'shared-request'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 2);
    }

    #[test]
    fn test_insert_allows_i64_max_token_value() {
        let db = Database::open_in_memory().unwrap();
        let mut record = make_record("max", 0);
        record.input_tokens = i64::MAX as u64;
        record.cache_creation_tokens = 0;
        record.cache_read_tokens = 0;
        assert_eq!(db.insert_records(&[record]).unwrap(), 1);

        let stored: i64 = db
            .conn()
            .query_row(
                "SELECT input_tokens FROM token_usage WHERE request_id = 'max'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored, i64::MAX);
    }

    #[test]
    fn test_insert_rejects_token_values_above_i64_max() {
        let db = Database::open_in_memory().unwrap();
        let mut record = make_record("overflow", 0);
        record.input_tokens = i64::MAX as u64 + 1;

        let err = db.insert_records(&[record]).unwrap_err().to_string();
        assert!(err.contains("input_tokens"));
        assert!(err.contains("exceeds SQLite INTEGER range"));

        let count: i64 = db
            .conn()
            .query_row("SELECT COUNT(*) FROM token_usage", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 0);
    }

    #[test]
    fn test_insert_rejects_empty_required_identity_fields_except_typed_provider() {
        let db = Database::open_in_memory().unwrap();
        let mut record = make_record("bad", 10);
        record.request_id.clear();

        let err = db.insert_records(&[record]).unwrap_err().to_string();
        assert!(err.contains("request_id must not be empty"));

        let count: i64 = db
            .conn()
            .query_row("SELECT COUNT(*) FROM token_usage", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 0);
    }
}

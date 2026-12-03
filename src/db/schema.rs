//! Schema creation and upgrades. The version changes in the same transaction as the data.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension};

use crate::db::table_exists;
use crate::domain::pricing::billable_usage_components;
use crate::domain::provider::ProviderId;
use crate::domain::timestamp::parse_canonical_utc_rfc3339;
use crate::domain::usage::{ModelFamily, TokenRecord};

pub const SCHEMA_VERSION: i64 = 16;

struct MigrationPlan {
    reset_usage_cache: bool,
    migrate_provider_ids: bool,
    migrate_pricing_dimensions: bool,
    backfill_billing_components: bool,
    message: Option<String>,
}

impl MigrationPlan {
    fn from_version(version: Option<i64>) -> Option<Self> {
        match version {
            Some(version) if version >= SCHEMA_VERSION => None,
            Some(version) if version >= 11 => Some(Self {
                reset_usage_cache: false,
                migrate_provider_ids: false,
                migrate_pricing_dimensions: false,
                backfill_billing_components: false,
                message: Some(format!(
                    "tkstat database schema {version} is older than {SCHEMA_VERSION}; normalizing default Claude pricing modifier dimensions."
                )),
            }),
            Some(version) if version >= 10 => Some(Self {
                reset_usage_cache: false,
                migrate_provider_ids: false,
                migrate_pricing_dimensions: false,
                backfill_billing_components: false,
                message: Some(format!(
                    "tkstat database schema {version} is older than {SCHEMA_VERSION}; adding pricing source metadata."
                )),
            }),
            Some(version) if version >= 9 => Some(Self {
                reset_usage_cache: false,
                migrate_provider_ids: true,
                migrate_pricing_dimensions: true,
                backfill_billing_components: false,
                message: Some(format!(
                    "tkstat database schema {version} is older than {SCHEMA_VERSION}; adding pricing modifier dimensions and source metadata."
                )),
            }),
            Some(version) if version >= 8 => Some(Self {
                reset_usage_cache: false,
                migrate_provider_ids: true,
                migrate_pricing_dimensions: true,
                backfill_billing_components: true,
                message: Some(format!(
                    "tkstat database schema {version} is older than {SCHEMA_VERSION}; adding normalized billing components and pricing modifier dimensions for existing usage rows."
                )),
            }),
            Some(version) => Some(Self {
                reset_usage_cache: true,
                migrate_provider_ids: true,
                migrate_pricing_dimensions: true,
                backfill_billing_components: true,
                message: Some(format!(
                    "tkstat database schema {version} is older than {SCHEMA_VERSION}; rebuilding usage cache. Run `tkstat --force-update` if you need to force a clean reingest, and run `tkstat --pricing-seed` or `tkstat --pricing-refresh` if pricing is missing."
                )),
            }),
            None => Some(Self {
                reset_usage_cache: false,
                migrate_provider_ids: false,
                migrate_pricing_dimensions: false,
                backfill_billing_components: false,
                message: None,
            }),
        }
    }

    fn execute(self, conn: &Connection) -> Result<()> {
        if let Some(message) = self.message {
            eprintln!("{message}");
        }
        if self.reset_usage_cache {
            conn.execute_batch(
                "DROP TABLE IF EXISTS usage_billing_components;
                 DROP TABLE IF EXISTS token_usage;
                 DROP TABLE IF EXISTS file_state;",
            )?;
        }
        if self.migrate_provider_ids {
            migrate_provider_ids(conn)?;
        }
        if self.migrate_pricing_dimensions {
            migrate_pricing_dimensions(conn)?;
        }
        create_tables(conn)?;
        add_parser_checkpoint(conn)?;
        if self.backfill_billing_components {
            backfill_usage_billing_components(conn)?;
        }
        normalize_default_claude_billing_component_dimensions(conn)?;
        crate::db::cost::reprice_all_usage(conn)?;
        set_version(conn, SCHEMA_VERSION)
    }
}

pub fn run_migrations(conn: &Connection) -> Result<()> {
    migrate(conn, false)
}

pub(crate) fn read_version(conn: &Connection) -> Result<Option<i64>> {
    if !table_exists(conn, "schema_version")? {
        return Ok(None);
    }
    Ok(conn
        .query_row("SELECT version FROM schema_version LIMIT 1", [], |row| {
            row.get(0)
        })
        .optional()?)
}

fn supported_version(conn: &Connection) -> Result<Option<i64>> {
    let current = read_version(conn)?;
    if let Some(version) = current
        && version > SCHEMA_VERSION
    {
        anyhow::bail!(
            "database schema {version} is newer than supported version {SCHEMA_VERSION}; upgrade tkstat"
        );
    }
    Ok(current)
}

pub(crate) fn migrate(conn: &Connection, seed_new: bool) -> Result<()> {
    // Switching journal mode can modify the file. Reject a newer schema first.
    supported_version(conn)?;
    conn.execute_batch(
        "PRAGMA foreign_keys=ON;
         PRAGMA journal_mode=WAL;
         PRAGMA synchronous=NORMAL;",
    )?;

    let tx = conn.unchecked_transaction()?;

    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_version (
            version INTEGER NOT NULL
        )",
    )?;

    let current = supported_version(&tx)?;
    if current == Some(15) {
        add_parser_checkpoint(&tx)?;
        set_version(&tx, SCHEMA_VERSION)?;
    } else if let Some(plan) = MigrationPlan::from_version(current) {
        plan.execute(&tx)?;
        if current.is_none() && seed_new {
            crate::db::pricing::seed_new_database(&tx)?;
        }
    }

    tx.commit()?;
    Ok(())
}

fn add_parser_checkpoint(conn: &Connection) -> Result<()> {
    if !conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('file_state') WHERE name='parser_context')",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        conn.execute_batch("ALTER TABLE file_state ADD COLUMN parser_context TEXT")?;
    }
    Ok(())
}

fn migrate_provider_ids(conn: &Connection) -> Result<()> {
    if !table_exists(conn, "pricing_intervals")? {
        return Ok(());
    }
    conn.execute_batch(
        "UPDATE OR IGNORE pricing_intervals
            SET provider = 'claude-code'
          WHERE provider = 'claude';
         DELETE FROM pricing_intervals
          WHERE provider = 'claude';",
    )?;
    Ok(())
}

fn migrate_pricing_dimensions(conn: &Connection) -> Result<()> {
    if !table_exists(conn, "pricing_intervals")? || pricing_intervals_has_dimensions(conn)? {
        return Ok(());
    }

    conn.execute_batch(
        "DROP INDEX IF EXISTS idx_pricing_lookup;
         DROP INDEX IF EXISTS idx_pricing_model;
         ALTER TABLE pricing_intervals RENAME TO pricing_intervals_old;

         CREATE TABLE pricing_intervals (
            id                  INTEGER PRIMARY KEY AUTOINCREMENT,
            provider            TEXT NOT NULL CHECK(provider IN ('claude-code', 'codex')),
            model_id            TEXT NOT NULL CHECK(model_id <> ''),
            token_category      TEXT NOT NULL CHECK(token_category <> ''),
            service_tier        TEXT,
            speed               TEXT,
            region              TEXT,
            processing_mode     TEXT,
            source_detail       TEXT,
            currency            TEXT NOT NULL DEFAULT 'USD' CHECK(currency <> ''),
            rate_per_1m_tokens  REAL NOT NULL CHECK(rate_per_1m_tokens >= 0),
            effective_from      TEXT NOT NULL CHECK(effective_from <> ''),
            effective_to        TEXT,
            source              TEXT NOT NULL CHECK(source <> ''),
            CHECK(effective_to IS NULL OR effective_to > effective_from)
         );

         INSERT INTO pricing_intervals
            (provider, model_id, token_category, service_tier, speed, region, processing_mode,
             source_detail, currency, rate_per_1m_tokens, effective_from, effective_to, source)
         SELECT provider, model_id, token_category, NULL, NULL, NULL, NULL, NULL,
                currency, rate_per_1m_tokens, effective_from, effective_to, source
         FROM pricing_intervals_old;

         DROP TABLE pricing_intervals_old;",
    )?;
    create_pricing_indexes(conn)?;
    Ok(())
}

fn pricing_intervals_has_dimensions(conn: &Connection) -> Result<bool> {
    let columns: Vec<String> = conn
        .prepare("PRAGMA table_info(pricing_intervals)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok([
        "service_tier",
        "speed",
        "region",
        "processing_mode",
        "source_detail",
    ]
    .iter()
    .all(|column| columns.iter().any(|existing| existing == column)))
}

fn create_tables(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS token_usage (
            id                  INTEGER PRIMARY KEY AUTOINCREMENT,
            provider            TEXT NOT NULL CHECK(provider IN ('claude-code', 'codex')),
            request_id          TEXT NOT NULL,
            session_id          TEXT NOT NULL,
            uuid                TEXT NOT NULL,
            timestamp           TEXT NOT NULL,
            model_family        TEXT NOT NULL,
            model_id            TEXT NOT NULL,
            input_tokens        INTEGER NOT NULL,
            output_tokens       INTEGER NOT NULL,
            cache_creation_tokens  INTEGER NOT NULL,
            cache_read_tokens   INTEGER NOT NULL,
            cached_input_tokens INTEGER NOT NULL DEFAULT 0,
            reasoning_output_tokens INTEGER NOT NULL DEFAULT 0,
            total_tokens        INTEGER GENERATED ALWAYS AS
                (input_tokens + output_tokens + cache_creation_tokens + cache_read_tokens) STORED,
            cost_usd            REAL NOT NULL,
            project             TEXT NOT NULL,
            source_file         TEXT NOT NULL,
            is_subagent         INTEGER NOT NULL DEFAULT 0,
            UNIQUE(provider, request_id)
        );

        CREATE INDEX IF NOT EXISTS idx_usage_provider ON token_usage(provider);
        CREATE INDEX IF NOT EXISTS idx_usage_timestamp ON token_usage(timestamp);
        CREATE INDEX IF NOT EXISTS idx_usage_date ON token_usage(date(timestamp));
        CREATE INDEX IF NOT EXISTS idx_usage_date_model ON token_usage(date(timestamp), model_family);
        CREATE INDEX IF NOT EXISTS idx_usage_provider_model_id ON token_usage(provider, model_id);
        CREATE INDEX IF NOT EXISTS idx_usage_date_provider_model ON token_usage(date(timestamp), provider, model_id);
        CREATE INDEX IF NOT EXISTS idx_usage_session ON token_usage(session_id);
        CREATE INDEX IF NOT EXISTS idx_usage_project ON token_usage(project);

        CREATE TABLE IF NOT EXISTS usage_billing_components (
            id                  INTEGER PRIMARY KEY AUTOINCREMENT,
            usage_id            INTEGER NOT NULL,
            provider            TEXT NOT NULL CHECK(provider IN ('claude-code', 'codex')),
            request_id          TEXT NOT NULL CHECK(request_id <> ''),
            model_id            TEXT NOT NULL CHECK(model_id <> ''),
            timestamp           TEXT NOT NULL CHECK(timestamp <> ''),
            token_category      TEXT NOT NULL CHECK(token_category <> ''),
            tokens              INTEGER NOT NULL CHECK(tokens > 0),
            service_tier        TEXT,
            speed               TEXT,
            region              TEXT,
            processing_mode     TEXT,
            source_detail       TEXT,
            component_ordinal   INTEGER NOT NULL,
            UNIQUE(provider, request_id, component_ordinal)
        );

        DROP INDEX IF EXISTS idx_billing_components_usage;
        CREATE INDEX IF NOT EXISTS idx_billing_components_lookup
            ON usage_billing_components(provider, model_id, token_category, timestamp);

        CREATE TABLE IF NOT EXISTS usage_costs (
            usage_id            INTEGER PRIMARY KEY,
            cost_usd            REAL,
            status              TEXT NOT NULL
                                CHECK(status IN ('priced', 'missing', 'ambiguous', 'integrity')),
            pricing_generation  INTEGER NOT NULL,
            detail              TEXT NOT NULL DEFAULT '',
            FOREIGN KEY(usage_id) REFERENCES token_usage(id) ON DELETE CASCADE
        );

        CREATE TABLE IF NOT EXISTS pricing_state (
            provider          TEXT PRIMARY KEY CHECK(provider IN ('claude-code', 'codex')),
            generation        INTEGER NOT NULL DEFAULT 0,
            dirty             INTEGER NOT NULL DEFAULT 0 CHECK(dirty IN (0, 1)),
            catalog_hash      TEXT,
            last_refreshed_at TEXT
        );

        INSERT OR IGNORE INTO pricing_state(provider) VALUES ('claude-code');
        INSERT OR IGNORE INTO pricing_state(provider) VALUES ('codex');

        CREATE TABLE IF NOT EXISTS integrity_state (
            id                       INTEGER PRIMARY KEY CHECK(id = 1),
            billing_components_dirty INTEGER NOT NULL DEFAULT 0 CHECK(billing_components_dirty IN (0, 1))
        );

        INSERT OR IGNORE INTO integrity_state(id) VALUES (1);

        CREATE TABLE IF NOT EXISTS file_state (
            id                INTEGER PRIMARY KEY AUTOINCREMENT,
            provider          TEXT NOT NULL CHECK(provider IN ('claude-code', 'codex')),
            path              TEXT NOT NULL,
            size_bytes        INTEGER NOT NULL,
            mtime_secs        INTEGER NOT NULL,
            last_byte_offset  INTEGER NOT NULL,
            last_ingested_at  TEXT NOT NULL,
            UNIQUE(provider, path)
        );

        CREATE TABLE IF NOT EXISTS pricing_intervals (
            id                  INTEGER PRIMARY KEY AUTOINCREMENT,
            provider            TEXT NOT NULL CHECK(provider IN ('claude-code', 'codex')),
            model_id            TEXT NOT NULL CHECK(model_id <> ''),
            token_category      TEXT NOT NULL CHECK(token_category <> ''),
            service_tier        TEXT,
            speed               TEXT,
            region              TEXT,
            processing_mode     TEXT,
            source_detail       TEXT,
            currency            TEXT NOT NULL DEFAULT 'USD' CHECK(currency <> ''),
            rate_per_1m_tokens  REAL NOT NULL CHECK(rate_per_1m_tokens >= 0),
            effective_from      TEXT NOT NULL CHECK(effective_from <> ''),
            effective_to        TEXT,
            source              TEXT NOT NULL CHECK(source <> ''),
            CHECK(effective_to IS NULL OR effective_to > effective_from)
        );

        CREATE TABLE IF NOT EXISTS pricing_sources (
            source              TEXT PRIMARY KEY CHECK(source <> ''),
            source_url          TEXT NOT NULL CHECK(source_url <> ''),
            source_retrieved_at TEXT NOT NULL CHECK(source_retrieved_at <> ''),
            catalog_version     TEXT NOT NULL CHECK(catalog_version <> ''),
            source_kind         TEXT NOT NULL CHECK(source_kind IN ('bundled', 'reviewed', 'manual')),
            notes               TEXT NOT NULL DEFAULT ''
        );

        CREATE TRIGGER IF NOT EXISTS trg_components_insert_dirty
        AFTER INSERT ON usage_billing_components
        BEGIN
            UPDATE integrity_state SET billing_components_dirty = 1 WHERE id = 1;
        END;

        CREATE TRIGGER IF NOT EXISTS trg_components_update_dirty
        AFTER UPDATE ON usage_billing_components
        BEGIN
            UPDATE integrity_state SET billing_components_dirty = 1 WHERE id = 1;
            DELETE FROM usage_costs WHERE usage_id IN (OLD.usage_id, NEW.usage_id);
        END;

        CREATE TRIGGER IF NOT EXISTS trg_components_delete_dirty
        AFTER DELETE ON usage_billing_components
        BEGIN
            UPDATE integrity_state SET billing_components_dirty = 1 WHERE id = 1;
            DELETE FROM usage_costs WHERE usage_id = OLD.usage_id;
        END;

        CREATE TRIGGER IF NOT EXISTS trg_usage_update_dirty
        AFTER UPDATE ON token_usage
        BEGIN
            UPDATE integrity_state SET billing_components_dirty = 1 WHERE id = 1;
            DELETE FROM usage_costs WHERE usage_id = OLD.id;
        END;

        CREATE TRIGGER IF NOT EXISTS trg_usage_delete_dirty
        AFTER DELETE ON token_usage
        BEGIN
            UPDATE integrity_state SET billing_components_dirty = 1 WHERE id = 1;
            DELETE FROM usage_costs WHERE usage_id = OLD.id;
        END;

        CREATE TRIGGER IF NOT EXISTS trg_prices_insert_dirty
        AFTER INSERT ON pricing_intervals
        BEGIN
            UPDATE pricing_state SET dirty = 1 WHERE provider = NEW.provider;
        END;

        CREATE TRIGGER IF NOT EXISTS trg_prices_update_dirty
        AFTER UPDATE ON pricing_intervals
        BEGIN
            UPDATE pricing_state SET dirty = 1 WHERE provider IN (OLD.provider, NEW.provider);
        END;

        CREATE TRIGGER IF NOT EXISTS trg_prices_delete_dirty
        AFTER DELETE ON pricing_intervals
        BEGIN
            UPDATE pricing_state SET dirty = 1 WHERE provider = OLD.provider;
        END;",
    )?;
    create_pricing_indexes(conn)?;
    Ok(())
}

fn create_pricing_indexes(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_pricing_unique_key
            ON pricing_intervals(
                provider,
                model_id,
                token_category,
                currency,
                COALESCE(service_tier, ''),
                COALESCE(speed, ''),
                COALESCE(region, ''),
                COALESCE(processing_mode, ''),
                COALESCE(source_detail, ''),
                effective_from
            );
        CREATE INDEX IF NOT EXISTS idx_pricing_lookup
            ON pricing_intervals(
                provider,
                model_id,
                token_category,
                currency,
                service_tier,
                speed,
                region,
                processing_mode,
                source_detail,
                effective_from,
                effective_to
            );
        CREATE INDEX IF NOT EXISTS idx_pricing_model
            ON pricing_intervals(provider, model_id);",
    )?;
    Ok(())
}

fn backfill_usage_billing_components(conn: &Connection) -> Result<()> {
    conn.execute("DELETE FROM usage_billing_components", [])?;
    let rows = {
        let mut stmt = conn.prepare(
            "SELECT id, provider, request_id, session_id, uuid, timestamp, model_family, model_id,
                    input_tokens, output_tokens, cache_creation_tokens, cache_read_tokens,
                    cached_input_tokens, reasoning_output_tokens, cost_usd, project, source_file, is_subagent
             FROM token_usage
             ORDER BY id ASC",
        )?;
        stmt.query_map([], row_to_token_record)?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };

    let mut insert = conn.prepare_cached(
        "INSERT INTO usage_billing_components
            (usage_id, provider, request_id, model_id, timestamp, token_category, tokens,
             service_tier, speed, region, processing_mode, source_detail, component_ordinal)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
    )?;
    for (usage_id, record) in rows {
        insert_billing_components(&mut insert, usage_id, &record)?;
    }
    Ok(())
}

fn normalize_default_claude_billing_component_dimensions(conn: &Connection) -> Result<()> {
    if !table_exists(conn, "usage_billing_components")? {
        return Ok(());
    }
    conn.execute_batch(
        "UPDATE usage_billing_components
            SET service_tier = NULL
          WHERE provider = 'claude-code'
            AND service_tier IS NOT NULL
            AND lower(trim(service_tier)) = 'standard';
         UPDATE usage_billing_components
            SET speed = NULL
          WHERE provider = 'claude-code'
            AND speed IS NOT NULL
            AND lower(trim(speed)) IN ('standard', 'fast');
         UPDATE usage_billing_components
            SET region = NULL
          WHERE provider = 'claude-code'
            AND region IS NOT NULL
            AND (
                trim(region) = ''
                OR lower(trim(region)) IN ('not_available', 'global')
            );",
    )?;
    Ok(())
}

pub(crate) fn insert_billing_components(
    stmt: &mut rusqlite::CachedStatement<'_>,
    usage_id: i64,
    record: &TokenRecord,
) -> Result<()> {
    for (idx, component) in billable_usage_components(record).into_iter().enumerate() {
        stmt.execute(rusqlite::params![
            usage_id,
            component.provider.as_str(),
            record.request_id,
            component.model_id,
            crate::domain::timestamp::format_utc_rfc3339(component.timestamp),
            component.token_category.as_str(),
            crate::db::u64_to_sql_i64("billing component tokens", component.tokens)?,
            component.dimensions.service_tier,
            component.dimensions.speed,
            component.dimensions.region,
            component.dimensions.processing_mode,
            component.dimensions.source_detail,
            idx as i64,
        ])?;
    }
    Ok(())
}

fn row_to_token_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<(i64, TokenRecord)> {
    let provider: String = row.get(1)?;
    let timestamp: String = row.get(5)?;
    let model_family: String = row.get(6)?;
    let provider = ProviderId::from_canonical(&provider).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            1,
            rusqlite::types::Type::Text,
            format!("unsupported provider id '{provider}'").into(),
        )
    })?;
    let timestamp = parse_canonical_utc_rfc3339(&timestamp).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Text, err.into())
    })?;
    Ok((
        row.get(0)?,
        TokenRecord {
            provider,
            request_id: row.get(2)?,
            session_id: row.get(3)?,
            uuid: row.get(4)?,
            timestamp,
            model: model_family.parse().unwrap_or(ModelFamily::Unknown),
            model_id: row.get(7)?,
            input_tokens: row.get::<_, i64>(8)?.max(0) as u64,
            output_tokens: row.get::<_, i64>(9)?.max(0) as u64,
            cache_creation_tokens: row.get::<_, i64>(10)?.max(0) as u64,
            cache_read_tokens: row.get::<_, i64>(11)?.max(0) as u64,
            cached_input_tokens: row.get::<_, i64>(12)?.max(0) as u64,
            reasoning_output_tokens: row.get::<_, i64>(13)?.max(0) as u64,
            cache_creation_5m_tokens: 0,
            cache_creation_1h_tokens: 0,
            service_tier: None,
            speed: None,
            region: None,
            processing_mode: None,
            cost_usd: row.get(14)?,
            project: row.get(15)?,
            source_file: row.get(16)?,
            is_subagent: row.get::<_, i64>(17)? != 0,
        },
    ))
}

fn set_version(conn: &Connection, version: i64) -> Result<()> {
    conn.execute("DELETE FROM schema_version", [])?;
    conn.execute(
        "INSERT INTO schema_version (version) VALUES (?1)",
        [version],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_migrations_idempotent() {
        let conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();
        run_migrations(&conn).unwrap();
    }

    #[test]
    fn test_schema_version_set() {
        let conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();
        let version: i64 = conn
            .query_row("SELECT version FROM schema_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
    }

    #[test]
    fn test_foreign_keys_are_enabled() {
        let conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();
        let enabled: i64 = conn
            .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
            .unwrap();
        assert_eq!(enabled, 1);
    }

    #[test]
    fn test_old_schema_version_rebuilds_usage_cache_and_adds_pricing() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE schema_version (version INTEGER NOT NULL);
             INSERT INTO schema_version (version) VALUES (1);
             CREATE TABLE token_usage (request_id TEXT PRIMARY KEY);
             INSERT INTO token_usage (request_id) VALUES ('legacy');",
        )
        .unwrap();

        run_migrations(&conn).unwrap();

        let version: i64 = conn
            .query_row("SELECT version FROM schema_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);

        let usage_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM token_usage", [], |row| row.get(0))
            .unwrap();
        assert_eq!(usage_count, 0);

        let pricing_exists: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'pricing_intervals'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(pricing_exists, 1);
    }

    #[test]
    fn test_schema_v8_backfills_billing_components_without_losing_display_totals() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE schema_version (version INTEGER NOT NULL);
             INSERT INTO schema_version (version) VALUES (8);
             CREATE TABLE token_usage (
                id                  INTEGER PRIMARY KEY AUTOINCREMENT,
                provider            TEXT NOT NULL CHECK(provider IN ('claude-code', 'codex')),
                request_id          TEXT NOT NULL,
                session_id          TEXT NOT NULL,
                uuid                TEXT NOT NULL,
                timestamp           TEXT NOT NULL,
                model_family        TEXT NOT NULL,
                model_id            TEXT NOT NULL,
                input_tokens        INTEGER NOT NULL,
                output_tokens       INTEGER NOT NULL,
                cache_creation_tokens  INTEGER NOT NULL,
                cache_read_tokens   INTEGER NOT NULL,
                cached_input_tokens INTEGER NOT NULL DEFAULT 0,
                reasoning_output_tokens INTEGER NOT NULL DEFAULT 0,
                total_tokens        INTEGER GENERATED ALWAYS AS
                    (input_tokens + output_tokens + cache_creation_tokens + cache_read_tokens) STORED,
                cost_usd            REAL NOT NULL,
                project             TEXT NOT NULL,
                source_file         TEXT NOT NULL,
                is_subagent         INTEGER NOT NULL DEFAULT 0,
                UNIQUE(provider, request_id)
             );
             CREATE TABLE file_state (
                id                INTEGER PRIMARY KEY AUTOINCREMENT,
                provider          TEXT NOT NULL CHECK(provider IN ('claude-code', 'codex')),
                path              TEXT NOT NULL,
                size_bytes        INTEGER NOT NULL,
                mtime_secs        INTEGER NOT NULL,
                last_byte_offset  INTEGER NOT NULL,
                last_ingested_at  TEXT NOT NULL,
                UNIQUE(provider, path)
             );
             INSERT INTO token_usage
                (provider, request_id, session_id, uuid, timestamp, model_family, model_id,
                 input_tokens, output_tokens, cache_creation_tokens, cache_read_tokens,
                 cached_input_tokens, reasoning_output_tokens, cost_usd, project, source_file, is_subagent)
             VALUES
                ('claude-code', 'claude-r', 's1', 'u1', '2026-04-07T10:00:00+00:00',
                 'opus', 'claude-opus-4-6', 10, 20, 30, 40, 0, 0, 0.0, 'project', '/claude.jsonl', 0),
                ('codex', 'codex-r', 's2', 'u2', '2026-05-24T00:40:04+00:00',
                 'unknown', 'gpt-5.5', 100, 20, 0, 0, 40, 7, 0.0, 'project', '/codex.jsonl', 0);",
        )
        .unwrap();

        run_migrations(&conn).unwrap();

        let version: i64 = conn
            .query_row("SELECT version FROM schema_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);

        let (usage_count, display_total): (i64, i64) = conn
            .query_row(
                "SELECT COUNT(*), SUM(total_tokens) FROM token_usage",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(usage_count, 2);
        assert_eq!(display_total, 220);

        let component_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM usage_billing_components", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(component_count, 7);

        let claude_components: Vec<(String, i64)> = conn
            .prepare(
                "SELECT token_category, tokens
                 FROM usage_billing_components
                 WHERE provider = 'claude-code' AND request_id = 'claude-r'
                 ORDER BY component_ordinal",
            )
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(
            claude_components,
            vec![
                ("input".into(), 10),
                ("output".into(), 20),
                ("cache_read".into(), 40),
                ("cache_creation".into(), 30),
            ]
        );

        let codex_components: Vec<(String, i64)> = conn
            .prepare(
                "SELECT token_category, tokens
                 FROM usage_billing_components
                 WHERE provider = 'codex' AND request_id = 'codex-r'
                 ORDER BY component_ordinal",
            )
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(
            codex_components,
            vec![
                ("input".into(), 60),
                ("output".into(), 20),
                ("cached_input".into(), 40),
            ]
        );
    }

    #[test]
    fn test_old_claude_pricing_provider_id_migrates_to_claude_code() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE schema_version (version INTEGER NOT NULL);
             INSERT INTO schema_version (version) VALUES (7);
             CREATE TABLE token_usage (request_id TEXT PRIMARY KEY);
             CREATE TABLE file_state (path TEXT PRIMARY KEY);
             CREATE TABLE pricing_intervals (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                provider TEXT NOT NULL,
                model_id TEXT NOT NULL,
                token_category TEXT NOT NULL,
                currency TEXT NOT NULL DEFAULT 'USD',
                rate_per_1m_tokens REAL NOT NULL,
                effective_from TEXT NOT NULL,
                effective_to TEXT,
                source TEXT NOT NULL,
                UNIQUE(provider, model_id, token_category, currency, effective_from)
             );
             INSERT INTO pricing_intervals
                (provider, model_id, token_category, currency, rate_per_1m_tokens, effective_from, effective_to, source)
             VALUES
                ('claude', 'claude-opus-4-6', 'input', 'USD', 5.0, '2026-01-01T00:00:00Z', NULL, 'legacy'),
                ('claude-code', 'claude-opus-4-6', 'input', 'USD', 5.0, '2026-01-01T00:00:00Z', NULL, 'canonical'),
                ('codex', 'gpt-5.5', 'input', 'USD', 2.5, '2026-01-01T00:00:00Z', NULL, 'seed');",
        )
        .unwrap();

        run_migrations(&conn).unwrap();

        let old_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pricing_intervals WHERE provider = 'claude'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let canonical_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pricing_intervals WHERE provider = 'claude-code'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(old_count, 0);
        assert_eq!(canonical_count, 1);
    }

    #[test]
    fn test_schema_v9_adds_pricing_dimension_columns_without_losing_intervals() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE schema_version (version INTEGER NOT NULL);
             INSERT INTO schema_version (version) VALUES (9);
             CREATE TABLE pricing_intervals (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                provider TEXT NOT NULL CHECK(provider IN ('claude-code', 'codex')),
                model_id TEXT NOT NULL,
                token_category TEXT NOT NULL,
                currency TEXT NOT NULL DEFAULT 'USD',
                rate_per_1m_tokens REAL NOT NULL,
                effective_from TEXT NOT NULL,
                effective_to TEXT,
                source TEXT NOT NULL,
                UNIQUE(provider, model_id, token_category, currency, effective_from)
             );
             INSERT INTO pricing_intervals
                (provider, model_id, token_category, currency, rate_per_1m_tokens, effective_from, effective_to, source)
             VALUES
                ('codex', 'gpt-5.5', 'input', 'USD', 2.5, '2026-01-01T00:00:00+00:00', NULL, 'legacy-v9');",
        )
        .unwrap();

        run_migrations(&conn).unwrap();

        let version: i64 = conn
            .query_row("SELECT version FROM schema_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);

        let columns: Vec<String> = conn
            .prepare("PRAGMA table_info(pricing_intervals)")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        for column in [
            "service_tier",
            "speed",
            "region",
            "processing_mode",
            "source_detail",
        ] {
            assert!(columns.contains(&column.to_string()), "missing {column}");
        }

        let (count, rate, speed): (i64, f64, Option<String>) = conn
            .query_row(
                "SELECT COUNT(*), MAX(rate_per_1m_tokens), MAX(speed) FROM pricing_intervals",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(count, 1);
        assert_eq!(rate, 2.5);
        assert_eq!(speed, None);
    }

    #[test]
    fn test_migration_rolls_back_table_rebuild_and_provider_rewrite_on_failure() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE schema_version (version INTEGER NOT NULL);
             INSERT INTO schema_version (version) VALUES (7);
             CREATE TABLE token_usage (request_id TEXT PRIMARY KEY);
             INSERT INTO token_usage (request_id) VALUES ('legacy-usage');
             CREATE TABLE file_state (path TEXT PRIMARY KEY);
             INSERT INTO file_state (path) VALUES ('legacy.jsonl');
             CREATE TABLE pricing_intervals (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                provider TEXT NOT NULL,
                model_id TEXT NOT NULL,
                token_category TEXT NOT NULL,
                currency TEXT NOT NULL DEFAULT 'USD',
                rate_per_1m_tokens REAL NOT NULL,
                effective_from TEXT NOT NULL,
                effective_to TEXT,
                source TEXT NOT NULL,
                UNIQUE(provider, model_id, token_category, currency, effective_from)
             );
             INSERT INTO pricing_intervals
                (provider, model_id, token_category, currency, rate_per_1m_tokens, effective_from, effective_to, source)
             VALUES
                ('claude', 'claude-opus-4-6', 'input', 'USD', 5.0, '2026-01-01T00:00:00Z', NULL, 'legacy'),
                ('claude-code', 'claude-opus-4-6', 'input', 'USD', 5.0, '2026-01-01T00:00:00Z', NULL, 'canonical'),
                ('codex', 'gpt-5.5', 'input', 'USD', 2.5, '2026-01-01T00:00:00Z', NULL, 'seed');
             CREATE TRIGGER fail_schema_version_insert
             BEFORE INSERT ON schema_version
             BEGIN
                SELECT RAISE(FAIL, 'injected schema version failure');
             END;",
        )
        .unwrap();

        let err = run_migrations(&conn).unwrap_err().to_string();
        assert!(err.contains("injected schema version failure"));

        let version: i64 = conn
            .query_row("SELECT version FROM schema_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, 7);
        let legacy_usage: String = conn
            .query_row("SELECT request_id FROM token_usage", [], |row| row.get(0))
            .unwrap();
        assert_eq!(legacy_usage, "legacy-usage");
        let legacy_file: String = conn
            .query_row("SELECT path FROM file_state", [], |row| row.get(0))
            .unwrap();
        assert_eq!(legacy_file, "legacy.jsonl");

        let old_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pricing_intervals WHERE provider = 'claude'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let canonical_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pricing_intervals WHERE provider = 'claude-code'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(old_count, 1);
        assert_eq!(canonical_count, 1);
    }

    #[test]
    fn test_generated_column_works() {
        let conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();
        conn.execute(
            "INSERT INTO token_usage (provider, request_id, session_id, uuid, timestamp, model_family, model_id, input_tokens, output_tokens, cache_creation_tokens, cache_read_tokens, cached_input_tokens, reasoning_output_tokens, cost_usd, project, source_file, is_subagent)
             VALUES ('claude-code', 'r1', 's1', 'u1', '2026-04-07T10:00:00Z', 'opus', 'claude-opus-4-6', 100, 200, 300, 400, 0, 0, 1.5, 'test', '/test.jsonl', 0)",
            [],
        ).unwrap();

        let total: i64 = conn
            .query_row(
                "SELECT total_tokens FROM token_usage WHERE request_id = 'r1'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(total, 1000);
    }

    #[test]
    fn test_provider_and_exact_model_schema_present_and_indexed() {
        let conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();

        let columns: Vec<String> = conn
            .prepare("PRAGMA table_info(token_usage)")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert!(columns.contains(&"provider".to_string()));
        assert!(columns.contains(&"model_id".to_string()));
        assert!(columns.contains(&"cached_input_tokens".to_string()));
        assert!(columns.contains(&"reasoning_output_tokens".to_string()));

        let indexes: Vec<String> = conn
            .prepare("PRAGMA index_list(token_usage)")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert!(indexes.contains(&"idx_usage_provider".to_string()));
        assert!(indexes.contains(&"idx_usage_provider_model_id".to_string()));
        assert!(indexes.contains(&"idx_usage_date_provider_model".to_string()));
    }

    #[test]
    fn test_file_state_schema_is_provider_aware() {
        let conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();

        let columns: Vec<String> = conn
            .prepare("PRAGMA table_info(file_state)")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert!(columns.contains(&"provider".to_string()));
        assert!(columns.contains(&"path".to_string()));

        conn.execute(
            "INSERT INTO file_state (provider, path, size_bytes, mtime_secs, last_byte_offset, last_ingested_at)
             VALUES ('claude-code', '/same.jsonl', 1, 1, 1, datetime('now')),
                    ('codex', '/same.jsonl', 2, 2, 2, datetime('now'))",
            [],
        )
        .unwrap();
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM file_state", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 2);
    }

    #[test]
    fn test_pricing_intervals_schema_present_and_indexed() {
        let conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();

        let columns: Vec<String> = conn
            .prepare("PRAGMA table_info(pricing_intervals)")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        for column in [
            "provider",
            "model_id",
            "token_category",
            "service_tier",
            "speed",
            "region",
            "processing_mode",
            "source_detail",
            "currency",
            "rate_per_1m_tokens",
            "effective_from",
            "effective_to",
            "source",
        ] {
            assert!(columns.contains(&column.to_string()), "missing {column}");
        }

        let indexes: Vec<String> = conn
            .prepare("PRAGMA index_list(pricing_intervals)")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert!(indexes.contains(&"idx_pricing_unique_key".to_string()));
        assert!(indexes.contains(&"idx_pricing_lookup".to_string()));
        assert!(indexes.contains(&"idx_pricing_model".to_string()));
    }

    #[test]
    fn test_pricing_sources_schema_present() {
        let conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();

        let columns: Vec<String> = conn
            .prepare("PRAGMA table_info(pricing_sources)")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        for column in [
            "source",
            "source_url",
            "source_retrieved_at",
            "catalog_version",
            "source_kind",
            "notes",
        ] {
            assert!(columns.contains(&column.to_string()), "missing {column}");
        }
    }

    #[test]
    fn test_usage_billing_components_schema_present_and_indexed() {
        let conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();

        let columns: Vec<String> = conn
            .prepare("PRAGMA table_info(usage_billing_components)")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        for column in [
            "usage_id",
            "provider",
            "request_id",
            "model_id",
            "timestamp",
            "token_category",
            "tokens",
            "service_tier",
            "speed",
            "region",
            "processing_mode",
            "source_detail",
            "component_ordinal",
        ] {
            assert!(columns.contains(&column.to_string()), "missing {column}");
        }

        let indexes: Vec<String> = conn
            .prepare("PRAGMA index_list(usage_billing_components)")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert!(!indexes.contains(&"idx_billing_components_usage".to_string()));
        assert!(indexes.contains(&"idx_billing_components_lookup".to_string()));

        let cost_columns: Vec<String> = conn
            .prepare("PRAGMA table_info(usage_costs)")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        for column in [
            "usage_id",
            "cost_usd",
            "status",
            "pricing_generation",
            "detail",
        ] {
            assert!(
                cost_columns.contains(&column.to_string()),
                "missing {column}"
            );
        }
    }

    #[test]
    fn test_schema_v11_normalizes_default_claude_billing_component_modifiers() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE schema_version (version INTEGER NOT NULL);
             INSERT INTO schema_version (version) VALUES (11);

             CREATE TABLE usage_billing_components (
                id                  INTEGER PRIMARY KEY AUTOINCREMENT,
                usage_id            INTEGER NOT NULL,
                provider            TEXT NOT NULL CHECK(provider IN ('claude-code', 'codex')),
                request_id          TEXT NOT NULL CHECK(request_id <> ''),
                model_id            TEXT NOT NULL CHECK(model_id <> ''),
                timestamp           TEXT NOT NULL CHECK(timestamp <> ''),
                token_category      TEXT NOT NULL CHECK(token_category <> ''),
                tokens              INTEGER NOT NULL CHECK(tokens > 0),
                service_tier        TEXT,
                speed               TEXT,
                region              TEXT,
                processing_mode     TEXT,
                source_detail       TEXT,
                component_ordinal   INTEGER NOT NULL,
                UNIQUE(provider, request_id, component_ordinal)
             );

             INSERT INTO usage_billing_components
                (usage_id, provider, request_id, model_id, timestamp, token_category, tokens,
                 service_tier, speed, region, processing_mode, source_detail, component_ordinal)
             VALUES
                (1, 'claude-code', 'standard', 'claude-haiku-4-5-20251001',
                 '2026-04-07T10:00:00+00:00', 'cache_read', 100,
                 'standard', 'standard', NULL, NULL, NULL, 0),
                (2, 'claude-code', 'fast', 'claude-haiku-4-5-20251001',
                 '2026-04-07T10:00:00+00:00', 'cache_read', 100,
                 'standard', 'fast', NULL, NULL, NULL, 0),
                (3, 'claude-code', 'not-available-region', 'claude-haiku-4-5-20251001',
                 '2026-04-07T10:00:00+00:00', 'output', 100,
                 NULL, NULL, 'not_available', NULL, NULL, 0),
                (4, 'claude-code', 'global-region', 'claude-haiku-4-5-20251001',
                 '2026-04-07T10:00:00+00:00', 'cache_read', 100,
                 NULL, NULL, 'global', NULL, NULL, 0),
                (5, 'claude-code', 'us-region', 'claude-haiku-4-5-20251001',
                 '2026-04-07T10:00:00+00:00', 'cache_read', 100,
                 NULL, NULL, 'us', NULL, NULL, 0),
                (3, 'codex', 'codex-standard', 'gpt-5.4',
                 '2026-04-07T10:00:00+00:00', 'input', 100,
                 NULL, NULL, NULL, 'standard', NULL, 0);",
        )
        .unwrap();

        run_migrations(&conn).unwrap();

        let version: i64 = conn
            .query_row("SELECT version FROM schema_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);

        let standard: (Option<String>, Option<String>) = conn
            .query_row(
                "SELECT service_tier, speed
                 FROM usage_billing_components
                 WHERE request_id = 'standard'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(standard, (None, None));

        let fast: (Option<String>, Option<String>) = conn
            .query_row(
                "SELECT service_tier, speed
                 FROM usage_billing_components
                 WHERE request_id = 'fast'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(fast, (None, None));

        let placeholder_region_count: i64 = conn
            .query_row(
                "SELECT COUNT(*)
                 FROM usage_billing_components
                 WHERE request_id IN ('not-available-region', 'global-region')
                   AND region IS NULL",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(placeholder_region_count, 2);

        let us_region: Option<String> = conn
            .query_row(
                "SELECT region
                 FROM usage_billing_components
                 WHERE request_id = 'us-region'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(us_region.as_deref(), Some("us"));

        let codex_mode: Option<String> = conn
            .query_row(
                "SELECT processing_mode
                 FROM usage_billing_components
                 WHERE request_id = 'codex-standard'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(codex_mode.as_deref(), Some("standard"));
    }

    #[test]
    fn test_new_schema_rejects_unsupported_provider_ids() {
        let conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();

        let usage_err = conn
            .execute(
                "INSERT INTO token_usage
                    (provider, request_id, session_id, uuid, timestamp, model_family, model_id,
                     input_tokens, output_tokens, cache_creation_tokens, cache_read_tokens,
                     cached_input_tokens, reasoning_output_tokens, cost_usd, project, source_file, is_subagent)
                 VALUES ('bogus', 'r1', 's1', 'u1', '2026-04-07T10:00:00Z', 'unknown', 'm1',
                         1, 0, 0, 0, 0, 0, 0.0, 'project', '/usage.jsonl', 0)",
                [],
            )
            .unwrap_err()
            .to_string();
        assert!(usage_err.contains("CHECK"));

        let file_state_err = conn
            .execute(
                "INSERT INTO file_state
                    (provider, path, size_bytes, mtime_secs, last_byte_offset, last_ingested_at)
                 VALUES ('bogus', '/usage.jsonl', 1, 1, 1, '2026-04-07T10:00:00Z')",
                [],
            )
            .unwrap_err()
            .to_string();
        assert!(file_state_err.contains("CHECK"));

        let pricing_err = conn
            .execute(
                "INSERT INTO pricing_intervals
                    (provider, model_id, token_category, currency, rate_per_1m_tokens, effective_from, effective_to, source)
                 VALUES ('bogus', 'm1', 'input', 'USD', 1.0, '2026-01-01T00:00:00Z', NULL, 'test')",
                [],
            )
            .unwrap_err()
            .to_string();
        assert!(pricing_err.contains("CHECK"));

        let component_err = conn
            .execute(
                "INSERT INTO usage_billing_components
                    (usage_id, provider, request_id, model_id, timestamp, token_category, tokens, component_ordinal)
                 VALUES (1, 'bogus', 'r1', 'm1', '2026-04-07T10:00:00+00:00', 'input', 1, 0)",
                [],
            )
            .unwrap_err()
            .to_string();
        assert!(component_err.contains("CHECK"));
    }
}

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::Value;
use walkdir::WalkDir;

use crate::domain::provider::ProviderId;
use crate::domain::timestamp::format_utc_rfc3339;
use crate::domain::usage::{ModelFamily, TokenRecord};
use crate::ingest::ParsedFile;
use crate::ingest::jsonl;
use crate::ingest::walker::SourceFile;

pub const CODEX_PROVIDER: &str = crate::domain::provider::CODEX_PROVIDER;

#[derive(Debug, Deserialize)]
struct CodexEntry {
    timestamp: Option<DateTime<Utc>>,
    #[serde(rename = "type")]
    entry_type: String,
    payload: Value,
}

#[derive(Debug, Deserialize)]
struct CodexUsage {
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    cached_input_tokens: u64,
    #[serde(default)]
    output_tokens: u64,
    #[serde(default)]
    reasoning_output_tokens: u64,
}

#[derive(Debug, Default, Clone, serde::Serialize, Deserialize)]
pub struct CodexSessionState {
    session_id: Option<String>,
    cwd: Option<String>,
    model_id: Option<String>,
    processing_mode: Option<String>,
}

/// Walk a Codex home directory and find session JSONL files.
pub fn discover_session_files(codex_home: &Path) -> Result<Vec<SourceFile>> {
    let sessions_dir = codex_home.join("sessions");
    if !sessions_dir
        .try_exists()
        .with_context(|| format!("checking {}", sessions_dir.display()))?
    {
        return Ok(Vec::new());
    }
    anyhow::ensure!(
        sessions_dir.is_dir(),
        "expected a directory at {}",
        sessions_dir.display()
    );

    let mut files = Vec::new();
    for entry in WalkDir::new(&sessions_dir).follow_links(false) {
        let entry = entry?;
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "jsonl") {
            files.push(
                source_file(path)
                    .with_context(|| format!("reading metadata for {}", path.display()))?,
            );
        }
    }
    Ok(files)
}

fn source_file(path: &Path) -> Result<SourceFile> {
    let meta = std::fs::metadata(path)?;
    let mtime_secs = meta
        .modified()?
        .duration_since(SystemTime::UNIX_EPOCH)?
        .as_secs() as i64;

    Ok(SourceFile {
        path: path.to_path_buf(),
        project_name: "unknown".into(),
        is_subagent: false,
        size_bytes: meta.len(),
        mtime_secs,
    })
}

/// Replay the file to recover session context. Emit records whose lines start at or after `offset`.
/// This path also handles checkpoints saved before parser context was available.
pub fn parse_session_file(path: &Path, offset: u64, file_info: &SourceFile) -> Result<ParsedFile> {
    let mut file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut buf = Vec::new();
    file.read_to_end(&mut buf)?;
    Ok(parse_session_bytes_incremental(&buf, offset, file_info))
}

pub(super) fn resume_session_file(
    file_info: &SourceFile,
    offset: u64,
    state: CodexSessionState,
) -> Result<ParsedFile> {
    let mut file = File::open(&file_info.path)?;
    file.seek(SeekFrom::Start(offset))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    let end = jsonl::safe_prefix_len::<CodexEntry>(&bytes);
    let mut parsed = parse_session_lines(&bytes[..end], 0, file_info, state);
    parsed.safe_byte_offset += offset;
    Ok(parsed)
}

/// Parse raw Codex JSONL bytes into token records.
pub fn parse_session_bytes(bytes: &[u8], file_info: &SourceFile) -> Vec<TokenRecord> {
    parse_session_lines(bytes, 0, file_info, CodexSessionState::default()).records
}

/// Read complete records from the start of a buffer. Earlier lines supply session context.
/// Emit token counts only for lines that start at or after `first_record_offset`.
pub fn parse_session_bytes_incremental(
    bytes: &[u8],
    first_record_offset: u64,
    file_info: &SourceFile,
) -> ParsedFile {
    let safe_len = jsonl::safe_prefix_len::<CodexEntry>(bytes);
    parse_session_lines(
        &bytes[..safe_len],
        first_record_offset,
        file_info,
        CodexSessionState::default(),
    )
}

fn parse_session_lines(
    bytes: &[u8],
    first_record_offset: u64,
    file_info: &SourceFile,
    mut state: CodexSessionState,
) -> ParsedFile {
    let mut records_by_request: HashMap<String, TokenRecord> = HashMap::new();
    let mut line_start_offset = 0usize;
    let mut parse_errors = 0;

    for line in bytes.split(|&b| b == b'\n') {
        if line.is_empty() {
            line_start_offset += 1;
            continue;
        }
        let entry: CodexEntry = match serde_json::from_slice(line) {
            Ok(entry) => entry,
            Err(_) => {
                parse_errors += 1;
                line_start_offset += line.len() + 1;
                continue;
            }
        };

        match entry.entry_type.as_str() {
            "session_meta" => update_from_session_meta(&mut state, &entry.payload),
            "turn_context" => update_from_turn_context(&mut state, &entry.payload),
            "event_msg" => {
                if line_start_offset as u64 >= first_record_offset
                    && let Some(record) = token_count_record(&state, entry, file_info)
                {
                    records_by_request
                        .entry(record.request_id.clone())
                        .or_insert(record);
                }
            }
            _ => {}
        }
        line_start_offset += line.len() + 1;
    }

    ParsedFile {
        records: records_by_request.into_values().collect(),
        parser_context: Some(state),
        safe_byte_offset: bytes.len() as u64,
        parse_errors,
    }
}

fn update_from_session_meta(state: &mut CodexSessionState, payload: &Value) {
    if let Some(id) = payload.get("id").and_then(Value::as_str)
        && !id.is_empty()
    {
        state.session_id = Some(id.to_string());
    }
    if let Some(cwd) = payload.get("cwd").and_then(Value::as_str)
        && !cwd.is_empty()
    {
        state.cwd = Some(cwd.to_string());
    }
    if let Some(processing_mode) = string_at(payload, &["processing_mode"]) {
        state.processing_mode = Some(processing_mode);
    }
}

fn update_from_turn_context(state: &mut CodexSessionState, payload: &Value) {
    if let Some(model) = payload.get("model").and_then(Value::as_str)
        && !model.is_empty()
    {
        state.model_id = Some(model.to_string());
    }
    if let Some(cwd) = payload.get("cwd").and_then(Value::as_str)
        && !cwd.is_empty()
    {
        state.cwd = Some(cwd.to_string());
    }
    if let Some(processing_mode) = string_at(payload, &["processing_mode"]) {
        state.processing_mode = Some(processing_mode);
    }
}

fn token_count_record(
    state: &CodexSessionState,
    entry: CodexEntry,
    file_info: &SourceFile,
) -> Option<TokenRecord> {
    let payload_type = entry.payload.get("type").and_then(Value::as_str)?;
    if payload_type != "token_count" {
        return None;
    }

    let timestamp = entry.timestamp?;
    let model_id = state.model_id.clone()?;
    let usage_value = usage_value(&entry.payload)?;
    let usage = parse_usage(usage_value)?;
    let processing_mode = jsonl::first_nonempty_string([
        string_at(usage_value, &["processing_mode"]),
        string_at(&entry.payload, &["info", "processing_mode"]),
        string_at(&entry.payload, &["processing_mode"]),
        string_at(&entry.payload, &["response", "processing_mode"]),
        state.processing_mode.clone(),
    ])
    .unwrap_or_else(|| "standard".into());
    let session_id = state
        .session_id
        .clone()
        .or_else(|| session_id_from_path(&file_info.path))?;
    // Codex token-count events lack a request ID. This key must survive a replay of the file.
    let request_id = format!(
        "{}:{}:{}:{}:{}:{}:{}",
        session_id,
        format_utc_rfc3339(timestamp),
        usage.input_tokens,
        usage.cached_input_tokens,
        usage.output_tokens,
        usage.reasoning_output_tokens,
        processing_mode
    );
    let project = state
        .cwd
        .as_deref()
        .map(project_name_from_cwd)
        .unwrap_or_else(|| file_info.project_name.clone());

    Some(TokenRecord {
        provider: ProviderId::Codex,
        request_id: request_id.clone(),
        session_id,
        uuid: request_id,
        timestamp,
        model: ModelFamily::classify(&model_id),
        model_id,
        input_tokens: usage.input_tokens,
        output_tokens: usage.output_tokens,
        cache_creation_tokens: 0,
        cache_read_tokens: 0,
        cached_input_tokens: usage.cached_input_tokens,
        reasoning_output_tokens: usage.reasoning_output_tokens,
        cache_creation_5m_tokens: 0,
        cache_creation_1h_tokens: 0,
        service_tier: None,
        speed: None,
        region: None,
        processing_mode: Some(processing_mode),
        cost_usd: 0.0,
        project,
        source_file: file_info.path.to_string_lossy().to_string(),
        is_subagent: false,
    })
}

fn usage_value(payload: &Value) -> Option<&Value> {
    payload
        .get("info")
        .and_then(|info| info.get("last_token_usage"))
        .or_else(|| {
            payload
                .get("response")
                .and_then(|response| response.get("usage"))
        })
        .or_else(|| payload.get("usage"))
}

fn parse_usage(value: &Value) -> Option<CodexUsage> {
    let mut usage: CodexUsage = serde_json::from_value(value.clone()).ok()?;
    if usage.cached_input_tokens == 0 {
        usage.cached_input_tokens = value
            .get("input_token_details")
            .and_then(|details| details.get("cached_tokens"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
    }
    if usage.reasoning_output_tokens == 0 {
        usage.reasoning_output_tokens = value
            .get("output_token_details")
            .and_then(|details| details.get("reasoning_tokens"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
    }
    Some(usage)
}

fn string_at(value: &Value, path: &[&str]) -> Option<String> {
    let mut current = value;
    for segment in path {
        current = current.get(*segment)?;
    }
    current.as_str().and_then(|value| {
        let value = value.trim();
        (!value.is_empty()).then(|| value.to_string())
    })
}

fn session_id_from_path(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_string_lossy();
    if let Some(start) = stem.len().checked_sub(36)
        && let Some(suffix) = stem.get(start..)
        && suffix.bytes().filter(|&byte| byte == b'-').count() == 4
    {
        return Some(suffix.to_string());
    }
    Some(stem.to_string())
}

fn project_name_from_cwd(cwd: &str) -> String {
    PathBuf::from(cwd)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source_file() -> SourceFile {
        SourceFile {
            path: PathBuf::from(
                "/tmp/tkstat-fixtures/codex/sessions/2026/05/23/synthetic-codex-session.jsonl",
            ),
            project_name: "unknown".into(),
            is_subagent: false,
            size_bytes: 0,
            mtime_secs: 0,
        }
    }

    #[test]
    fn session_id_falls_back_to_the_full_unicode_stem() {
        let stem = format!("é{}", "a".repeat(35));
        let path = PathBuf::from(format!("{stem}.jsonl"));
        assert_eq!(session_id_from_path(&path).as_deref(), Some(stem.as_str()));
    }

    #[test]
    fn session_id_uses_the_rollout_filename_suffix() {
        let id = "00000000-0000-0000-0000-000000000001";
        let path = PathBuf::from(format!("rollout-2026-01-01-{id}.jsonl"));
        assert_eq!(session_id_from_path(&path).as_deref(), Some(id));
    }

    fn session_meta() -> &'static str {
        r#"{"timestamp":"2026-05-24T00:40:02.000Z","type":"session_meta","payload":{"id":"synthetic-codex-session","cwd":"/home/tester/work/tkstat","model_provider":"openai"}}"#
    }

    fn turn_context(model: &str) -> String {
        format!(
            r#"{{"timestamp":"2026-05-24T00:40:02.192Z","type":"turn_context","payload":{{"turn_id":"turn-1","cwd":"/home/tester/work/tkstat","model":"{model}"}}}}"#
        )
    }

    fn token_count(ts: &str, output: u64) -> String {
        format!(
            r#"{{"timestamp":"{ts}","type":"event_msg","payload":{{"type":"token_count","info":{{"total_token_usage":{{"input_tokens":13066,"cached_input_tokens":4480,"output_tokens":213,"reasoning_output_tokens":0,"total_tokens":13279}},"last_token_usage":{{"input_tokens":100,"cached_input_tokens":40,"output_tokens":{output},"reasoning_output_tokens":7,"total_tokens":120}},"model_context_window":258400}}}},"rate_limits":null}}"#
        )
    }

    fn response_usage_token_count(ts: &str, processing_mode: &str) -> String {
        format!(
            r#"{{"timestamp":"{ts}","type":"event_msg","payload":{{"type":"token_count","response":{{"processing_mode":"{processing_mode}","usage":{{"input_tokens":100,"input_token_details":{{"cached_tokens":40}},"output_tokens":20,"output_token_details":{{"reasoning_tokens":7}}}}}}}}}}"#
        )
    }

    #[test]
    fn test_parse_codex_token_count_preserves_openai_token_categories() {
        let lines = format!(
            "{}\n{}\n{}",
            session_meta(),
            turn_context("gpt-5.5"),
            token_count("2026-05-24T00:40:04.988Z", 20)
        );
        let records = parse_session_bytes(lines.as_bytes(), &source_file());
        assert_eq!(records.len(), 1);
        let record = &records[0];
        assert_eq!(record.provider, ProviderId::Codex);
        assert_eq!(record.session_id, "synthetic-codex-session");
        assert_eq!(record.model_id, "gpt-5.5");
        assert_eq!(record.project, "tkstat");
        assert_eq!(record.input_tokens, 100);
        assert_eq!(record.cached_input_tokens, 40);
        assert_eq!(record.output_tokens, 20);
        assert_eq!(record.reasoning_output_tokens, 7);
        assert_eq!(record.cache_read_tokens, 0);
        assert_eq!(record.cache_creation_tokens, 0);
        assert_eq!(record.processing_mode.as_deref(), Some("standard"));
    }

    #[test]
    fn test_parse_codex_response_usage_and_explicit_processing_mode() {
        let lines = format!(
            "{}\n{}\n{}",
            session_meta(),
            turn_context("gpt-5.5"),
            response_usage_token_count("2026-05-24T00:40:04.988Z", "batch")
        );
        let records = parse_session_bytes(lines.as_bytes(), &source_file());
        assert_eq!(records.len(), 1);
        let record = &records[0];
        assert_eq!(record.input_tokens, 100);
        assert_eq!(record.cached_input_tokens, 40);
        assert_eq!(record.output_tokens, 20);
        assert_eq!(record.reasoning_output_tokens, 7);
        assert_eq!(record.processing_mode.as_deref(), Some("batch"));
    }

    #[test]
    fn test_parse_codex_skips_token_count_without_model() {
        let lines = format!(
            "{}\n{}",
            session_meta(),
            token_count("2026-05-24T00:40:04.988Z", 20)
        );
        assert_eq!(
            parse_session_bytes(lines.as_bytes(), &source_file()).len(),
            0
        );
    }

    #[test]
    fn test_parse_codex_deduplicates_duplicate_source_events() {
        let event = token_count("2026-05-24T00:40:04.988Z", 20);
        let lines = format!(
            "{}\n{}\n{}\n{}",
            session_meta(),
            turn_context("gpt-5.5"),
            event,
            event
        );
        assert_eq!(
            parse_session_bytes(lines.as_bytes(), &source_file()).len(),
            1
        );
    }

    #[test]
    fn test_parse_codex_missing_optional_session_meta_uses_file_stem_session() {
        let lines = format!(
            "{}\n{}",
            turn_context("gpt-5.5"),
            token_count("2026-05-24T00:40:04.988Z", 20)
        );
        let records = parse_session_bytes(lines.as_bytes(), &source_file());
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].session_id, "synthetic-codex-session");
    }

    #[test]
    fn test_parse_codex_incremental_preserves_trailing_fragment() {
        let complete = format!("{}\n{}\n", session_meta(), turn_context("gpt-5.5"));
        let fragment = r#"{"timestamp":"2026-05-24T00:40:04.988Z","type":"event_msg","payload":{"#;
        let bytes = format!("{complete}{fragment}");
        let parsed = parse_session_bytes_incremental(bytes.as_bytes(), 0, &source_file());
        assert!(parsed.records.is_empty());
        assert_eq!(parsed.safe_byte_offset, complete.len() as u64);
    }

    #[test]
    fn test_parse_codex_incremental_accepts_valid_final_line_without_newline() {
        let bytes = format!(
            "{}\n{}\n{}",
            session_meta(),
            turn_context("gpt-5.5"),
            token_count("2026-05-24T00:40:04.988Z", 20)
        );
        let parsed = parse_session_bytes_incremental(bytes.as_bytes(), 0, &source_file());
        assert_eq!(parsed.records.len(), 1);
        assert_eq!(parsed.safe_byte_offset, bytes.len() as u64);
    }

    #[test]
    fn test_parse_codex_replays_context_before_emit_offset() {
        let context = format!("{}\n{}\n", session_meta(), turn_context("gpt-5.5"));
        let event = token_count("2026-05-24T00:40:04.988Z", 20);
        let bytes = format!("{context}{event}\n");
        let parsed =
            parse_session_bytes_incremental(bytes.as_bytes(), context.len() as u64, &source_file());
        assert_eq!(parsed.records.len(), 1);
        assert_eq!(parsed.records[0].model_id, "gpt-5.5");
        assert_eq!(parsed.safe_byte_offset, bytes.len() as u64);
    }
}

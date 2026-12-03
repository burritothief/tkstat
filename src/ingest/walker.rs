use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, Result};
use walkdir::WalkDir;

/// Metadata about a JSONL session log file.
#[derive(Debug, Clone)]
pub struct SourceFile {
    pub path: PathBuf,
    pub project_name: String,
    pub is_subagent: bool,
    pub size_bytes: u64,
    pub mtime_secs: i64,
}

/// Walk the Claude data directory and find all JSONL session files.
pub fn discover_jsonl_files(data_dir: &Path) -> Result<Vec<SourceFile>> {
    let mut files = Vec::new();

    for entry in WalkDir::new(data_dir).follow_links(false) {
        let entry = entry?;
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "jsonl") {
            files.push(
                parse_file_metadata(path)
                    .with_context(|| format!("reading metadata for {}", path.display()))?,
            );
        }
    }

    Ok(files)
}

/// Extract project name, session ID, and subagent status from a JSONL path.
///
/// Expected patterns:
///   ~/.claude/projects/{project-dir}/{uuid}.jsonl
///   ~/.claude/projects/{project-dir}/{uuid}/subagents/{agent-id}.jsonl
fn parse_file_metadata(path: &Path) -> Result<SourceFile> {
    let meta = std::fs::metadata(path)?;
    let size_bytes = meta.len();
    let mtime_secs = meta
        .modified()?
        .duration_since(SystemTime::UNIX_EPOCH)?
        .as_secs() as i64;

    let is_subagent = path.components().any(|c| c.as_os_str() == "subagents");
    let project_name = extract_project_name(path);

    Ok(SourceFile {
        path: path.to_path_buf(),
        project_name,
        is_subagent,
        size_bytes,
        mtime_secs,
    })
}

/// Derive a human-readable project name from the Claude projects directory name.
/// "-Users-alice-src-myapp" → "myapp"
/// "-Users-alice-src-my-project" → "my-project"
fn extract_project_name(path: &Path) -> String {
    let mut components = path.components();
    while let Some(component) = components.next() {
        if component.as_os_str() == "projects"
            && let Some(project_dir) = components.next()
        {
            let dir_name = project_dir.as_os_str().to_string_lossy();
            return project_name_from_dir(&dir_name);
        }
    }

    "unknown".to_string()
}

fn project_name_from_dir(dir_name: &str) -> String {
    let parts: Vec<&str> = dir_name.split('-').collect();

    if let Some(pos) = parts.iter().rposition(|&p| p == "src") {
        let slug_parts = &parts[pos + 1..];
        if !slug_parts.is_empty() {
            return slug_parts.join("-");
        }
    }

    if let Some(last) = parts.iter().rev().find(|p| !p.is_empty()) {
        return last.to_string();
    }

    dir_name.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_project_name_src_path() {
        let path = "/home/alice/.claude/projects/-Users-alice-src-myapp/abc.jsonl";
        assert_eq!(extract_project_name(Path::new(path)), "myapp");
    }

    #[test]
    fn test_extract_project_name_nested_src() {
        let path = "/home/alice/.claude/projects/-Users-alice-src-my-project/abc.jsonl";
        assert_eq!(extract_project_name(Path::new(path)), "my-project");
    }

    #[test]
    fn test_extract_project_name_no_src() {
        let path = "/home/alice/.claude/projects/-Users-alice-dotfiles/abc.jsonl";
        assert_eq!(extract_project_name(Path::new(path)), "dotfiles");
    }

    #[test]
    fn test_extract_project_name_no_projects() {
        let path = "/some/other/path/file.jsonl";
        assert_eq!(extract_project_name(Path::new(path)), "unknown");
    }

    #[test]
    fn test_extract_project_name_deep_path() {
        let path = "/home/alice/.claude/projects/-Users-alice-src-data-apps/abc.jsonl";
        assert_eq!(extract_project_name(Path::new(path)), "data-apps");
    }

    #[test]
    fn test_extract_project_name_uses_native_path_components() {
        let path = PathBuf::from("root")
            .join("projects")
            .join("-Users-alice-src-cross-platform")
            .join("abc.jsonl");
        assert_eq!(extract_project_name(&path), "cross-platform");
    }
}

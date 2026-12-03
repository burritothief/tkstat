use std::path::PathBuf;

use anyhow::Result;

/// Resolve the Claude projects directory. An explicit path must name a directory.
/// An environment override is authoritative even when its directory is missing.
/// Without an override, try the platform config directory, then the home directory.
pub fn resolve_claude_projects_dir(cli_override: Option<&str>) -> Result<Option<PathBuf>> {
    if let Some(dir) = cli_override {
        let projects_dir = PathBuf::from(dir);
        if projects_dir.is_dir() {
            return Ok(Some(projects_dir));
        }
        anyhow::bail!("specified data dir does not exist: {dir}");
    }

    if let Some(dir) = std::env::var_os("CLAUDE_CONFIG_DIR") {
        return Ok(Some(PathBuf::from(dir).join("projects")));
    }

    if let Some(config) = dirs::config_dir() {
        let projects_dir = config.join("claude").join("projects");
        if projects_dir.is_dir() {
            return Ok(Some(projects_dir));
        }
    }

    if let Some(home) = dirs::home_dir() {
        let projects_dir = home.join(".claude").join("projects");
        if projects_dir.is_dir() {
            return Ok(Some(projects_dir));
        }
    }

    Ok(None)
}

/// Earlier name for [`resolve_claude_projects_dir`].
pub use resolve_claude_projects_dir as resolve_data_dir;

/// Use the configured Codex home, or an existing `~/.codex` directory.
pub fn resolve_codex_home() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("CODEX_HOME") {
        return Some(PathBuf::from(dir));
    }

    dirs::home_dir()
        .map(|home| home.join(".codex"))
        .filter(|p| p.is_dir())
}

/// Resolve the database path from an argument, then `TKSTAT_DB`, then the platform local data directory.
pub fn resolve_db_path(cli_override: Option<&str>) -> PathBuf {
    if let Some(path) = cli_override {
        return PathBuf::from(path);
    }

    if let Some(path) = std::env::var_os("TKSTAT_DB") {
        return PathBuf::from(path);
    }

    dirs::data_local_dir()
        .unwrap_or_else(|| {
            dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".local")
                .join("share")
        })
        .join("tkstat")
        .join("tkstat.db")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_resolve_db_path_default() {
        let path = resolve_db_path(None);
        assert!(path.to_string_lossy().contains("tkstat"));
    }

    #[test]
    fn test_resolve_db_path_override() {
        assert_eq!(
            resolve_db_path(Some("/tmp/my.db")),
            PathBuf::from("/tmp/my.db")
        );
    }

    #[test]
    fn test_resolve_data_dir_missing_override_errors() {
        assert!(resolve_claude_projects_dir(Some("/definitely/not/tkstat")).is_err());
    }
}

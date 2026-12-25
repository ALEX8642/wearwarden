use serde::Deserialize;
use std::path::{Path, PathBuf};

/// Written by the installer into a folder only admins can change.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Config {
    /// The account allowed to talk to the service.
    pub user_sid: String,
    pub silent_updates: bool,
}

pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("ProgramData").unwrap_or_else(|| r"C:\ProgramData".into());
    PathBuf::from(base).join("WearWarden")
}

pub fn load(dir: &Path) -> Config {
    std::fs::read(dir.join("config.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silent_install_is_off_unless_chosen() {
        assert!(!Config::default().silent_updates);
        let c: Config = serde_json::from_str(r#"{"user_sid":"S-1-5-21-1"}"#).unwrap();
        assert!(!c.silent_updates);
    }
}

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Written by the installer into a folder only admins can change.
#[derive(Debug, Default, Serialize, Deserialize)]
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

/// `None` for a file that is there but cannot be understood.
pub fn load(dir: &Path) -> Option<Config> {
    match std::fs::read(dir.join("config.json")) {
        // A byte order mark is what Windows PowerShell writes before UTF-8.
        Ok(bytes) => serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes)).ok(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(Config::default()),
        Err(_) => None,
    }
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

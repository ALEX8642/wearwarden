//! The user's choices. Written only when one changes.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use wearwarden_core::rules::Sensitivity;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub download_list: bool,
    pub check_updates: bool,
    pub sensitivity: Sensitivity,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            download_list: true,
            check_updates: true,
            sensitivity: Sensitivity::Normal,
        }
    }
}

pub fn folder() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("WearWarden")
}

pub fn load() -> Settings {
    std::fs::read(folder().join("settings.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn save(settings: &Settings) {
    let _ = std::fs::create_dir_all(folder());
    if let Ok(json) = serde_json::to_vec_pretty(settings) {
        let _ = std::fs::write(folder().join("settings.json"), json);
    }
}

//! The user's choices. Written only when one changes.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use wearwarden_core::{diag::Code, recorder, rules::Sensitivity, sample::AppKey};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub download_list: bool,
    pub check_updates: bool,
    pub sensitivity: Sensitivity,
    /// The user's changes to the built-in excluded programs.
    pub excluded_add: Vec<AppKey>,
    pub excluded_remove: Vec<AppKey>,
    /// Unset until the user has been asked.
    pub auto_reports: Option<bool>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            download_list: true,
            check_updates: true,
            sensitivity: Sensitivity::Normal,
            excluded_add: Vec::new(),
            excluded_remove: Vec::new(),
            auto_reports: None,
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
    let written = std::fs::create_dir_all(folder()).and_then(|()| {
        let json = serde_json::to_vec_pretty(settings)?;
        std::fs::write(folder().join("settings.json"), json)
    });
    if let Err(e) = written {
        recorder::fault(Code::Settings, e.raw_os_error());
    }
}

impl Settings {
    pub fn exclusions(&self) -> wearwarden_core::protocol::Request {
        wearwarden_core::protocol::Request::SetExclusions {
            add: self.excluded_add.clone(),
            remove: self.excluded_remove.clone(),
        }
    }

    pub fn set_excluded(&mut self, app: &AppKey, excluded: bool) {
        self.excluded_add.retain(|a| a != app);
        self.excluded_remove.retain(|a| a != app);
        if excluded {
            self.excluded_add.push(app.clone());
        } else {
            self.excluded_remove.push(app.clone());
        }
    }
}

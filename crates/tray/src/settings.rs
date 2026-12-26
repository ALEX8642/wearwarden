//! The user's choices. Written only when one changes.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use wearwarden_core::{
    diag::Code, present::setup_said_offline, recorder, rules::Sensitivity, sample::AppKey,
};
use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};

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
    /// What the installer had left behind when it was last looked at.
    pub setup_seen: String,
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
            setup_seen: String::new(),
        }
    }
}

pub fn folder() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("WearWarden")
}

/// Whether the installer's "connect once a day" box was ticked, and when it was run.
fn setup_choice() -> Option<String> {
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain([0]).collect() };
    let mut text = [0u16; 64];
    let mut bytes = std::mem::size_of_val(&text) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            wide(r"SOFTWARE\WearWarden").as_ptr(),
            wide("Online").as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            text.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    let end = text.iter().position(|c| *c == 0)?;
    (status == 0).then(|| String::from_utf16_lossy(&text[..end]))
}

pub fn load() -> Settings {
    let mut settings: Settings = std::fs::read(folder().join("settings.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let choice = setup_choice();
    if setup_said_offline(choice.as_deref(), &settings.setup_seen) {
        settings.download_list = false;
        settings.check_updates = false;
        settings.setup_seen = choice.unwrap_or_default();
        save(&settings);
    }
    settings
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

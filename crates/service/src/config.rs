use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    ptr, slice,
};
use windows_sys::Win32::{
    System::Com::CoTaskMemFree,
    UI::Shell::{FOLDERID_ProgramData, SHGetKnownFolderPath},
};

/// Written by the installer into a folder only admins can change.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// The account allowed to talk to the service.
    pub user_sid: String,
    pub silent_updates: bool,
}

pub fn data_dir() -> PathBuf {
    // Asked of Windows, as the installer does. The environment variable can say something else.
    let mut path = ptr::null_mut();
    let base = unsafe {
        let found = SHGetKnownFolderPath(&FOLDERID_ProgramData, 0, ptr::null_mut(), &mut path) == 0;
        let base = found.then(|| {
            let length = (0..).take_while(|&n| *path.add(n) != 0).count();
            OsString::from_wide(slice::from_raw_parts(path, length))
        });
        CoTaskMemFree(path.cast());
        base
    };
    PathBuf::from(base.unwrap_or_else(|| r"C:\ProgramData".into())).join("WearWarden")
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
    fn the_data_folder_does_not_follow_the_environment() {
        let before = data_dir();
        std::env::set_var("ProgramData", r"C:\elsewhere");
        assert_eq!(data_dir(), before);
        assert!(before.parent().unwrap().is_dir());
    }

    #[test]
    fn silent_install_is_off_unless_chosen() {
        assert!(!Config::default().silent_updates);
        let c: Config = serde_json::from_str(r#"{"user_sid":"S-1-5-21-1"}"#).unwrap();
        assert!(!c.silent_updates);
    }
}

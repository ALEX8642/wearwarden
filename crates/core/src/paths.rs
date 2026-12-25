/// `\Device\HarddiskVolume4\x` to `C:\x`. `drives` maps device names to drive letters.
pub fn dos_path(path: &str, drives: &[(String, String)]) -> String {
    drives
        .iter()
        .find_map(|(device, drive)| {
            let rest = path.strip_prefix(device.as_str())?;
            rest.starts_with('\\').then(|| format!("{drive}{rest}"))
        })
        .unwrap_or_else(|| path.to_string())
}

/// The well-known folders `path` could be under, whichever user or drive it is.
pub fn known_folders(path: &str) -> Vec<(String, &'static str)> {
    let parts: Vec<&str> = path.split('\\').collect();
    let Some(drive) = parts.first().filter(|d| d.ends_with(':')) else {
        return Vec::new();
    };
    let mut known: Vec<(String, &'static str)> = [
        ("ProgramData", "%PROGRAMDATA%"),
        ("Program Files", "%PROGRAMFILES%"),
        ("Program Files (x86)", "%PROGRAMFILES(X86)%"),
        ("Windows", "%WINDIR%"),
    ]
    .into_iter()
    .map(|(folder, token)| (format!("{drive}\\{folder}"), token))
    .collect();
    if parts.len() > 2 && parts[1].eq_ignore_ascii_case("Users") {
        let home = format!("{drive}\\Users\\{}", parts[2]);
        known.push((format!("{home}\\AppData\\Local"), "%LOCALAPPDATA%"));
        known.push((format!("{home}\\AppData\\Roaming"), "%APPDATA%"));
        known.push((home, "%USERPROFILE%"));
    }
    known
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_paths_become_drive_paths() {
        let drives = vec![(r"\Device\HarddiskVolume4".to_string(), "C:".to_string())];
        assert_eq!(
            dos_path(r"\Device\HarddiskVolume4\a\b.log", &drives),
            r"C:\a\b.log"
        );
        assert_eq!(
            dos_path(r"\Device\HarddiskVolume41\a", &drives),
            r"\Device\HarddiskVolume41\a"
        );
    }
    #[test]
    fn user_folders_are_recognised_for_any_user() {
        let known = known_folders(r"C:\Users\someone\AppData\Local\Acme\x.db");
        assert_eq!(
            crate::scrub::scrub_path(
                r"C:\Users\someone\AppData\Local\Acme\x.db",
                &known,
                &["Acme".into()]
            ),
            r"%LOCALAPPDATA%\Acme\*.db"
        );
    }
    #[test]
    fn system_folders_are_recognised() {
        let p = r"C:\ProgramData\Acme\x.log";
        assert_eq!(
            crate::scrub::scrub_path(p, &known_folders(p), &["Acme".into()]),
            r"%PROGRAMDATA%\Acme\*.log"
        );
    }
}

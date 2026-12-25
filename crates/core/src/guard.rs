//! Checks that stand between the unprivileged user and the SYSTEM service.

/// `X:\...` only: no network shares, pipes or device paths.
pub fn is_local_file_path(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\'
}

/// Whether a folder's security descriptor (SDDL, owner and access list) lets only SYSTEM and
/// admins in, without inheriting anything from above.
pub fn folder_is_locked(sddl: &str) -> bool {
    let trusted = |who: &str| who == "SY" || who == "BA";
    let Some((owner, list)) = sddl.strip_prefix("O:").and_then(|s| s.split_once("D:")) else {
        return false;
    };
    let owner = owner.split("G:").next().unwrap_or_default();
    let mut parts = list.split('(');
    let protected = parts.next().is_some_and(|flags| flags.contains('P'));
    let aces: Vec<&str> = parts.collect();
    let only_trusted = aces.iter().all(|ace| {
        let fields: Vec<&str> = ace.trim_end_matches(')').split(';').collect();
        fields.len() >= 6 && (fields[0] == "D" || trusted(fields[5]))
    });
    trusted(owner) && protected && !aces.is_empty() && only_trusted
}

/// Replace the folders under another user's profile, keeping only the file name.
pub fn redact_other_users(path: &str, own_profile: Option<&str>) -> String {
    let parts: Vec<&str> = path.split('\\').collect();
    if parts.len() < 4 || !parts[1].eq_ignore_ascii_case("Users") {
        return path.to_string();
    }
    let home = parts[..3].join("\\");
    if own_profile.is_some_and(|mine| mine.eq_ignore_ascii_case(&home)) {
        return path.to_string();
    }
    format!("{}\\Users\\(another user)\\{}", parts[0], parts[parts.len() - 1])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_drive_paths_may_be_opened_for_an_update() {
        assert!(is_local_file_path(
            r"C:\Users\a\AppData\Local\Temp\wearwarden-setup.exe"
        ));
        for bad in [
            r"\\.\pipe\x",
            r"\\server\share\x.exe",
            r"\\?\C:\x.exe",
            "x.exe",
            r"C:x.exe",
            "",
        ] {
            assert!(!is_local_file_path(bad), "{bad}");
        }
    }
    #[test]
    fn a_folder_only_system_and_admins_control_is_accepted() {
        assert!(folder_is_locked("O:BAD:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"));
        assert!(folder_is_locked("O:SYD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"));
    }
    #[test]
    fn a_folder_others_can_touch_is_refused() {
        // owned by a user, inheriting, open to Users, no list at all
        assert!(!folder_is_locked(
            "O:S-1-5-21-1-2-3-1001D:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"
        ));
        assert!(!folder_is_locked("O:BAD:AI(A;OICIID;FA;;;SY)(A;OICIID;FA;;;BA)"));
        assert!(!folder_is_locked("O:BAD:P(A;OICI;FA;;;SY)(A;CI;LC;;;BU)"));
        assert!(!folder_is_locked("O:BA"));
    }
    #[test]
    fn other_users_paths_are_hidden() {
        let mine = Some(r"C:\Users\me");
        assert_eq!(
            redact_other_users(r"C:\Users\ME\a\x.db", mine),
            r"C:\Users\ME\a\x.db"
        );
        assert_eq!(
            redact_other_users(r"C:\Users\them\a\x.db", mine),
            r"C:\Users\(another user)\x.db"
        );
        assert_eq!(
            redact_other_users(r"C:\Users\them\x.db", None),
            r"C:\Users\(another user)\x.db"
        );
        assert_eq!(
            redact_other_users(r"C:\ProgramData\x.db", None),
            r"C:\ProgramData\x.db"
        );
    }
}

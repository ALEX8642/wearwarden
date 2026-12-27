//! `--prepare`, run by the installer: a data folder only SYSTEM and admins can touch, and the config.
use crate::{
    config::{self, Config},
    secure::check_folder,
    util::{from_wide, wide},
};
use std::{
    collections::hash_map::RandomState,
    hash::{BuildHasher, Hasher},
    io, mem,
    path::{Path, PathBuf},
    ptr, slice,
};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::{Authorization::*, LookupAccountNameW, SECURITY_ATTRIBUTES},
    Storage::FileSystem::{CreateDirectoryW, MoveFileExW},
    System::RemoteDesktop::*,
};

/// Owned by admins, nothing inherited, and only SYSTEM and admins let in.
const LOCKED: &str = "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)";

pub fn prepare(dir: &Path, silent_updates: bool) -> Result<(), String> {
    lock(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    // An upgrade keeps the user already chosen: it may run with nobody at the console.
    let kept = config::load(dir)
        .map(|c| c.user_sid)
        .filter(|sid| !sid.is_empty());
    let config = Config {
        user_sid: kept
            .or_else(signed_in_user)
            .ok_or("could not tell which user WearWarden is for")?,
        silent_updates,
    };
    let json = serde_json::to_vec_pretty(&config).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("config.json"), json).map_err(|e| e.to_string())
}

/// Leaves a folder at `dir` that no one else has ever had a say in. One that others could have
/// shaped, or a link, is moved aside, never followed or deleted.
fn lock(dir: &Path) -> io::Result<()> {
    if std::fs::symlink_metadata(dir).is_ok() {
        if check_folder(dir).is_ok() {
            return Ok(());
        }
        rename(dir, &beside(dir, "untrusted"))?;
    }
    // Made locked under a name nobody can guess, then renamed. The rename fails if someone takes
    // the real name first, so there is no moment at which another user can own it.
    let new = beside(dir, "new");
    create_locked(&new)?;
    rename(&new, dir).inspect_err(|_| drop(std::fs::remove_dir(&new)))
}

/// Keys that Windows' random numbers seed, so a name another user cannot predict.
fn beside(dir: &Path, what: &str) -> PathBuf {
    let random = || RandomState::new().build_hasher().finish();
    let mut name = dir.as_os_str().to_owned();
    name.push(format!(".{what}-{:016x}{:016x}", random(), random()));
    name.into()
}

/// Unlike `std::fs::rename`, never replaces what is already there.
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    match unsafe { MoveFileExW(wide(from).as_ptr(), wide(to).as_ptr(), 0) } {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

fn create_locked(dir: &Path) -> io::Result<()> {
    unsafe {
        let mut security: SECURITY_ATTRIBUTES = mem::zeroed();
        security.nLength = mem::size_of::<SECURITY_ATTRIBUTES>() as u32;
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wide(LOCKED).as_ptr(),
            SDDL_REVISION_1,
            &mut security.lpSecurityDescriptor,
            ptr::null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let made = CreateDirectoryW(wide(dir).as_ptr(), &security);
        let error = io::Error::last_os_error();
        LocalFree(security.lpSecurityDescriptor);
        if made == 0 {
            return Err(error);
        }
    }
    Ok(())
}

/// The account at the screen, or signed in some other way if nobody is there. Not simply the one
/// running this: that may be an admin who typed a password for them.
fn signed_in_user() -> Option<String> {
    let console = unsafe { WTSGetActiveConsoleSessionId() };
    session_user(console)
        .or_else(|| sessions(WTSActive).into_iter().find_map(session_user))
        .or_else(only_one_left_signed_in)
}

/// With several people signed in and none of them there, there is no telling whose this is.
fn only_one_left_signed_in() -> Option<String> {
    let mut users: Vec<String> = sessions(WTSDisconnected)
        .into_iter()
        .filter_map(session_user)
        .collect();
    users.sort();
    users.dedup();
    users.pop().filter(|_| users.is_empty())
}

/// Sessions in use, such as over Remote Desktop, or left signed in.
fn sessions(state: WTS_CONNECTSTATE_CLASS) -> Vec<u32> {
    unsafe {
        let (mut list, mut count) = (ptr::null_mut(), 0);
        if WTSEnumerateSessionsW(WTS_CURRENT_SERVER_HANDLE, 0, 1, &mut list, &mut count) == 0 {
            return Vec::new();
        }
        let used = slice::from_raw_parts(list, count as usize)
            .iter()
            .filter(|s| s.State == state)
            .map(|s| s.SessionId)
            .collect();
        WTSFreeMemory(list.cast());
        used
    }
}

fn session_user(session: u32) -> Option<String> {
    let text = |what| unsafe {
        let (mut value, mut bytes) = (ptr::null_mut(), 0);
        if WTSQuerySessionInformationW(WTS_CURRENT_SERVER_HANDLE, session, what, &mut value, &mut bytes) == 0
        {
            return None;
        }
        let out = from_wide(slice::from_raw_parts(value, bytes as usize / 2));
        WTSFreeMemory(value.cast());
        (!out.is_empty()).then_some(out)
    };
    let user = text(WTSUserName)?;
    sid_of(&match text(WTSDomainName) {
        Some(domain) => format!(r"{domain}\{user}"),
        None => user,
    })
}

fn sid_of(account: &str) -> Option<String> {
    let mut sid = [0u32; 17]; // the largest there is, 68 bytes
    let mut size = mem::size_of_val(&sid) as u32;
    let mut domain = [0u16; 256];
    let (mut length, mut kind) = (domain.len() as u32, 0);
    unsafe {
        if LookupAccountNameW(
            ptr::null(),
            wide(account).as_ptr(),
            sid.as_mut_ptr().cast(),
            &mut size,
            domain.as_mut_ptr(),
            &mut length,
            &mut kind,
        ) == 0
        {
            return None;
        }
        let mut text = ptr::null_mut();
        if ConvertSidToStringSidW(sid.as_mut_ptr().cast(), &mut text) == 0 {
            return None;
        }
        let length = (0..).take_while(|i| *text.add(*i) != 0).count();
        let out = String::from_utf16_lossy(slice::from_raw_parts(text, length));
        LocalFree(text.cast());
        Some(out)
    }
}

/// These need admin rights.
#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, process::Command};

    struct Base(PathBuf);
    impl Base {
        fn new(name: &str) -> Self {
            let base = std::env::temp_dir().join(format!("ww-prepare-{name}-{}", std::process::id()));
            fs::create_dir_all(&base).unwrap();
            Self(base)
        }
        /// Folders beside `dir` that were moved aside or half made.
        fn left(&self, what: &str) -> usize {
            let name = |e: io::Result<fs::DirEntry>| e.unwrap().file_name().into_string().unwrap();
            let all = fs::read_dir(&self.0).unwrap().map(name);
            all.filter(|n| n.contains(&format!(".{what}-"))).count()
        }
    }
    impl Drop for Base {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn icacls(dir: &Path, args: &[&str]) {
        assert!(Command::new("icacls")
            .arg(dir)
            .args(args)
            .output()
            .unwrap()
            .status
            .success());
    }
    const USER: &str = r#"{"user_sid":"S-1-5-21-1-2-3-1001","silent_updates":false}"#;

    #[test]
    fn a_new_folder_is_locked_and_an_upgrade_keeps_it_and_its_user() {
        let base = Base::new("new");
        let dir = base.0.join("data");
        lock(&dir).unwrap();
        assert_eq!(check_folder(&dir), Ok(()));
        fs::write(dir.join("config.json"), USER).unwrap();
        fs::write(dir.join("history.db"), "kept").unwrap();
        prepare(&dir, true).unwrap();
        let config = config::load(&dir).unwrap();
        assert_eq!(
            (config.user_sid.as_str(), config.silent_updates),
            ("S-1-5-21-1-2-3-1001", true)
        );
        assert!(dir.join("history.db").exists());
        assert_eq!((base.left("untrusted"), base.left("new")), (0, 0));
    }

    #[test]
    fn a_folder_others_could_write_to_is_replaced() {
        let base = Base::new("open");
        let dir = base.0.join("data");
        fs::create_dir(&dir).unwrap();
        // Owned by admins, but with a rule and a file someone else left.
        icacls(&dir, &["/setowner", "*S-1-5-32-544"]);
        icacls(&dir, &["/grant", "*S-1-5-32-545:(OI)(CI)F"]);
        fs::write(dir.join("update-setup.exe"), "planted").unwrap();
        lock(&dir).unwrap();
        assert_eq!(check_folder(&dir), Ok(()));
        assert!(!dir.join("update-setup.exe").exists());
        assert_eq!((base.left("untrusted"), base.left("new")), (1, 0));
    }

    #[test]
    fn a_link_is_replaced_not_followed() {
        let base = Base::new("link");
        let (dir, target) = (base.0.join("data"), base.0.join("target"));
        fs::create_dir(&target).unwrap();
        let made = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&dir)
            .arg(&target)
            .output();
        assert!(made.unwrap().status.success());
        lock(&dir).unwrap();
        assert_eq!(check_folder(&dir), Ok(()));
        assert!(check_folder(&target).is_err(), "the link was followed");
        assert_eq!(base.left("untrusted"), 1);
    }

    #[test]
    fn the_real_name_is_never_taken_over() {
        let base = Base::new("race");
        let (new, dir) = (base.0.join("new"), base.0.join("data"));
        create_locked(&new).unwrap();
        fs::create_dir(&dir).unwrap();
        assert!(rename(&new, &dir).is_err());
    }

    #[test]
    fn an_account_name_becomes_its_sid() {
        assert_eq!(sid_of(r"NT AUTHORITY\SYSTEM").as_deref(), Some("S-1-5-18"));
        assert_eq!(sid_of("ww-no-such-account"), None);
        if let Some(sid) = signed_in_user() {
            assert!(sid.starts_with("S-1-"), "{sid}");
        }
    }
}

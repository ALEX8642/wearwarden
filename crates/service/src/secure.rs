use crate::util::{from_wide, wide};
use std::{os::windows::fs::MetadataExt, path::Path, ptr};
use wearwarden_core::guard::folder_is_locked;
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::{Authorization::*, DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION},
    Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT,
    System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ},
};

fn sddl(dir: &Path) -> Option<String> {
    let what = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
    unsafe {
        let mut descriptor = ptr::null_mut();
        let status = GetNamedSecurityInfoW(
            wide(dir).as_ptr(),
            SE_FILE_OBJECT,
            what,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            &mut descriptor,
        );
        if status != 0 {
            return None;
        }
        let mut text: *mut u16 = ptr::null_mut();
        let mut length = 0;
        let ok = ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor,
            SDDL_REVISION_1,
            what,
            &mut text,
            &mut length,
        );
        LocalFree(descriptor);
        if ok == 0 {
            return None;
        }
        let out = from_wide(std::slice::from_raw_parts(text, length as usize));
        LocalFree(text.cast());
        Some(out)
    }
}

/// Refuse a data folder that anyone but SYSTEM and admins could have shaped.
pub fn check_folder(dir: &Path) -> Result<(), String> {
    let refuse = |why: &str| Err(format!("{}: {why}", dir.display()));
    let Ok(meta) = std::fs::symlink_metadata(dir) else {
        return refuse("missing");
    };
    if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return refuse("not a plain folder");
    }
    match sddl(dir) {
        Some(s) if folder_is_locked(&s) => Ok(()),
        _ => refuse("others can change it; reinstall WearWarden"),
    }
}

/// The profile folder of the account with this SID.
pub fn profile_of(sid: &str) -> Option<String> {
    let key = wide(format!(
        r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\{sid}"
    ));
    let value = wide("ProfileImagePath");
    let mut out = [0u16; 1024];
    let mut bytes = std::mem::size_of_val(&out) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            ptr::null_mut(),
            out.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    (status == 0).then(|| from_wide(&out))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs admin rights.
    #[test]
    fn a_locked_folder_passes_and_an_ordinary_one_does_not() {
        let dir = std::env::temp_dir().join(format!("ww-secure-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(check_folder(&dir).is_err(), "an inherited, user-writable folder");
        let icacls = |args: &[&str]| {
            assert!(std::process::Command::new("icacls")
                .arg(&dir)
                .args(args)
                .status()
                .unwrap()
                .success());
        };
        icacls(&["/setowner", "*S-1-5-32-544"]);
        // Drop entries the folder was born with, such as the creator's on GitHub's machines.
        icacls(&["/reset"]);
        icacls(&[
            "/inheritance:r",
            "/grant:r",
            "*S-1-5-18:(OI)(CI)F",
            "*S-1-5-32-544:(OI)(CI)F",
        ]);
        assert_eq!(check_folder(&dir), Ok(()), "{:?}", sddl(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }
    #[test]
    fn a_missing_folder_is_refused() {
        assert!(check_folder(Path::new(r"C:\ww-does-not-exist")).is_err());
    }
    #[test]
    fn finds_a_profile_folder() {
        let system = profile_of("S-1-5-18").unwrap();
        assert!(system.to_lowercase().ends_with("systemprofile"), "{system}");
        assert_eq!(profile_of("S-1-5-21-0-0-0-4242"), None);
    }
}

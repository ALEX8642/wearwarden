//! Who signed a program. Files may carry their signature, or be listed in a signed system catalog.
use crate::util::{from_wide, wide};
use std::{mem, os::windows::io::AsRawHandle, path::Path, ptr};
use windows_sys::Win32::Security::{
    Cryptography::{Catalog::*, CertGetNameStringW, CERT_NAME_SIMPLE_DISPLAY_TYPE},
    WinTrust::*,
};
use windows_sys::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, VS_FIXEDFILEINFO,
};

/// Who signed this program, only if the signature is valid.
pub fn publisher(exe: &Path) -> Option<String> {
    embedded(exe).or_else(|| catalog(exe))
}

/// The file's version number, such as 1.2.3.4.
pub fn version(path: &Path) -> Option<String> {
    let path = wide(path);
    unsafe {
        let size = GetFileVersionInfoSizeW(path.as_ptr(), ptr::null_mut());
        if size == 0 {
            return None;
        }
        let mut data = vec![0u32; (size as usize).div_ceil(4)];
        if GetFileVersionInfoW(path.as_ptr(), 0, size, data.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let mut info: *mut std::ffi::c_void = ptr::null_mut();
        let mut length = 0;
        let root = wide("\\");
        if VerQueryValueW(data.as_ptr().cast(), root.as_ptr(), &mut info, &mut length) == 0
            || (length as usize) < mem::size_of::<VS_FIXEDFILEINFO>()
        {
            return None;
        }
        let v = &*info.cast::<VS_FIXEDFILEINFO>();
        let (high, low) = (v.dwFileVersionMS, v.dwFileVersionLS);
        Some(format!(
            "{}.{}.{}.{}",
            high >> 16,
            high & 0xffff,
            low >> 16,
            low & 0xffff
        ))
    }
}

fn embedded(path: &Path) -> Option<String> {
    let file_path = wide(path);
    unsafe {
        let mut file: WINTRUST_FILE_INFO = mem::zeroed();
        file.cbStruct = mem::size_of::<WINTRUST_FILE_INFO>() as u32;
        file.pcwszFilePath = file_path.as_ptr();
        let mut data: WINTRUST_DATA = mem::zeroed();
        data.cbStruct = mem::size_of::<WINTRUST_DATA>() as u32;
        data.dwUIChoice = WTD_UI_NONE;
        data.fdwRevocationChecks = WTD_REVOKE_NONE;
        data.dwUnionChoice = WTD_CHOICE_FILE;
        data.Anonymous.pFile = &mut file;
        data.dwStateAction = WTD_STATEACTION_VERIFY;
        // Never go to the network: the service has none.
        data.dwProvFlags = WTD_CACHE_ONLY_URL_RETRIEVAL;
        let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        let status = WinVerifyTrust(
            ptr::null_mut(),
            &mut action,
            (&mut data as *mut WINTRUST_DATA).cast(),
        );
        let name = (status == 0).then(|| signer_name(data.hWVTStateData)).flatten();
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(
            ptr::null_mut(),
            &mut action,
            (&mut data as *mut WINTRUST_DATA).cast(),
        );
        name
    }
}

unsafe fn signer_name(state: windows_sys::Win32::Foundation::HANDLE) -> Option<String> {
    let provider = WTHelperProvDataFromStateData(state);
    if provider.is_null() {
        return None;
    }
    let signer = WTHelperGetProvSignerFromChain(provider, 0, 0, 0);
    if signer.is_null() || (*signer).csCertChain == 0 {
        return None;
    }
    let cert = (*(*signer).pasCertChain).pCert;
    let mut name = [0u16; 256];
    let length = CertGetNameStringW(
        cert,
        CERT_NAME_SIMPLE_DISPLAY_TYPE,
        0,
        ptr::null(),
        name.as_mut_ptr(),
        name.len() as u32,
    );
    (length > 1).then(|| from_wide(&name))
}

fn catalog(path: &Path) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    let algorithm = wide("SHA256");
    unsafe {
        let mut admin = 0;
        if CryptCATAdminAcquireContext2(&mut admin, ptr::null(), algorithm.as_ptr(), ptr::null(), 0) == 0 {
            return None;
        }
        let mut hash = [0u8; 64];
        let mut length = hash.len() as u32;
        let handle = file.as_raw_handle().cast();
        let mut name = None;
        if CryptCATAdminCalcHashFromFileHandle2(admin, handle, &mut length, hash.as_mut_ptr(), 0) != 0 {
            let found = CryptCATAdminEnumCatalogFromHash(admin, hash.as_ptr(), length, 0, ptr::null_mut());
            if found != 0 {
                let mut info: CATALOG_INFO = mem::zeroed();
                info.cbStruct = mem::size_of::<CATALOG_INFO>() as u32;
                if CryptCATCatalogInfoFromContext(found, &mut info, 0) != 0 {
                    name = embedded(Path::new(&from_wide(&info.wszCatalogFile)));
                }
                CryptCATAdminReleaseCatalogContext(admin, found, 0);
            }
        }
        CryptCATAdminReleaseContext(admin, 0);
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn system(file: &str) -> std::path::PathBuf {
        Path::new(&std::env::var("WINDIR").unwrap()).join(file)
    }

    #[test]
    fn a_catalog_signed_system_file_has_a_publisher() {
        let who = publisher(&system(r"System32\notepad.exe")).unwrap();
        assert!(who.contains("Microsoft"), "{who}");
    }
    #[test]
    fn an_embedded_signature_is_read_and_tampering_voids_it() {
        let rustup = Path::new(&std::env::var("ProgramFiles(x86)").unwrap())
            .join(r"Microsoft\Edge\Application\msedge.exe");
        assert_eq!(publisher(&rustup).as_deref(), Some("Microsoft Corporation"));
        let mut bytes = std::fs::read(&rustup).unwrap();
        bytes[0x1000] ^= 0xff;
        let copy = std::env::temp_dir().join("ww-tampered.exe");
        std::fs::write(&copy, bytes).unwrap();
        assert_eq!(publisher(&copy), None);
        std::fs::remove_file(copy).unwrap();
    }
    #[test]
    fn an_unsigned_file_has_none() {
        assert_eq!(publisher(&std::env::current_exe().unwrap()), None);
    }
    #[test]
    fn reads_a_version_number() {
        let v = version(&system(r"System32\notepad.exe")).unwrap();
        assert_eq!(v.split('.').count(), 4, "{v}");
        assert!(v.split('.').all(|n| n.parse::<u16>().is_ok()), "{v}");
    }
}

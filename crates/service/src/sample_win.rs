//! Which program a process is.
use crate::util::{from_wide, Handle};
use windows_sys::Win32::System::Threading::*;

/// The path of a process's program. `None` for Windows' own "System" process, and for one that has
/// already ended.
pub fn image(pid: u32) -> Option<String> {
    let process = Handle::new(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })?;
    let mut image = [0u16; 1024];
    let mut length = image.len() as u32;
    let named =
        unsafe { QueryFullProcessImageNameW(process.0, PROCESS_NAME_WIN32, image.as_mut_ptr(), &mut length) };
    (named != 0).then(|| from_wide(&image[..length as usize]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_process_is_known_and_windows_itself_is_not_a_program() {
        assert_eq!(
            image(std::process::id()).unwrap().to_lowercase(),
            std::env::current_exe().unwrap().to_string_lossy().to_lowercase()
        );
        assert_eq!(image(4), None);
    }
}

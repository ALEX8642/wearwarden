use crate::util::{wide, Handle};
use std::{ffi::c_void, mem, ptr};
use wearwarden_core::drive::nvme_bytes_written;
use windows_sys::Win32::{
    Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING},
    System::{Ioctl::*, IO::DeviceIoControl},
};

// From winioctl.h.
const IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS: u32 = 0x0056_0000;
const GENERIC_READ_WRITE: u32 = 0xC000_0000;
const HEALTH_LOG_PAGE: u32 = 2;
const LOG_BYTES: usize = 512;

fn open(path: &str, access: u32) -> Option<Handle> {
    let raw = unsafe {
        CreateFileW(
            wide(path).as_ptr(),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            ptr::null(),
            OPEN_EXISTING,
            0,
            ptr::null_mut(),
        )
    };
    Handle::new(raw)
}

unsafe fn control(
    device: &Handle,
    code: u32,
    input: *const c_void,
    in_len: usize,
    output: *mut c_void,
    out_len: usize,
) -> bool {
    let mut returned = 0;
    DeviceIoControl(
        device.0,
        code,
        input,
        in_len as u32,
        output,
        out_len as u32,
        &mut returned,
        ptr::null_mut(),
    ) != 0
}

/// Which physical disk holds Windows.
fn system_disk() -> Option<u32> {
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let volume = open(&format!(r"\\.\{drive}"), 0)?;
    unsafe {
        let mut extents: VOLUME_DISK_EXTENTS = mem::zeroed();
        let ok = control(
            &volume,
            IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,
            ptr::null(),
            0,
            (&mut extents as *mut VOLUME_DISK_EXTENTS).cast(),
            mem::size_of::<VOLUME_DISK_EXTENTS>(),
        );
        (ok && extents.NumberOfDiskExtents > 0).then(|| extents.Extents[0].DiskNumber)
    }
}

/// What the system drive has written in its life. `None` if it is not NVMe or will not say.
pub fn system_drive_written() -> Option<u64> {
    let disk = open(
        &format!(r"\\.\PhysicalDrive{}", system_disk()?),
        GENERIC_READ_WRITE,
    )?;
    // A property query header, the NVMe request, then room for the log; the reply has the same shape.
    let header = mem::offset_of!(STORAGE_PROPERTY_QUERY, AdditionalParameters);
    let request = mem::size_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>();
    let mut buffer = vec![0u64; (header + request + LOG_BYTES).div_ceil(8)];
    let length = buffer.len() * 8;
    unsafe {
        let base = buffer.as_mut_ptr().cast::<u8>();
        let query = base.cast::<STORAGE_PROPERTY_QUERY>();
        (*query).PropertyId = StorageDeviceProtocolSpecificProperty;
        (*query).QueryType = PropertyStandardQuery;
        let specific = base.add(header).cast::<STORAGE_PROTOCOL_SPECIFIC_DATA>();
        (*specific).ProtocolType = ProtocolTypeNvme;
        (*specific).DataType = NVMeDataTypeLogPage as u32;
        (*specific).ProtocolDataRequestValue = HEALTH_LOG_PAGE;
        (*specific).ProtocolDataOffset = request as u32;
        (*specific).ProtocolDataLength = LOG_BYTES as u32;
        if !control(
            &disk,
            IOCTL_STORAGE_QUERY_PROPERTY,
            base.cast(),
            length,
            base.cast(),
            length,
        ) {
            return None;
        }
        // The reply is a descriptor: two sizes, then the same structure with the data's offset.
        let reply = base.add(8).cast::<STORAGE_PROTOCOL_SPECIFIC_DATA>();
        let at = 8 + (*reply).ProtocolDataOffset as usize;
        let data = std::slice::from_raw_parts(base, length).get(at..at + LOG_BYTES)?;
        nvme_bytes_written(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs admin rights and an NVMe system drive.
    #[test]
    fn reads_the_system_drive_counter() {
        // GitHub's machines have no NVMe drive.
        let Some(bytes) = system_drive_written() else {
            assert!(std::env::var_os("CI").is_some(), "no counter");
            return;
        };
        assert!(bytes > 1_000_000_000, "{bytes}");
        println!("system drive has written {bytes} bytes");
    }
}

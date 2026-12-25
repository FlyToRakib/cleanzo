//! Physical disk facts exactly as Windows reports them, read with one storage query per disk.

use std::os::windows::io::{FromRawHandle, OwnedHandle};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::*;
use windows::core::HSTRING;

#[derive(Debug, Clone)]
pub struct Disk {
    pub name: String,
    pub media: String,
    pub bus: String,
    pub size: u64,
    /// `None` when the drive does not report it to a standard user.
    pub predicts_failure: Option<bool>,
}

pub fn disks() -> Vec<Disk> {
    (0..32).filter_map(disk).collect()
}

/// True for spinning disks, where parallel reads are slower than sequential ones.
pub fn is_rotational(root: &std::path::Path) -> bool {
    let Some(drive) = root.to_str().and_then(|s| s.get(..2)) else { return false };
    // SAFETY: zero access rights; the handle is owned once.
    let Ok(handle) = (unsafe {
        CreateFileW(
            &HSTRING::from(format!(r"\\.\{drive}")),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    }) else {
        return false;
    };
    let _own = unsafe { OwnedHandle::from_raw_handle(handle.0) };
    ask::<DEVICE_SEEK_PENALTY_DESCRIPTOR>(handle, StorageDeviceSeekPenaltyProperty).is_some_and(|p| p.IncursSeekPenalty)
}

fn ask<T: Default>(handle: HANDLE, id: STORAGE_PROPERTY_ID) -> Option<T> {
    let query = STORAGE_PROPERTY_QUERY { PropertyId: id, QueryType: PropertyStandardQuery, ..Default::default() };
    let mut out = T::default();
    // SAFETY: query and output are valid for their stated sizes.
    unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some((&raw const query).cast()),
            size_of_val(&query) as u32,
            Some((&raw mut out).cast()),
            size_of::<T>() as u32,
            Some(&mut 0),
            None,
        )
    }
    .ok()?;
    Some(out)
}

fn disk(n: u32) -> Option<Disk> {
    // Zero access rights: this can only query, and works without administrator rights.
    // SAFETY: the handle is owned once.
    let handle = unsafe {
        CreateFileW(
            &HSTRING::from(format!(r"\\.\PhysicalDrive{n}")),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    }
    .ok()?;
    let _own = unsafe { OwnedHandle::from_raw_handle(handle.0) };

    let query = STORAGE_PROPERTY_QUERY { PropertyId: StorageDeviceProperty, QueryType: PropertyStandardQuery, ..Default::default() };
    let mut buf = [0u64; 256];
    // SAFETY: the buffer is aligned and passed with its real size.
    unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some((&raw const query).cast()),
            size_of_val(&query) as u32,
            Some(buf.as_mut_ptr().cast()),
            size_of_val(&buf) as u32,
            Some(&mut 0),
            None,
        )
    }
    .ok()?;
    // SAFETY: Windows wrote a STORAGE_DEVICE_DESCRIPTOR at the start of the buffer.
    let desc = unsafe { &*buf.as_ptr().cast::<STORAGE_DEVICE_DESCRIPTOR>() };
    let bytes: Vec<u8> = buf.iter().flat_map(|w| w.to_le_bytes()).collect();
    let text = |off: u32| {
        let s = bytes.get(off as usize..).filter(|_| off != 0).unwrap_or(&[]);
        String::from_utf8_lossy(&s[..s.iter().position(|b| *b == 0).unwrap_or(s.len())]).trim().to_owned()
    };
    let name = format!("{} {}", text(desc.VendorIdOffset), text(desc.ProductIdOffset)).trim().to_owned();
    #[allow(non_upper_case_globals)]
    let bus = match desc.BusType {
        BusTypeNvme => "NVMe",
        BusTypeSata => "SATA",
        BusTypeUsb => "USB",
        BusTypeRAID => "RAID",
        BusTypeSas => "SAS",
        BusTypeSpaces => "Storage Spaces",
        _ => "Other",
    };
    let media = match ask::<DEVICE_SEEK_PENALTY_DESCRIPTOR>(handle, StorageDeviceSeekPenaltyProperty) {
        Some(p) if p.IncursSeekPenalty => "Hard disk",
        Some(_) => "Solid state",
        None => "Not reported",
    };
    let mut geo = DISK_GEOMETRY_EX::default();
    // SAFETY: the output matches the control code.
    let size = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_DISK_GET_DRIVE_GEOMETRY_EX,
            None,
            0,
            Some((&raw mut geo).cast()),
            size_of_val(&geo) as u32,
            Some(&mut 0),
            None,
        )
    }
    .map_or(0, |()| geo.DiskSize as u64);
    let mut fail = STORAGE_PREDICT_FAILURE::default();
    // SAFETY: the output matches the control code.
    let predicts_failure = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_PREDICT_FAILURE,
            None,
            0,
            Some((&raw mut fail).cast()),
            size_of_val(&fail) as u32,
            Some(&mut 0),
            None,
        )
    }
    .ok()
    .map(|()| fail.PredictFailure != 0);
    Some(Disk {
        name: if name.is_empty() { format!("Disk {n}") } else { name },
        media: media.into(),
        bus: bus.into(),
        size,
        predicts_failure,
    })
}

//! Handle-bound inspection and mutation.

use crate::path::{simplify, verbatim};
use crate::{WinResult, io_err};
use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{ERROR_MORE_DATA, HANDLE};
use windows::Win32::Storage::FileSystem::*;
use windows::core::PCWSTR;

pub const ATTR_READONLY: u32 = FILE_ATTRIBUTE_READONLY.0;
pub const ATTR_SYSTEM: u32 = FILE_ATTRIBUTE_SYSTEM.0;
pub const ATTR_DIRECTORY: u32 = FILE_ATTRIBUTE_DIRECTORY.0;
pub const ATTR_REPARSE: u32 = FILE_ATTRIBUTE_REPARSE_POINT.0;
pub const ATTR_ENCRYPTED: u32 = FILE_ATTRIBUTE_ENCRYPTED.0;
/// Content is not fully local; touching it could trigger a cloud download.
pub const ATTR_CLOUD: u32 = FILE_ATTRIBUTE_OFFLINE.0 | FILE_ATTRIBUTE_RECALL_ON_OPEN.0 | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0;
/// Cloud files pinned to or managed by a sync provider.
pub const ATTR_SYNC: u32 = FILE_ATTRIBUTE_PINNED.0 | FILE_ATTRIBUTE_UNPINNED.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileInfo {
    pub volume: u64,
    pub file_id: u128,
    pub size: u64,
    pub allocated: u64,
    pub created: i64,
    pub modified: i64,
    pub attributes: u32,
    pub links: u32,
}

impl FileInfo {
    pub fn is_dir(&self) -> bool {
        self.attributes & ATTR_DIRECTORY != 0
    }
    pub fn is_reparse(&self) -> bool {
        self.attributes & ATTR_REPARSE != 0
    }
}

fn h(handle: &impl AsRawHandle) -> HANDLE {
    HANDLE(handle.as_raw_handle())
}

fn open(path: &Path, access: u32, share: FILE_SHARE_MODE) -> WinResult<OwnedHandle> {
    let p = verbatim(path);
    // SAFETY: `p` is NUL-terminated and outlives the call; the returned handle is owned once.
    unsafe {
        let handle = CreateFileW(
            PCWSTR(p.as_ptr()),
            access,
            share,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
            None,
        )
        .map_err(io_err)?;
        Ok(OwnedHandle::from_raw_handle(handle.0))
    }
}

const SHARE_ALL: FILE_SHARE_MODE = FILE_SHARE_MODE(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | FILE_SHARE_DELETE.0);

/// Metadata-only handle. Never blocks other programs and never reads content.
pub fn open_metadata(path: &Path) -> WinResult<OwnedHandle> {
    open(path, FILE_READ_ATTRIBUTES.0, SHARE_ALL)
}

/// Directory handle for enumeration.
pub fn open_dir(path: &Path) -> WinResult<OwnedHandle> {
    open(path, FILE_LIST_DIRECTORY.0 | FILE_READ_ATTRIBUTES.0, SHARE_ALL)
}

/// Directory handle that denies rename and delete of that directory while it is held.
///
/// `FILE_LIST_DIRECTORY` matters: attribute-only handles do not take part in sharing checks.
pub fn open_dir_pinned(path: &Path) -> WinResult<OwnedHandle> {
    open(path, FILE_LIST_DIRECTORY.0 | FILE_READ_ATTRIBUTES.0, FILE_SHARE_READ | FILE_SHARE_WRITE)
}

/// Exclusive handle with delete rights. Fails when any other program has the file open.
pub fn open_exclusive_delete(path: &Path) -> WinResult<OwnedHandle> {
    open(path, DELETE.0 | FILE_READ_ATTRIBUTES.0, FILE_SHARE_NONE)
}

/// Folder handle with delete rights that still allows listing the folder.
pub fn open_dir_delete(path: &Path) -> WinResult<OwnedHandle> {
    open(path, DELETE.0 | FILE_READ_ATTRIBUTES.0, FILE_SHARE_READ | FILE_SHARE_WRITE)
}

/// Read handle that denies writes and deletes while it is held.
pub fn open_read_pinned(path: &Path) -> WinResult<std::fs::File> {
    open(path, FILE_GENERIC_READ.0, FILE_SHARE_READ).map(Into::into)
}

/// Shared read handle for hashing.
pub fn open_read(path: &Path) -> WinResult<std::fs::File> {
    open(path, FILE_GENERIC_READ.0, FILE_SHARE_READ | FILE_SHARE_DELETE).map(Into::into)
}

pub fn query(handle: &impl AsRawHandle) -> WinResult<FileInfo> {
    fn get<T: Default>(handle: HANDLE, class: FILE_INFO_BY_HANDLE_CLASS) -> WinResult<T> {
        let mut out = T::default();
        // SAFETY: each class is paired with its documented struct below, passed with its exact size.
        unsafe { GetFileInformationByHandleEx(handle, class, (&raw mut out).cast(), size_of::<T>() as u32) }.map_err(io_err)?;
        Ok(out)
    }
    let handle = h(handle);
    let basic: FILE_BASIC_INFO = get(handle, FileBasicInfo)?;
    let std: FILE_STANDARD_INFO = get(handle, FileStandardInfo)?;
    // FAT and exFAT have no stable file IDs. Zero marks that, and every change refuses it.
    let (volume, file_id) = match get::<FILE_ID_INFO>(handle, FileIdInfo) {
        Ok(id) => (id.VolumeSerialNumber, u128::from_le_bytes(id.FileId.Identifier)),
        Err(_) => (volume_serial(handle)?, 0),
    };
    Ok(FileInfo {
        volume,
        file_id,
        size: std.EndOfFile as u64,
        allocated: std.AllocationSize as u64,
        created: basic.CreationTime,
        modified: basic.LastWriteTime,
        attributes: basic.FileAttributes,
        links: std.NumberOfLinks,
    })
}

fn volume_serial(handle: HANDLE) -> WinResult<u64> {
    let mut i = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the out pointer is valid for the call.
    unsafe { GetFileInformationByHandle(handle, &mut i) }.map_err(io_err)?;
    Ok(i.dwVolumeSerialNumber.into())
}

pub fn info(path: &Path) -> WinResult<FileInfo> {
    query(&open_metadata(path)?)
}

/// The real path of an open handle, after links, short names and substituted drives are resolved.
pub fn final_path(handle: &impl AsRawHandle) -> WinResult<PathBuf> {
    let mut buf = vec![0u16; 1024];
    loop {
        // SAFETY: the buffer is valid for its full length.
        let n = unsafe { GetFinalPathNameByHandleW(h(handle), &mut buf, GETFINALPATHNAMEBYHANDLE_FLAGS(0)) } as usize;
        if n == 0 {
            return Err(io::Error::last_os_error());
        }
        if n < buf.len() {
            return Ok(simplify(Path::new(&OsString::from_wide(&buf[..n]))));
        }
        buf.resize(n + 1, 0);
    }
}

/// Resolve a directory to its real location.
pub fn canonical_dir(path: &Path) -> WinResult<PathBuf> {
    let p = verbatim(path);
    // SAFETY: as in `open`, but links are followed on purpose to find the real folder.
    let handle = unsafe {
        let handle =
            CreateFileW(PCWSTR(p.as_ptr()), FILE_READ_ATTRIBUTES.0, SHARE_ALL, None, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, None)
                .map_err(io_err)?;
        OwnedHandle::from_raw_handle(handle.0)
    };
    final_path(&handle)
}

/// Names of alternate data streams, without the main `::$DATA` stream.
pub fn extra_streams(handle: &impl AsRawHandle) -> WinResult<Vec<String>> {
    // u64 elements give the 8-byte alignment FILE_STREAM_INFO needs.
    let mut buf = vec![0u64; 512];
    loop {
        let bytes = (buf.len() * 8) as u32;
        // SAFETY: the buffer is writable for `bytes` bytes.
        let r = unsafe { GetFileInformationByHandleEx(h(handle), FileStreamInfo, buf.as_mut_ptr().cast(), bytes) };
        match r {
            Ok(()) => break,
            Err(e) if e.code() == ERROR_MORE_DATA.to_hresult() && buf.len() < 1 << 17 => buf.resize(buf.len() * 4, 0),
            // Directories and zero-stream files report end-of-file.
            Err(e) if e.code().0 as u32 == 0x8007_0026 => return Ok(vec![]),
            Err(e) => return Err(io_err(e)),
        }
    }
    let mut out = vec![];
    let mut offset = 0usize;
    loop {
        // SAFETY: Windows filled a chain of FILE_STREAM_INFO records; offsets stay inside the buffer.
        let (next, name) = unsafe {
            let rec = buf.as_ptr().cast::<u8>().add(offset).cast::<FILE_STREAM_INFO>();
            let len = (*rec).StreamNameLength as usize / 2;
            let name = std::slice::from_raw_parts((&raw const (*rec).StreamName).cast::<u16>(), len);
            ((*rec).NextEntryOffset as usize, String::from_utf16_lossy(name))
        };
        if name != "::$DATA" {
            out.push(name);
        }
        if next == 0 {
            return Ok(out);
        }
        offset += next;
    }
}

/// Delete exactly the object behind this handle.
pub fn delete_by_handle(handle: &impl AsRawHandle) -> WinResult<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: struct and size match the information class.
    unsafe {
        SetFileInformationByHandle(h(handle), FileDispositionInfo, (&raw const info).cast(), size_of::<FILE_DISPOSITION_INFO>() as u32)
    }
    .map_err(io_err)
}

/// Like `delete_by_handle`, and also removes read-only items. Only for Cleanzo's own quarantine.
pub fn purge_by_handle(handle: &impl AsRawHandle) -> WinResult<()> {
    let info = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_INFO_EX_FLAGS(
            FILE_DISPOSITION_FLAG_DELETE.0 | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS.0 | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE.0,
        ),
    };
    // SAFETY: struct and size match the information class.
    unsafe {
        SetFileInformationByHandle(h(handle), FileDispositionInfoEx, (&raw const info).cast(), size_of::<FILE_DISPOSITION_INFO_EX>() as u32)
    }
    .map_err(io_err)
}

/// Move exactly the object behind this handle within its volume. Never overwrites and never copies.
pub fn rename_by_handle(handle: &impl AsRawHandle, dest: &Path) -> WinResult<()> {
    let name: Vec<u16> = {
        let mut v = verbatim(dest);
        v.pop();
        v
    };
    let bytes = size_of::<FILE_RENAME_INFO>() + name.len() * 2;
    let mut buf = vec![0u64; bytes.div_ceil(8)];
    // SAFETY: the buffer is large enough for the header plus the name, aligned to 8 and zeroed,
    // so ReplaceIfExists is false and RootDirectory is null.
    unsafe {
        let rec = buf.as_mut_ptr().cast::<FILE_RENAME_INFO>();
        (*rec).FileNameLength = (name.len() * 2) as u32;
        std::ptr::copy_nonoverlapping(name.as_ptr(), (&raw mut (*rec).FileName).cast::<u16>(), name.len());
        SetFileInformationByHandle(h(handle), FileRenameInfo, rec.cast(), bytes as u32).map_err(io_err)
    }
}

/// Create one directory. The parent must exist.
pub fn create_dir(path: &Path) -> WinResult<()> {
    let p = verbatim(path);
    // SAFETY: `p` is NUL-terminated.
    unsafe { CreateDirectoryW(PCWSTR(p.as_ptr()), None) }.map_err(io_err)
}

pub fn is_unicode(name: &std::ffi::OsStr) -> bool {
    char::decode_utf16(name.encode_wide()).all(|c| c.is_ok())
}

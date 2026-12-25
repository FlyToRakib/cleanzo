//! Windows Recycle Bin through the Shell, with no silent permanent delete.
//!
//! The Shell deletes outright when an item cannot be recycled (bin disabled, file too large). The
//! progress sink vetoes that case before anything happens, and callers confirm the result by
//! checking where their already open handle now points.

use crate::path::wide;
use crate::{ComScope, WinResult, io_err};
use std::path::Path;
use windows::Win32::Foundation::E_ABORT;
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance};
use windows::Win32::UI::Shell::*;
use windows::core::{HRESULT, PCWSTR, Ref, Result, implement};

#[implement(IFileOperationProgressSink)]
struct RecycleOnly;

#[allow(non_snake_case)]
impl IFileOperationProgressSink_Impl for RecycleOnly_Impl {
    fn StartOperations(&self) -> Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, _: HRESULT) -> Result<()> {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Err(E_ABORT.into())
    }
    fn PostRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> {
        Ok(())
    }
    fn PreMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Err(E_ABORT.into())
    }
    fn PostMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> {
        Ok(())
    }
    fn PreCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Err(E_ABORT.into())
    }
    fn PostCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> {
        Ok(())
    }
    fn PreDeleteItem(&self, flags: u32, _: Ref<IShellItem>) -> Result<()> {
        if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 != 0 { Ok(()) } else { Err(E_ABORT.into()) }
    }
    fn PostDeleteItem(&self, _: u32, _: Ref<IShellItem>, _: HRESULT, _: Ref<IShellItem>) -> Result<()> {
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Err(E_ABORT.into())
    }
    fn PostNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: &PCWSTR, _: u32, _: HRESULT, _: Ref<IShellItem>) -> Result<()> {
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> Result<()> {
        Ok(())
    }
}

/// Send one file to the Recycle Bin, or fail without deleting it.
pub fn send(path: &Path) -> WinResult<()> {
    let _com = ComScope::new(COINIT_APARTMENTTHREADED);
    let p = wide(path);
    // SAFETY: standard COM usage; every pointer outlives the calls that use it.
    unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL).map_err(io_err)?;
        op.SetOperationFlags(FOF_ALLOWUNDO | FOF_NO_UI | FOFX_RECYCLEONDELETE | FOFX_EARLYFAILURE).map_err(io_err)?;
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(p.as_ptr()), None).map_err(io_err)?;
        let sink: IFileOperationProgressSink = RecycleOnly.into();
        op.DeleteItem(&item, &sink).map_err(io_err)?;
        op.PerformOperations().map_err(io_err)?;
        if op.GetAnyOperationsAborted().map_err(io_err)?.as_bool() {
            return Err(std::io::Error::other("Windows could not move this file to the Recycle Bin"));
        }
    }
    Ok(())
}

/// (items, bytes) across all drives.
pub fn info() -> WinResult<(u64, u64)> {
    let mut i = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    // SAFETY: the size field is set as documented.
    unsafe { SHQueryRecycleBinW(None, &mut i) }.map_err(io_err)?;
    Ok((i.i64NumItems as u64, i.i64Size as u64))
}

/// Permanently empty the Recycle Bin. The caller must already have explicit confirmation.
pub fn empty() -> WinResult<()> {
    let _com = ComScope::new(COINIT_APARTMENTTHREADED);
    // SAFETY: no window and no root path means all drives of the current user.
    unsafe { SHEmptyRecycleBinW(None, None, SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND) }.map_err(io_err)
}

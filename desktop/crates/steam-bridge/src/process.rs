//! The bridge follows actual client images. A PID alone does not identify a running instance.

use std::{
    ffi::OsString,
    io,
    os::windows::{
        ffi::OsStringExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr,
};

use anyhow::{Result, ensure};
use windows_sys::{
    Wdk::System::Threading::{NtQueryInformationProcess, ProcessCommandLineInformation},
    Win32::{
        Foundation::{
            ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_NO_MORE_FILES, FILETIME, GetLastError,
            HANDLE, INVALID_HANDLE_VALUE, UNICODE_STRING, WAIT_OBJECT_0, WAIT_TIMEOUT,
        },
        Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            Threading::{
                CreateMutexW, GetProcessTimes, OpenMutexW, OpenProcess, OpenProcessToken,
                PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
                QueryFullProcessImageNameW, SYNCHRONIZATION_SYNCHRONIZE, TerminateProcess,
                WaitForSingleObject,
            },
        },
    },
};

use crate::model::same;

/// The presence of the named object is the lock. There is no wait queue.
pub fn lock(name: &str) -> Result<Option<OwnedHandle>> {
    let wide: Vec<_> = name.encode_utf16().chain([0]).collect();
    // SAFETY: wide is terminated, the resulting handle is owned exactly once.
    unsafe {
        let handle = CreateMutexW(ptr::null(), 0, wide.as_ptr());
        if handle.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        let created = GetLastError() != ERROR_ALREADY_EXISTS;
        Ok(created.then_some(OwnedHandle::from_raw_handle(handle)))
    }
}

/// Checking for a manager must not briefly take its single-instance lock.
pub fn locked(name: &str) -> bool {
    let wide: Vec<_> = name.encode_utf16().chain([0]).collect();
    // SAFETY: the terminated name lives through the call. A higher-integrity owner can deny access.
    unsafe {
        let handle = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, wide.as_ptr());
        if handle.is_null() {
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        drop(OwnedHandle::from_raw_handle(handle));
    }
    true
}

pub struct Process {
    pub pid: u32,
    pub parent: u32,
    pub name: String,
}

pub fn processes() -> Result<Vec<Process>> {
    let mut found = Vec::new();
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    // SAFETY: snapshot stays open throughout enumeration and entry carries its size.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error().into());
        }
        let snapshot = OwnedHandle::from_raw_handle(snapshot);
        let mut more = Process32FirstW(snapshot.as_raw_handle(), &mut entry);
        while more != 0 {
            let end = entry
                .szExeFile
                .iter()
                .position(|&unit| unit == 0)
                .unwrap_or(entry.szExeFile.len());
            found.push(Process {
                pid: entry.th32ProcessID,
                parent: entry.th32ParentProcessID,
                name: String::from_utf16_lossy(&entry.szExeFile[..end]),
            });
            more = Process32NextW(snapshot.as_raw_handle(), &mut entry);
        }
        if GetLastError() != ERROR_NO_MORE_FILES {
            return Err(io::Error::last_os_error().into());
        }
    }
    Ok(found)
}

fn open(pid: u32, extra_rights: u32) -> Option<OwnedHandle> {
    // SAFETY: OpenProcess returns an owned handle or NULL.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | extra_rights, 0, pid);
        (!handle.is_null()).then(|| OwnedHandle::from_raw_handle(handle))
    }
}

fn image(handle: HANDLE) -> Option<PathBuf> {
    let mut wide = vec![0_u16; 32768];
    let mut count = wide.len() as u32;
    // SAFETY: count is the number of writable UTF-16 code units.
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, wide.as_mut_ptr(), &mut count) };
    (ok != 0).then(|| OsString::from_wide(&wide[..count as usize]).into())
}

pub fn image_path(pid: u32) -> Option<PathBuf> {
    image(open(pid, 0)?.as_raw_handle())
}

pub fn running(path: &Path) -> bool {
    let Some(name) = path.file_name() else {
        return false;
    };
    processes().is_ok_and(|list| {
        list.iter().any(|p| {
            name.eq_ignore_ascii_case(&p.name)
                && image_path(p.pid).is_some_and(|file| same(path, &file))
        })
    })
}

/// The task's request uses .NET ticks (100 ns since year 1), FILETIME starts in 1601.
fn ticks(handle: HANDLE) -> Option<i64> {
    let [mut start, mut exit, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: all four outputs stay valid during the call.
    let ok = unsafe { GetProcessTimes(handle, &mut start, &mut exit, &mut kernel, &mut user) };
    (ok != 0).then(|| {
        let time = (i64::from(start.dwHighDateTime) << 32) | i64::from(start.dwLowDateTime);
        time + 504_911_232_000_000_000
    })
}

pub fn start_ticks(pid: u32) -> Option<i64> {
    ticks(open(pid, 0)?.as_raw_handle())
}

pub fn instance(pid: u32) -> Option<(PathBuf, i64)> {
    let handle = open(pid, 0)?;
    Some((
        image(handle.as_raw_handle())?,
        ticks(handle.as_raw_handle())?,
    ))
}

/// The manager and the games require elevation. Steam can pass its overlay to them only when
/// running at the same level. A missing token is treated as a tracking-only session.
pub fn elevated(pid: u32) -> bool {
    let Some(process) = open(pid, 0) else {
        return false;
    };
    let mut token = ptr::null_mut();
    let mut value = TOKEN_ELEVATION::default();
    let mut size = 0;
    // SAFETY: both handles live through the query, and the output buffer is a TOKEN_ELEVATION.
    unsafe {
        if OpenProcessToken(process.as_raw_handle(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let token = OwnedHandle::from_raw_handle(token);
        GetTokenInformation(
            token.as_raw_handle(),
            TokenElevation,
            (&raw mut value).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut size,
        ) != 0
            && value.TokenIsElevated != 0
    }
}

/// A dead process can keep its PID until the last handle is closed by its parent.
pub fn alive(pid: u32, started: i64, path: &Path) -> bool {
    let Some(handle) = open(pid, PROCESS_SYNCHRONIZE) else {
        return false;
    };
    let h = handle.as_raw_handle();
    // SAFETY: the handle has SYNCHRONIZE rights and is open until all checks finish.
    (unsafe { WaitForSingleObject(h, 0) == WAIT_TIMEOUT })
        && ticks(h) == Some(started)
        && image(h).is_some_and(|file| same(path, &file))
}

/// Used only to identify which game and window a Steam overlay belongs to.
pub fn command_line(pid: u32) -> Option<String> {
    let handle = open(pid, 0)?;
    let mut size = 0;
    // SAFETY: the first call sizes a UNICODE_STRING with its inline UTF-16 data.
    // Check both the position and the size of that data before reading it.
    unsafe {
        let query = |out, len, used: &mut u32| {
            NtQueryInformationProcess(
                handle.as_raw_handle(),
                ProcessCommandLineInformation,
                out,
                len,
                used,
            )
        };
        query(ptr::null_mut(), 0, &mut size);
        if !(size_of::<UNICODE_STRING>()..=128 * 1024).contains(&(size as usize)) {
            return None;
        }
        let mut storage = vec![0usize; (size as usize).div_ceil(size_of::<usize>())];
        let buffer = storage.as_mut_ptr();
        if query(buffer.cast(), size, &mut size) < 0 {
            return None;
        }
        let text = &*buffer.cast::<UNICODE_STRING>();
        let offset = (text.Buffer as usize).checked_sub(buffer as usize)?;
        let bytes = usize::from(text.Length);
        if offset % 2 != 0
            || bytes % 2 != 0
            || offset.checked_add(bytes)? > size_of_val(storage.as_slice())
        {
            return None;
        }
        Some(String::from_utf16_lossy(std::slice::from_raw_parts(
            buffer.cast::<u16>().add(offset / 2),
            bytes / 2,
        )))
    }
}

/// Close only the recorded instance from an official launcher session. Hold the handle
/// through the final checks so that a replacement process cannot inherit the operation.
pub fn close(pid: u32, started: i64, path: &Path) -> Result<()> {
    let Some(handle) = open(pid, PROCESS_TERMINATE | PROCESS_SYNCHRONIZE) else {
        return Ok(());
    };
    let h = handle.as_raw_handle();
    if started <= 0 || ticks(h) != Some(started) || !image(h).is_some_and(|file| same(&file, path))
    {
        return Ok(());
    }
    // SAFETY: the handle belongs to this same verified process until the wait returns.
    unsafe {
        if TerminateProcess(h, 1) == 0 {
            return Err(io::Error::last_os_error().into());
        }
        ensure!(
            WaitForSingleObject(h, 3000) == WAIT_OBJECT_0,
            "等待启动器退出超时。"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mutex_is_released_when_the_last_handle_drops() {
        let name = format!(r"Local\SteamBridgeTest-{}", uuid::Uuid::new_v4());
        let guard = lock(&name).unwrap().unwrap();
        assert!(locked(&name));
        assert!(lock(&name).unwrap().is_none());
        drop(guard);
        assert!(!locked(&name));
        assert!(lock(&name).unwrap().is_some());
    }

    #[test]
    fn image_and_creation_time_belong_to_this_process() {
        let pid = std::process::id();
        let (path, started) = instance(pid).unwrap();
        assert!(same(&path, &std::env::current_exe().unwrap()));
        assert!(alive(pid, started, &path));
        assert!(!alive(pid, started + 1, &path));
        assert!(running(&path));
        assert!(started > 621_355_968_000_000_000);
        assert_eq!(Some(started), start_ticks(pid));
        assert!(
            command_line(pid)
                .unwrap()
                .contains(path.file_name().unwrap().to_str().unwrap())
        );
    }
}

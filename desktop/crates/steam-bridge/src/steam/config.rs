//! Keep Steam's directory chain open without delete sharing. Inspect each component before
//! opening the next one, and replace the checked VDF via the new file's original handle.
use std::{
    fs::File,
    io::{self, Read, Write},
    mem::{offset_of, size_of},
    os::windows::{
        ffi::OsStrExt,
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle},
    },
    path::{Component, Path, PathBuf, Prefix},
    ptr::{self, null_mut},
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use uuid::Uuid;
use windows_sys::Win32::{
    Foundation::{INVALID_HANDLE_VALUE, LocalFree},
    Security::{
        Authorization::{GetSecurityInfo, SE_FILE_OBJECT},
        DACL_SECURITY_INFORMATION, SECURITY_ATTRIBUTES,
    },
    Storage::FileSystem::*,
};

#[derive(PartialEq, Eq)]
struct Identity(u32, u32, u32);

fn inspect(file: &File, directory: bool) -> Result<Identity> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    checked_identity(info, directory)
}

fn checked_identity(info: BY_HANDLE_FILE_INFORMATION, directory: bool) -> Result<Identity> {
    ensure!(
        info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0
            && (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0) == directory
            && (directory || info.nNumberOfLinks == 1),
        "Steam 设置路径包含链接或文件类型异常，已停止操作。"
    );
    Ok(Identity(
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
    ))
}

#[test]
fn reject_shared_files_and_reparse_points_even_without_permission_to_create_links() {
    let shared = BY_HANDLE_FILE_INFORMATION {
        nNumberOfLinks: 2,
        ..Default::default()
    };
    assert!(checked_identity(shared, false).is_err());
    let junction = BY_HANDLE_FILE_INFORMATION {
        dwFileAttributes: FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT,
        ..Default::default()
    };
    assert!(checked_identity(junction, true).is_err());
}

fn open(path: &Path, directory: bool) -> Result<(File, Identity)> {
    let mut options = File::options();
    if directory {
        options
            .access_mode(FILE_READ_ATTRIBUTES | FILE_TRAVERSE)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS);
    } else {
        options
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options
        .open(path)
        .context("无法安全访问 Steam 启动选项。")?;
    let id = inspect(&file, directory)?;
    Ok((file, id))
}

fn text(bytes: &[u8]) -> Result<String> {
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        ensure!(bytes.len().is_multiple_of(2), "Steam 设置字符不完整。");
        let decode = if bytes[0] == 0xff {
            u16::from_le_bytes
        } else {
            u16::from_be_bytes
        };
        let words: Vec<_> = bytes[2..]
            .chunks_exact(2)
            .map(|pair| decode([pair[0], pair[1]]))
            .collect();
        return Ok(String::from_utf16(&words)?);
    }
    Ok(std::str::from_utf8(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes))?.to_owned())
}

fn encode(original: &[u8], value: &str) -> Vec<u8> {
    if original.starts_with(&[0xff, 0xfe]) || original.starts_with(&[0xfe, 0xff]) {
        let convert = if original[0] == 0xff {
            u16::to_le_bytes
        } else {
            u16::to_be_bytes
        };
        return std::iter::once(0xfeff)
            .chain(value.encode_utf16())
            .flat_map(convert)
            .collect();
    }
    let bom = if original.starts_with(b"\xef\xbb\xbf") {
        &original[..3]
    } else {
        &[]
    };
    [bom, value.as_bytes()].concat()
}

/// A new file inherits the original VDF's access control list before any user data is written.
fn temporary(path: &Path, source: &File) -> Result<File> {
    let path = path.with_file_name(format!(".steam-bridge-{}.tmp", Uuid::new_v4().simple()));
    let name: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut descriptor = null_mut();
    let status = unsafe {
        GetSecurityInfo(
            source.as_raw_handle(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
            &mut descriptor,
        )
    };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status as i32).into());
    }
    let security = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    let handle = unsafe {
        CreateFileW(
            name.as_ptr(),
            FILE_GENERIC_WRITE | FILE_READ_ATTRIBUTES | DELETE,
            0,
            &security,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            null_mut(),
        )
    };
    let error = io::Error::last_os_error();
    unsafe { LocalFree(descriptor) };
    if handle == INVALID_HANDLE_VALUE {
        return Err(error.into());
    }
    Ok(unsafe { File::from_raw_handle(handle) })
}

fn rename_info(path: &Path) -> Vec<usize> {
    // SetFileInformationByHandle reads FileName as a terminated Win32 path.
    // FileNameLength counts bytes without the NUL. Alignment padding can be zero.
    let name = crate::model::wide(path);
    let bytes = size_of_val(name.as_slice());
    let size = (offset_of!(FILE_RENAME_INFO, FileName) + bytes).max(size_of::<FILE_RENAME_INFO>());
    let mut storage = vec![0usize; size.div_ceil(size_of::<usize>())];
    let info = storage.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: storage is pointer-aligned and includes the entire variable-length
    // UTF-16 array. Zero initialization leaves RootDirectory null for the absolute path.
    unsafe {
        (*info).Anonymous.ReplaceIfExists = true;
        (*info).FileNameLength = (bytes - size_of::<u16>()) as u32;
        ptr::copy_nonoverlapping(
            name.as_ptr(),
            ptr::addr_of_mut!((*info).FileName).cast(),
            name.len(),
        );
    }
    storage
}

fn rename(file: &File, path: &Path) -> io::Result<()> {
    let mut storage = rename_info(path);
    // SAFETY: the complete FILE_RENAME_INFO and the file handle live through the call.
    let ok = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileRenameInfo,
            storage.as_mut_ptr().cast(),
            size_of_val(storage.as_slice()) as u32,
        )
    };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[test]
fn rename_keeps_a_terminator_even_when_the_name_fills_the_last_word() {
    for extra in 0..size_of::<usize>() / size_of::<u16>() {
        let path = PathBuf::from(format!(r"D:\游戏{}\localconfig.vdf", "a".repeat(extra)));
        let name = crate::model::wide(&path);
        let storage = rename_info(&path);
        let offset = offset_of!(FILE_RENAME_INFO, FileName);
        assert!(size_of_val(storage.as_slice()) >= offset + name.len() * size_of::<u16>());
        // SAFETY: the allocation size was checked above and the header is pointer-aligned.
        unsafe {
            let info = storage.as_ptr().cast::<FILE_RENAME_INFO>();
            assert_eq!(
                (*info).FileNameLength as usize,
                (name.len() - 1) * size_of::<u16>()
            );
            let first = ptr::addr_of!((*info).FileName).cast::<u16>();
            assert_eq!(std::slice::from_raw_parts(first, name.len()), name);
        }
    }
}

pub(super) struct Config {
    path: PathBuf,
    parents: Vec<File>,
    identity: Identity,
    bytes: Vec<u8>,
    pub text: String,
}

pub(super) fn path(steam: &Path, owner: u64) -> PathBuf {
    steam
        .join("userdata")
        .join((owner as u32).to_string())
        .join("config")
        .join("localconfig.vdf")
}

impl Config {
    pub fn open(steam: &Path, owner: u64, saved: &Path) -> Result<Self> {
        let path = path(steam, owner);
        ensure!(
            steam.is_absolute()
                && saved.is_absolute()
                && crate::model::same(saved, &path)
                && matches!(steam.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_) | Prefix::UNC(..)))
                && !steam.components().any(|c| c == Component::ParentDir),
            "Steam 启动选项路径无效。"
        );
        let chain: Vec<_> = path.ancestors().skip(1).collect();
        let mut parents = Vec::new();
        for dir in chain.into_iter().rev() {
            parents.push(open(dir, true)?.0);
        }
        let (mut file, identity) = open(&path, false)?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        let text = text(&bytes)?;
        Ok(Self {
            path,
            parents,
            identity,
            bytes,
            text,
        })
    }

    fn checked(&self) -> Result<File> {
        for dir in &self.parents {
            inspect(dir, true)?;
        }
        let (mut original, identity) = open(&self.path, false)?;
        let mut bytes = Vec::new();
        original.read_to_end(&mut bytes)?;
        ensure!(
            self.identity == identity && self.bytes == bytes,
            "Steam 设置在操作期间有变化，已保留原文件，请重试。"
        );
        Ok(original)
    }

    pub fn replace(&self, text: &str) -> Result<()> {
        if self.text == text {
            return Ok(());
        }
        let mut file = temporary(&self.path, &self.checked()?)?;
        let result = (|| {
            inspect(&file, false)?;
            file.write_all(&encode(&self.bytes, text))?;
            file.sync_all()?;
            for attempt in 0..=6 {
                inspect(&file, false)?;
                drop(self.checked()?);
                match rename(&file, &self.path) {
                    Ok(()) => return Ok(()),
                    Err(error)
                        if attempt < 6 && matches!(error.raw_os_error(), Some(32 | 33 | 1175)) =>
                    {
                        thread::sleep(Duration::from_millis(40 << attempt));
                    }
                    Err(error) => return Err(error.into()),
                }
            }
            bail!("无法替换 Steam 启动选项。")
        })();
        if result.is_err() {
            let info = FILE_DISPOSITION_INFO { DeleteFile: true };
            let ok = unsafe {
                SetFileInformationByHandle(
                    file.as_raw_handle(),
                    FileDispositionInfo,
                    ptr::addr_of!(info).cast(),
                    size_of_val(&info) as u32,
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error().into());
            }
        }
        result
    }
}

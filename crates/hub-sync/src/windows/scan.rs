//! Reads a folder with everything that is needed at once. The standard library leaves out the number that a file keeps
//! when it is renamed.

use std::{
    ffi::OsString,
    fs::{File, OpenOptions},
    io,
    os::windows::{
        ffi::OsStringExt,
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle},
    },
    path::{Path, PathBuf},
    time::SystemTime,
};

use cloud_filter::utility::FileTime;
use windows::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES, HANDLE},
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_BASIC_INFO,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_BOTH_DIR_INFO, FILE_ID_DESCRIPTOR,
        FILE_ID_DESCRIPTOR_0, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, FileBasicInfo, FileIdBothDirectoryInfo, FileIdBothDirectoryRestartInfo, FileIdType,
        GetFileInformationByHandle, GetFileInformationByHandleEx, GetFinalPathNameByHandleW, OpenFileById,
        VOLUME_NAME_DOS,
    },
    System::SystemServices::{IO_REPARSE_TAG_MOUNT_POINT, IO_REPARSE_TAG_SYMLINK},
};

use super::plain;

pub struct Seen {
    pub name: String,
    pub key: u64,
    pub attributes: u32,
    /// What kind of link it is, if it is one.
    pub reparse: u32,
    pub size: u64,
    pub modified: SystemTime,
    /// When anything about it changed the last time, in the count of Windows.
    pub changed: i64,
}

impl Seen {
    /// Whether all of the content is on this computer. Windows says so with every listing, also after somebody opened
    /// the file, which changes nothing else about it.
    pub fn is_whole(&self) -> bool {
        self.attributes & (FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0 | FILE_ATTRIBUTE_OFFLINE.0) == 0
    }
}

pub struct Facts {
    pub key: u64,
    pub changed: i64,
}

pub fn is_link(reparse: u32) -> bool {
    [IO_REPARSE_TAG_SYMLINK, IO_REPARSE_TAG_MOUNT_POINT].contains(&reparse)
}

pub fn facts(file: &File) -> io::Result<Facts> {
    let handle = HANDLE(file.as_raw_handle());
    let mut all = BY_HANDLE_FILE_INFORMATION::default();
    let mut basic = FILE_BASIC_INFO::default();
    // SAFETY: The handle is open, and the size is the one of what is filled in, which holds only numbers.
    #[allow(unsafe_code)]
    unsafe {
        GetFileInformationByHandle(handle, &mut all).map_err(plain)?;
        let size = size_of_val(&basic) as u32;
        GetFileInformationByHandleEx(handle, FileBasicInfo, (&raw mut basic).cast(), size).map_err(plain)?;
    }
    Ok(Facts { key: u64::from(all.nFileIndexHigh) << 32 | u64::from(all.nFileIndexLow), changed: basic.ChangeTime })
}

/// Where something is by now, on the disk that `folder` is on, by the number that it keeps for as long as it exists.
#[allow(unsafe_code)]
pub fn find(folder: &Path, key: u64) -> io::Result<Option<PathBuf>> {
    let mut options = OpenOptions::new();
    let folder = options.access_mode(FILE_READ_ATTRIBUTES.0).custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0).open(folder)?;
    let what = FILE_ID_DESCRIPTOR {
        dwSize: size_of::<FILE_ID_DESCRIPTOR>() as u32,
        Type: FileIdType,
        Anonymous: FILE_ID_DESCRIPTOR_0 { FileId: key as i64 },
    };
    // SAFETY: The handle of the folder is open, and the one that comes back belongs to nobody else.
    let it = unsafe {
        let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
        let flags = FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT;
        match OpenFileById(HANDLE(folder.as_raw_handle()), &what, FILE_READ_ATTRIBUTES.0, share, None, flags) {
            Ok(handle) => File::from_raw_handle(handle.0),
            // The second is what Windows says about a number that nothing has any more.
            Err(error)
                if [ERROR_FILE_NOT_FOUND, ERROR_INVALID_PARAMETER]
                    .map(|it| it.to_hresult())
                    .contains(&error.code()) =>
            {
                return Ok(None);
            }
            Err(error) => return Err(plain(error)),
        }
    };
    // Longer than any path can be.
    let mut path = vec![0; 1 << 15];
    // SAFETY: The handle is open, and Windows knows how much room there is.
    let length = unsafe { GetFinalPathNameByHandleW(HANDLE(it.as_raw_handle()), &mut path, VOLUME_NAME_DOS) } as usize;
    match path.get(..length) {
        Some(path) if length > 0 => Ok(Some(OsString::from_wide(path).into())),
        _ => Err(io::Error::last_os_error()),
    }
}

#[allow(unsafe_code)]
pub fn folder(path: &Path) -> io::Result<Vec<Seen>> {
    let mut options = OpenOptions::new();
    let folder = options.access_mode(FILE_LIST_DIRECTORY.0).custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0).open(path)?;
    let mut all = Vec::new();
    // Eight bytes each, because the entries have to begin at such a place.
    let mut buffer = vec![0u64; 8192];
    let mut class = FileIdBothDirectoryRestartInfo;
    loop {
        // SAFETY: The handle is open, and the size is the one of the buffer.
        let read = unsafe {
            let size = size_of_val(buffer.as_slice()) as u32;
            GetFileInformationByHandleEx(HANDLE(folder.as_raw_handle()), class, buffer.as_mut_ptr().cast(), size)
        };
        match read {
            Err(error) if error.code() == ERROR_NO_MORE_FILES.to_hresult() => return Ok(all),
            read => read.map_err(plain)?,
        }
        class = FileIdBothDirectoryInfo;
        let mut at = 0;
        loop {
            // SAFETY: Windows wrote an entry here, and says itself how long its name is and where the next one begins.
            let (entry, name) = unsafe {
                let entry = buffer.as_ptr().byte_add(at).cast::<FILE_ID_BOTH_DIR_INFO>();
                let name = (&raw const (*entry).FileName).cast::<u16>();
                (&*entry, std::slice::from_raw_parts(name, (*entry).FileNameLength as usize / 2))
            };
            match String::from_utf16(name) {
                Ok(name) if name == "." || name == ".." => {}
                Ok(name) => all.push(Seen {
                    name,
                    key: entry.FileId as u64,
                    attributes: entry.FileAttributes,
                    // Windows puts it there for want of a better place.
                    reparse: entry.EaSize,
                    size: entry.EndOfFile.max(0) as u64,
                    modified: FileTime::new(entry.LastWriteTime.max(0) as u64).into(),
                    changed: entry.ChangeTime,
                }),
                Err(_) => tracing::debug!("a name is not text, so it stays on this computer"),
            }
            if entry.NextEntryOffset == 0 {
                break;
            }
            at += entry.NextEntryOffset as usize;
        }
    }
}

//! Win32 handle checks. Keep paths, access tokens and security descriptors
//! under local control. Never grant the pipe to a whole local group.
use super::denied;
use std::ffi::{OsStr, c_void};
use std::fs::File;
use std::io;
use std::os::windows::{
    ffi::OsStrExt,
    fs::OpenOptionsExt,
    io::{AsRawHandle, FromRawHandle, OwnedHandle},
};
use std::path::{Path, PathBuf, Prefix};
use std::ptr::{addr_of_mut, null_mut};
use windows_sys::Win32::{
    Foundation::{HANDLE, INVALID_HANDLE_VALUE, LocalFree},
    Security::{
        ACCESS_ALLOWED_ACE, ACL,
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            GetSecurityInfo, SDDL_REVISION_1, SE_FILE_OBJECT,
        },
        DACL_SECURITY_INFORMATION, EqualSid, GetAce, GetTokenInformation, INHERIT_ONLY_ACE,
        IsWellKnownSid, OWNER_SECURITY_INFORMATION, PSID, SECURITY_ATTRIBUTES,
        SECURITY_MAX_SID_SIZE, TOKEN_QUERY, TOKEN_USER, TokenUser, WinBuiltinAdministratorsSid,
        WinCreatorOwnerSid, WinLocalSystemSid,
    },
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, CREATE_NEW, CreateDirectoryW, CreateFileW,
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_WRITE, FILE_ID_INFO,
        FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, FileIdInfo, GetDriveTypeW,
        GetFileInformationByHandle, GetFileInformationByHandleEx, MOVEFILE_WRITE_THROUGH,
        MoveFileExW, READ_CONTROL,
    },
    System::{
        SystemServices::{ACCESS_ALLOWED_ACE_TYPE, ACCESS_DENIED_ACE_TYPE},
        Threading::{GetCurrentProcess, OpenProcessToken},
        WindowsProgramming::{DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE},
    },
};

fn wide(s: &OsStr) -> io::Result<Vec<u16>> {
    let mut name: Vec<_> = s.encode_wide().collect();
    if name.contains(&0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    name.push(0);
    Ok(name)
}

// GetSecurityInfo and both SDDL conversions return LocalAlloc buffers.
struct Local(*mut c_void);
impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: this wrapper owns the allocation returned by Windows.
        unsafe {
            LocalFree(self.0);
        }
    }
}

fn user_sid<T>(token: HANDLE, use_sid: impl FnOnce(PSID) -> io::Result<T>) -> io::Result<T> {
    // TOKEN_USER points into the same allocation. Do not move the buffer or
    // retain pointers to it outside the callback.
    #[repr(C)]
    struct User {
        data: TOKEN_USER,
        sid: [u8; SECURITY_MAX_SID_SIZE as usize],
    }
    let mut user = User {
        data: TOKEN_USER::default(),
        sid: [0; SECURITY_MAX_SID_SIZE as usize],
    };
    let mut size = 0;
    // SAFETY: the aligned output includes space for a maximum-length SID.
    if unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            (&mut user as *mut User).cast(),
            size_of::<User>() as u32,
            &mut size,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    use_sid(user.data.User.Sid)
}

fn current_sid<T>(use_sid: impl FnOnce(PSID) -> io::Result<T>) -> io::Result<T> {
    let mut handle = null_mut();
    // SAFETY: on success the API returns a new process token handle.
    let token = unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut handle) == 0 {
            return Err(io::Error::last_os_error());
        }
        OwnedHandle::from_raw_handle(handle)
    };
    user_sid(token.as_raw_handle(), use_sid)
}

pub fn verify_token(token: HANDLE) -> io::Result<()> {
    current_sid(|owner| {
        user_sid(token, |client| {
            // SAFETY: both token buffers remain alive for the comparison.
            if unsafe { EqualSid(owner, client) } == 0 {
                return Err(denied());
            }
            Ok(())
        })
    })
}

/// Attributes borrow the descriptor for the lifetime of a single create call.
pub struct Security {
    attrs: SECURITY_ATTRIBUTES,
    _descriptor: Local,
}

impl Security {
    pub fn as_mut_ptr(&mut self) -> *mut c_void {
        addr_of_mut!(self.attrs).cast()
    }
}

pub fn private_security(inherit: bool) -> io::Result<Security> {
    // SAFETY: Windows returns a terminated SID string and a self-relative
    // descriptor. Each allocation is freed only after its last use.
    current_sid(|sid| unsafe {
        let mut text = null_mut();
        if ConvertSidToStringSidW(sid, &mut text) == 0 {
            return Err(io::Error::last_os_error());
        }
        let _text = Local(text.cast());
        let mut len = 0;
        while *text.add(len) != 0 {
            len += 1;
        }
        let id = String::from_utf16(std::slice::from_raw_parts(text, len)).map_err(|_| denied())?;
        let flags = if inherit { "OICI" } else { "" };
        let sddl = wide(OsStr::new(&format!("O:{id}D:P(A;{flags};FA;;;{id})")))?;
        let mut descriptor = null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(Security {
            attrs: SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor,
                bInheritHandle: 0,
            },
            _descriptor: Local(descriptor),
        })
    })
}

pub fn verify_owner(handle: HANDLE) -> io::Result<()> {
    check_access(handle, false)
}

fn check_access(handle: HANDLE, file: bool) -> io::Result<()> {
    let mut owner = null_mut();
    let mut acl: *mut ACL = null_mut();
    let mut descriptor = null_mut();
    // SAFETY: GetSecurityInfo validates the handle and returns pointers into
    // one descriptor. The guard keeps its owner SID and ACL live throughout.
    let code = unsafe {
        GetSecurityInfo(
            handle,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            &mut acl,
            null_mut(),
            &mut descriptor,
        )
    };
    if code != 0 {
        return Err(io::Error::from_raw_os_error(code as i32));
    }
    let _guard = Local(descriptor);
    if owner.is_null() || acl.is_null() {
        return Err(denied());
    }
    // SAFETY: GetAce bounds-checks each index. Only basic allow entries
    // carry a SID at SidStart. Reject unsupported ACL shapes.
    current_sid(|sid| unsafe {
        let admin = |s| IsWellKnownSid(s, WinBuiltinAdministratorsSid) != 0;
        // Elevated processes can create files owned by Administrators.
        // Named pipes always require the exact user as owner and grantee.
        if EqualSid(owner, sid) == 0 && !(file && admin(owner)) {
            return Err(denied());
        }
        let mut granted = false;
        for i in 0..(*acl).AceCount {
            let mut raw = null_mut();
            if GetAce(acl, i.into(), &mut raw) == 0 {
                return Err(io::Error::last_os_error());
            }
            let ace = raw.cast::<ACCESS_ALLOWED_ACE>();
            match u32::from((*ace).Header.AceType) {
                ACCESS_DENIED_ACE_TYPE => continue,
                ACCESS_ALLOWED_ACE_TYPE => (),
                _ => return Err(denied()),
            }
            let who = addr_of_mut!((*ace).SidStart).cast();
            let children_only = u32::from((*ace).Header.AceFlags) & INHERIT_ONLY_ACE != 0;
            if EqualSid(who, sid) != 0 {
                granted |= !children_only;
            } else if !file
                || !(admin(who)
                    || IsWellKnownSid(who, WinLocalSystemSid) != 0
                    || (children_only && IsWellKnownSid(who, WinCreatorOwnerSid) != 0))
            {
                return Err(denied());
            }
        }
        if !granted {
            return Err(denied());
        }
        Ok(())
    })
}

// A local named pipe cannot coordinate owners on different machines. Reject
// UNC paths, device namespaces and mapped drives before touching the store.
pub fn local_path(path: &Path) -> io::Result<()> {
    local_drive(&std::path::absolute(path)?).map(|_| ())
}

fn local_drive(absolute: &Path) -> io::Result<u8> {
    let unsupported = || io::Error::new(io::ErrorKind::InvalidInput, "expected a local drive path");
    let Some(std::path::Component::Prefix(prefix)) = absolute.components().next() else {
        return Err(unsupported());
    };
    let drive = match prefix.kind() {
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => letter,
        _ => return Err(unsupported()),
    };
    let root = [u16::from(drive), b':' as u16, b'\\' as u16, 0];
    // SAFETY: root is a terminated drive root with a trailing separator.
    match unsafe { GetDriveTypeW(root.as_ptr()) } {
        DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_RAMDISK => Ok(drive),
        _ => Err(unsupported()),
    }
}

pub(crate) fn create_dir(path: &Path) -> io::Result<()> {
    local_path(path)?;
    let name = wide(path.as_os_str())?;
    let security = private_security(true)?;
    // SAFETY: path and security descriptor outlive the call.
    if unsafe { CreateDirectoryW(name.as_ptr(), &security.attrs) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(crate) fn create_file(path: &Path) -> io::Result<File> {
    let name = wide(path.as_os_str())?;
    let security = private_security(false)?;
    // SAFETY: arguments stay live until the call returns. CREATE_NEW cannot
    // overwrite a competing file. File takes ownership on success.
    unsafe {
        let handle = CreateFileW(
            name.as_ptr(),
            FILE_GENERIC_WRITE,
            0,
            &security.attrs,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        Ok(File::from_raw_handle(handle))
    }
}

fn checked(file: &File, directory: bool) -> io::Result<u64> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the borrowed file handle and output live for the call.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0) != directory
        || (!directory && info.nNumberOfLinks != 1)
    {
        return Err(denied());
    }
    check_access(file.as_raw_handle(), true)?;
    Ok((u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow))
}

fn inspect(path: &Path) -> io::Result<File> {
    File::options()
        .access_mode(READ_CONTROL | FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
}

pub(crate) fn check_dir(path: &Path) -> io::Result<()> {
    local_path(path)?;
    checked(&inspect(path)?, true).map(|_| ())
}

pub(crate) fn regular_size(path: &Path) -> io::Result<u64> {
    checked(&inspect(path)?, false)
}

pub(crate) fn lock_file(dir: &Path, create: bool) -> io::Result<File> {
    check_dir(dir)?;
    let file = File::options()
        .read(true)
        .write(create)
        .create(create)
        .truncate(false)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(dir.join("owner.lock"))?;
    checked(&file, false)?;
    Ok(file)
}

pub fn pipe_name(dir: &Path) -> io::Result<String> {
    local_path(dir)?;
    let file = inspect(dir)?;
    checked(&file, true)?;
    let mut info = FILE_ID_INFO::default();
    // SAFETY: the output type and buffer size match FileIdInfo.
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            (&mut info as *mut FILE_ID_INFO).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let mut hash = blake3::Hasher::new();
    hash.update(&info.VolumeSerialNumber.to_le_bytes())
        .update(&info.FileId.Identifier);
    Ok(format!(r"\\.\pipe\palimpsest-{}", hash.finalize().to_hex()))
}

pub(crate) fn publish(source: &Path, destination: &Path) -> io::Result<()> {
    let from = wide(source.as_os_str())?;
    let to = wide(destination.as_os_str())?;
    // SAFETY: both paths are terminated. No replace or cross-volume copy flag.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(crate) fn database_path(dir: &Path) -> io::Result<PathBuf> {
    // SQLite takes a UTF-8 drive path. An extended prefix is not a URI authority.
    let canonical = dir.canonicalize()?;
    let drive = local_drive(&canonical)?;
    let mut path = PathBuf::from(format!("{}:", drive as char));
    for part in canonical.components().skip(1) {
        if part.as_os_str().to_string_lossy().ends_with([' ', '.']) {
            return Err(denied());
        }
        path.push(part);
    }
    Ok(path.join("memory.db"))
}

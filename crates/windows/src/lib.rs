//! Small Win32 boundary for owner-only storage. Refuse weak existing ACLs
//! instead of rewriting permissions on somebody else's file or directory.
#![cfg(windows)]

use std::{
    ffi::{OsStr, c_void},
    fs::{File, OpenOptions},
    io::{self, Error, Result},
    os::windows::{
        ffi::OsStrExt,
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::{addr_of, null_mut},
};
use windows_sys::Win32::{
    Foundation::{INVALID_HANDLE_VALUE, LocalFree},
    Security::{Authorization::*, *},
    Storage::FileSystem::*,
    System::{
        SystemServices::ACCESS_ALLOWED_ACE_TYPE,
        Threading::{GetCurrentProcess, OpenProcessToken},
    },
};

pub const NO_FOLLOW: u32 = FILE_FLAG_OPEN_REPARSE_POINT;
pub const NO_WINDOW: u32 = 0x0800_0000; // CREATE_NO_WINDOW
fn denied() -> Error {
    Error::new(
        io::ErrorKind::PermissionDenied,
        "expected a private, single-owner Windows object",
    )
}
fn wide(s: &OsStr) -> Result<Vec<u16>> {
    let mut s: Vec<_> = s.encode_wide().collect();
    if s.contains(&0) {
        return Err(Error::from(io::ErrorKind::InvalidInput));
    }
    s.push(0);
    Ok(s)
}
fn check(success: i32) -> Result<()> {
    if success == 0 {
        Err(Error::last_os_error())
    } else {
        Ok(())
    }
}
// Only for descriptors and strings returned by LocalAlloc-based Win32 APIs.
struct Local(*mut c_void);
impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: Local owns exactly one API allocation.
        unsafe {
            LocalFree(self.0);
        }
    }
}
fn with_sid<T>(f: impl FnOnce(PSID) -> Result<T>) -> Result<T> {
    let mut handle = null_mut();
    // SAFETY: OpenProcessToken initializes handle on success. OwnedHandle
    // closes it. The SID in TOKEN_USER points into this aligned buffer and
    // is consumed by f before the buffer goes out of scope.
    unsafe {
        check(OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY,
            &mut handle,
        ))?;
        let token = OwnedHandle::from_raw_handle(handle);
        let mut data = [0usize; 64];
        let mut size = 0;
        check(GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            data.as_mut_ptr().cast(),
            size_of_val(&data) as u32,
            &mut size,
        ))?;
        let user = &*data.as_ptr().cast::<TOKEN_USER>();
        f(user.User.Sid)
    }
}
fn user() -> Result<String> {
    with_sid(|sid| {
        let mut raw = null_mut();
        // SAFETY: ConvertSid returns a NUL-terminated LocalAlloc string.
        unsafe {
            check(ConvertSidToStringSidW(sid, &mut raw))?;
            let _guard = Local(raw.cast());
            let mut n = 0;
            while *raw.add(n) != 0 {
                n += 1;
            }
            String::from_utf16(std::slice::from_raw_parts(raw, n)).map_err(|_| denied())
        }
    })
}

/// The descriptor is protected from parent inheritance. Only the process
/// user can access it. Directory children inherit the same restriction.
pub fn with_private_attributes<T>(
    directory: bool,
    create: impl FnOnce(*mut c_void) -> Result<T>,
) -> Result<T> {
    let sid = user()?;
    let inherit = if directory { "OICI" } else { "" };
    let sddl = wide(OsStr::new(&format!("O:{sid}D:P(A;{inherit};FA;;;{sid})")))?;
    let mut sd = null_mut();
    // SAFETY: sddl is NUL terminated and the descriptor remains live for
    // the synchronous create call. Handles are never inheritable.
    unsafe {
        check(ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            null_mut(),
        ))?;
    }
    let _guard = Local(sd);
    let mut attrs = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd,
        bInheritHandle: 0,
    };
    create((&mut attrs as *mut SECURITY_ATTRIBUTES).cast())
}

pub fn check_owner(object: &impl AsRawHandle) -> Result<()> {
    let mut owner = null_mut();
    let mut acl = null_mut();
    let mut descriptor = null_mut();
    // SAFETY: the borrowed handle outlives inspection. GetSecurityInfo
    // returns owner and ACL pointers into one owned security descriptor.
    let error = unsafe {
        GetSecurityInfo(
            object.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            &mut acl,
            null_mut(),
            &mut descriptor,
        )
    };
    if error != 0 {
        return Err(Error::from_raw_os_error(error as i32));
    }
    let _guard = Local(descriptor);
    with_sid(|sid| {
        // SAFETY: validate the ACL and the ACE type and size before using
        // its embedded SID. The descriptor is never mutated or retained.
        unsafe {
            if owner.is_null()
                || EqualSid(owner, sid) == 0
                || acl.is_null()
                || IsValidAcl(acl) == 0
                || (*acl).AceCount != 1
            {
                return Err(denied());
            }
            let mut raw = null_mut();
            check(GetAce(acl, 0, &mut raw))?;
            let header = &*raw.cast::<ACE_HEADER>();
            if header.AceType as u32 != ACCESS_ALLOWED_ACE_TYPE
                || header.AceFlags as u32 & INHERIT_ONLY_ACE != 0
                || usize::from(header.AceSize)
                    != std::mem::offset_of!(ACCESS_ALLOWED_ACE, SidStart)
                        + GetLengthSid(sid) as usize
            {
                return Err(denied());
            }
            let permitted = addr_of!((*raw.cast::<ACCESS_ALLOWED_ACE>()).SidStart)
                .cast_mut()
                .cast();
            if IsValidSid(permitted) == 0
                || GetLengthSid(permitted) != GetLengthSid(sid)
                || EqualSid(permitted, sid) == 0
            {
                return Err(denied());
            }
        }
        Ok(())
    })
}

pub fn create_dir(path: &Path) -> Result<()> {
    let wide_path = wide(path.as_os_str())?;
    with_private_attributes(true, |attributes| {
        // SAFETY: path and security attributes are live throughout creation.
        check(unsafe { CreateDirectoryW(wide_path.as_ptr(), attributes.cast()) })
    })?;
    check_private(path, true)
}

/// Exclusive creation for secrets, including exports outside the profile.
/// Filesystems which silently discard ACLs fail verification before any write.
pub fn create_file(path: &Path) -> Result<File> {
    let path = wide(path.as_os_str())?;
    with_private_attributes(false, |attrs| {
        // SAFETY: NUL terminated path and live attributes. The successful
        // file handle is transferred to File exactly once.
        let h = unsafe {
            CreateFileW(
                path.as_ptr(),
                FILE_GENERIC_READ | FILE_GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                attrs.cast(),
                CREATE_NEW,
                NO_FOLLOW,
                null_mut(),
            )
        };
        if h == INVALID_HANDLE_VALUE {
            return Err(Error::last_os_error());
        }
        let file = unsafe { File::from_raw_handle(h) };
        check_file(&file, false)?;
        Ok(file)
    })
}

pub fn check_file(file: &File, directory: bool) -> Result<()> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: file remains open and info has the required layout.
    check(unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) })?;
    if (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0) != directory
        || info.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DEVICE) != 0
        || (!directory && (info.nNumberOfLinks != 1 || !file.metadata()?.is_file()))
    {
        return Err(denied());
    }
    check_owner(file)
}
pub fn check_private(path: &Path, directory: bool) -> Result<()> {
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES | READ_CONTROL)
        .custom_flags(NO_FOLLOW | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    check_file(&file, directory)
}
pub fn read_private(path: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(NO_FOLLOW)
        .open(path)?;
    check_file(&file, false)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_creation_checks_handle_and_rejects_replacement() -> Result<()> {
        let root = tempfile::tempdir()?;
        let dir = root.path().join("private");
        create_dir(&dir)?;
        assert!(create_dir(&dir).is_err());
        let lock = dir.join("daemon.lock");
        drop(open_lock(&lock)?);
        check_private(&lock, false)?;
        drop(open_lock(&lock)?);
        let file = dir.join("secret");
        drop(create_file(&file)?);
        assert!(create_file(&file).is_err());
        read_private(&file)?;
        assert!(check_private(&dir, false).is_err());
        std::fs::hard_link(&file, root.path().join("alias"))?;
        assert!(read_private(&file).is_err());
        Ok(())
    }
}
use windows_sys::Win32::{
    System::{
        Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
        SystemInformation::GetTickCount,
    },
    UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
};

pub fn available_bytes(dir: &Path) -> Result<u64> {
    let path = wide(dir.as_os_str())?;
    let mut available = 0;
    // SAFETY: the directory and user-specific quota output are valid.
    check(unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut available, null_mut(), null_mut()) })?;
    Ok(available)
}

pub fn ac_power() -> Option<bool> {
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: the API writes into a properly sized status structure.
    check(unsafe { GetSystemPowerStatus(&mut status) }).ok()?;
    match status.ACLineStatus {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

pub fn idle_seconds() -> Option<u64> {
    let mut input = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: the API uses cbSize. Both counters have the same 32-bit origin.
    unsafe {
        check(GetLastInputInfo(&mut input)).ok()?;
        let ms = GetTickCount().wrapping_sub(input.dwTime);
        (ms <= i32::MAX as u32).then_some(u64::from(ms) / 1000)
    }
}
pub fn open_lock(path: &Path) -> Result<File> {
    // Elevated processes can otherwise create files owned by the local
    // Administrators group. Never repair or truncate an existing lock.
    match create_file(path) {
        Ok(file) => return Ok(file),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(NO_FOLLOW)
        .open(path)?;
    check_file(&file, false)?;
    Ok(file)
}

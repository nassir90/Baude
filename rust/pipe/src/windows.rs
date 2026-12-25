//! Windows: who the daemon's named pipe belongs to. The pipe is named by the user's SID, only that user (and
//! SYSTEM) may open it, and a client checks that whoever made the pipe it opened is the same user, so another
//! user can't read the daemon's traffic or squat its name first and receive a client's prompts.

use std::{ffi::c_void, io, ptr};

use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, LocalFree},
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            GetSecurityInfo, SDDL_REVISION_1, SE_KERNEL_OBJECT,
        },
        EqualSid, GetTokenInformation, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
        SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
    },
    System::Threading::{
        GetCurrentProcess, GetExitCodeProcess, OpenProcess, OpenProcessToken,
        PROCESS_QUERY_LIMITED_INFORMATION,
    },
};

const STILL_ACTIVE: u32 = 259;

/// This process's user: its token's TOKEN_USER, kept in a buffer the SID points into.
struct Me {
    buffer: Vec<u8>,
}

impl Me {
    fn get() -> io::Result<Self> {
        unsafe {
            let mut token: HANDLE = ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut len = 0u32;
            GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut len);
            let mut buffer = vec![0u8; len as usize];
            let ok =
                GetTokenInformation(token, TokenUser, buffer.as_mut_ptr().cast(), len, &mut len);
            CloseHandle(token);
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Self { buffer })
        }
    }

    fn sid(&self) -> *mut c_void {
        unsafe { (*self.buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid }
    }
}

/// This user's SID as text (S-1-5-21-…), what the pipe's name and its access are made from.
pub fn user_sid() -> io::Result<String> {
    let me = Me::get()?;
    unsafe {
        let mut text: *mut u16 = ptr::null_mut();
        if ConvertSidToStringSidW(me.sid(), &mut text) == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut n = 0;
        while *text.add(n) != 0 {
            n += 1;
        }
        let out = String::from_utf16_lossy(std::slice::from_raw_parts(text, n));
        LocalFree(text.cast());
        Ok(out)
    }
}

/// Security attributes letting only this user and SYSTEM open a pipe; the descriptor freed as it's dropped.
pub struct OnlyMe {
    descriptor: PSECURITY_DESCRIPTOR,
    pub attributes: SECURITY_ATTRIBUTES,
}

// (the descriptor is read-only once made, and only handed to CreateNamedPipe)
unsafe impl Send for OnlyMe {}
unsafe impl Sync for OnlyMe {}

impl OnlyMe {
    pub fn new() -> io::Result<Self> {
        let sid = user_sid()?;
        // (this user's own, even as an administrator, whose things are the Administrators' unless said: owned_by_me.
        // Protected DACL: full access for this user and SYSTEM, no one else, nothing inherited)
        let sddl: Vec<u16> = format!("O:{sid}D:P(A;;GA;;;{sid})(A;;GA;;;SY)\0")
            .encode_utf16()
            .collect();
        let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            descriptor,
            attributes: SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor,
                bInheritHandle: 0,
            },
        })
    }

    pub fn as_ptr(&self) -> *mut c_void {
        (&self.attributes as *const SECURITY_ATTRIBUTES)
            .cast_mut()
            .cast()
    }
}

impl Drop for OnlyMe {
    fn drop(&mut self) {
        unsafe { LocalFree(self.descriptor.cast()) };
    }
}

/// Whether the kernel object (a pipe a client opened) was made by this user: a pipe another user
/// made under our name first isn't ours.
pub fn owned_by_me(object: &impl std::os::windows::io::AsRawHandle) -> io::Result<bool> {
    let handle: HANDLE = object.as_raw_handle();
    let me = Me::get()?;
    unsafe {
        let mut owner: *mut c_void = ptr::null_mut();
        let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
        let got = GetSecurityInfo(
            handle,
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            &mut descriptor,
        );
        if got != 0 {
            return Err(io::Error::from_raw_os_error(got as i32));
        }
        let same = EqualSid(owner, me.sid()) != 0;
        LocalFree(descriptor.cast());
        Ok(same)
    }
}

/// Whether process pid is still running (no tasklist spawned for it).
pub fn pid_alive(pid: u32) -> bool {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            // (access denied means it's there, as kill(pid, 0)'s EPERM does on Unix)
            return io::Error::last_os_error().raw_os_error() == Some(5);
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(process, &mut code);
        CloseHandle(process);
        ok != 0 && code == STILL_ACTIVE
    }
}

//! The named pipe between the command line and the tray: one per user and logon session,
//! which only that user can create, open or serve (ADR 0024). The checks follow Tailscale's
//! `safesocket/pipe_windows.go`:
//! https://github.com/tailscale/tailscale/blob/af9bfa07c3425b144330f6fa61bc0221f930dd95/safesocket/pipe_windows.go

use std::{
    ffi::c_void,
    fs::File,
    io,
    os::windows::io::FromRawHandle,
    path::PathBuf,
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, GENERIC_READ,
        GENERIC_WRITE, GetLastError, HANDLE, INVALID_HANDLE_VALUE, LocalFree,
    },
    Security::{
        ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, Authorization::*, DACL_SECURITY_INFORMATION, EqualSid,
        GetAce, GetTokenInformation, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
        SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
    },
    Storage::FileSystem::{
        CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
        SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
    },
    System::{
        Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeServerProcessId, PIPE_READMODE_BYTE,
            PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
            WaitNamedPipeW,
        },
        RemoteDesktop::ProcessIdToSessionId,
        Threading::{
            GetCurrentProcess, GetCurrentProcessId, OpenProcess, OpenProcessToken,
            PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
        },
    },
};

const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// This user's SID, as a string and as the token's buffer that holds it.
struct Me {
    token_user: Vec<u64>,
    sid_string: String,
}

impl Me {
    fn get() -> io::Result<Me> {
        unsafe {
            let mut token: HANDLE = null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut len = 0u32;
            GetTokenInformation(token, TokenUser, null_mut(), 0, &mut len);
            let mut buf = vec![0u64; (len as usize).div_ceil(8)];
            let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), len, &mut len);
            CloseHandle(token);
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            let sid = (*(buf.as_ptr() as *const TOKEN_USER)).User.Sid;
            let mut s: *mut u16 = null_mut();
            if ConvertSidToStringSidW(sid, &mut s) == 0 {
                return Err(io::Error::last_os_error());
            }
            let len = (0..).take_while(|&i| *s.add(i) != 0).count();
            let sid_string = String::from_utf16_lossy(std::slice::from_raw_parts(s, len));
            LocalFree(s.cast());
            Ok(Me {
                token_user: buf,
                sid_string,
            })
        }
    }

    fn sid(&self) -> PSID {
        unsafe { (*(self.token_user.as_ptr() as *const TOKEN_USER)).User.Sid }
    }
}

/// `\\.\pipe\blinkengraphs-<SID>-<session>`. Pipe names are machine-wide, so the user and the
/// logon session go in the name, as the tray's single-instance lock is per session.
pub fn name() -> io::Result<String> {
    let me = Me::get()?;
    let mut session = 0u32;
    unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) };
    Ok(format!(
        r"\\.\pipe\blinkengraphs-{}-{session}",
        me.sid_string
    ))
}

/// Serves the pipe on this thread, forever, handing each connection to `handle` on its own
/// thread. Errors when the pipe can't be created, as when another process holds the name;
/// later failures go to `log` and are retried.
pub fn serve(
    handle: impl Fn(File) + Send + Sync + Clone + 'static,
    log: impl Fn(&str),
) -> io::Result<()> {
    let me = Me::get()?;
    let name = wide(&name()?);
    // Owned by this user, who alone may open it or create more instances (GW includes
    // FILE_CREATE_PIPE_INSTANCE). P: no inherited entries.
    let sddl = wide(&format!("O:{0}D:P(A;;GRGW;;;{0})", me.sid_string));
    let mut sd: PSECURITY_DESCRIPTOR = null_mut();
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), 1, &mut sd, null_mut())
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let sa = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd,
        bInheritHandle: 0,
    };
    let create = |first: bool| -> io::Result<HANDLE> {
        // The first instance must be new: if the name exists, someone else serves it.
        let flags = PIPE_ACCESS_DUPLEX
            | if first {
                FILE_FLAG_FIRST_PIPE_INSTANCE
            } else {
                0
            };
        let h = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                flags,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                64 * 1024,
                64 * 1024,
                0,
                &sa,
            )
        };
        if h == INVALID_HANDLE_VALUE {
            Err(io::Error::last_os_error())
        } else {
            Ok(h)
        }
    };
    // The first instance holds the name for as long as the tray runs. Connecting a client of
    // our own to it keeps real clients off it, so they always reach an instance below. This is
    // go-winio's approach: https://github.com/microsoft/go-winio/blob/main/pipe.go
    let _first = create(true)?;
    let _holder = unsafe {
        CreateFileW(
            name.as_ptr(),
            GENERIC_READ,
            0,
            null(),
            OPEN_EXISTING,
            SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
            null_mut(),
        )
    };
    if _holder == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    loop {
        let h = match create(false) {
            Ok(h) => h,
            Err(e) => {
                log(&format!("creating a pipe instance: {e}"));
                thread::sleep(Duration::from_secs(1));
                continue;
            }
        };
        let connected = unsafe { ConnectNamedPipe(h, null_mut()) } != 0
            || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
        if !connected {
            log(&format!(
                "accepting a client: {}",
                io::Error::last_os_error()
            ));
            unsafe { CloseHandle(h) };
            continue;
        }
        let file = unsafe { File::from_raw_handle(h as _) };
        let handle = handle.clone();
        thread::spawn(move || handle(file));
    }
}

/// Why no tray answered.
#[derive(Debug)]
pub enum ConnectError {
    /// Nothing serves the pipe.
    NotRunning,
    /// Something serves it that may not be this user's tray.
    Untrusted(String),
    Io(io::Error),
}

impl std::fmt::Display for ConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConnectError::NotRunning => write!(f, "the tray is not running"),
            ConnectError::Untrusted(why) => write!(f, "refusing to talk to the pipe: {why}"),
            ConnectError::Io(e) => write!(f, "{e}"),
        }
    }
}

/// A connection to the tray, and which program serves it.
pub struct Conn {
    pub file: File,
    pub server_pid: u32,
    pub server_exe: Option<PathBuf>,
}

/// Opens the pipe, waiting up to `wait` while every instance is busy, and checks that only
/// this user can be serving it.
pub fn connect(wait: Duration) -> Result<Conn, ConnectError> {
    let me = Me::get().map_err(ConnectError::Io)?;
    let name = wide(&name().map_err(ConnectError::Io)?);
    let deadline = Instant::now() + wait;
    let h = loop {
        // Identification only: the tray may learn who we are, not act as us.
        let h = unsafe {
            CreateFileW(
                name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                null(),
                OPEN_EXISTING,
                SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                null_mut(),
            )
        };
        if h != INVALID_HANDLE_VALUE {
            break h;
        }
        match unsafe { GetLastError() } {
            ERROR_FILE_NOT_FOUND => return Err(ConnectError::NotRunning),
            ERROR_PIPE_BUSY if Instant::now() < deadline => unsafe {
                WaitNamedPipeW(name.as_ptr(), 500);
            },
            _ => return Err(ConnectError::Io(io::Error::last_os_error())),
        }
    };
    let file = unsafe { File::from_raw_handle(h as _) };
    if let Err(why) = exclusive_to(&me, h) {
        return Err(ConnectError::Untrusted(why));
    }
    let mut server_pid = 0u32;
    unsafe { GetNamedPipeServerProcessId(h, &mut server_pid) };
    Ok(Conn {
        file,
        server_pid,
        server_exe: image(server_pid),
    })
}

/// Whether the pipe is owned by this user and grants access to no one else. Only the owner,
/// or an administrator, can set the owner; and creating another instance needs write access,
/// so no other user can be the one answering.
fn exclusive_to(me: &Me, h: HANDLE) -> Result<(), String> {
    let mut owner: PSID = null_mut();
    let mut dacl: *mut ACL = null_mut();
    let mut sd: PSECURITY_DESCRIPTOR = null_mut();
    let rc = unsafe {
        GetSecurityInfo(
            h,
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            &mut dacl,
            null_mut(),
            &mut sd,
        )
    };
    if rc != 0 {
        return Err(format!("reading its security descriptor failed ({rc})"));
    }
    let result = (|| {
        if owner.is_null() || unsafe { EqualSid(owner, me.sid()) } == 0 {
            return Err("another user owns it".to_string());
        }
        let Some(acl) = (unsafe { dacl.as_ref() }) else {
            return Err("it has no DACL, so anyone may serve it".to_string());
        };
        for i in 0..acl.AceCount as u32 {
            let mut ace: *mut c_void = null_mut();
            if unsafe { GetAce(dacl, i, &mut ace) } == 0 {
                return Err("its DACL is unreadable".to_string());
            }
            let header = unsafe { &*(ace as *const ACE_HEADER) };
            if header.AceType != ACCESS_ALLOWED_ACE_TYPE {
                continue;
            }
            let allowed = ace as *const ACCESS_ALLOWED_ACE;
            let sid = unsafe { &(*allowed).SidStart } as *const u32 as PSID;
            if unsafe { EqualSid(sid, me.sid()) } == 0 {
                return Err("it grants access to another user".to_string());
            }
        }
        Ok(())
    })();
    unsafe { LocalFree(sd) };
    result
}

/// The full path of a process's executable.
pub fn image(pid: u32) -> Option<PathBuf> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if p.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len);
        CloseHandle(p);
        (ok != 0).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])))
    }
}

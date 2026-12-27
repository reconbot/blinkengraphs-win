//! Downloading an [`Offer`], checking it, and handing it to Windows Installer (ADR 0028).

use crate::{Checked, Offer, Ports, Step, hex, msi_version};
use std::{
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    time::Duration,
};
use windows_sys::Win32::System::ApplicationInstallationAndServicing::*;

/// `DisableUpdates`, a non-zero DWORD under `SOFTWARE\Policies\blinkengraphs`, in HKLM (the
/// installer's `UPDATES=0`, or a machine policy) or HKCU (a user policy).
/// https://learn.microsoft.com/windows/win32/api/winreg/nf-winreg-reggetvaluew
pub fn policy() -> bool {
    use windows_sys::Win32::System::Registry::*;
    let key = wide("SOFTWARE\\Policies\\blinkengraphs");
    let name = wide("DisableUpdates");
    [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER]
        .into_iter()
        .any(|root| {
            let (mut v, mut n) = (0u32, 4u32);
            let r = unsafe {
                RegGetValueW(
                    root,
                    key.as_ptr(),
                    name.as_ptr(),
                    RRF_RT_REG_DWORD,
                    null_mut(),
                    (&raw mut v).cast(),
                    &mut n,
                )
            };
            r == 0 && v != 0
        })
}

/// The release list, then the newest release to offer.
pub fn check(current: &str, prereleases: bool) -> Result<Option<Offer>, String> {
    let body = fetch(
        crate::RELEASES,
        4 << 20,
        Duration::from_secs(30),
        &mut |_| true,
    )?;
    let json = String::from_utf8(body).map_err(|_| "the release list isn't text".to_string())?;
    crate::pick(&json, current, prereleases, crate::arch())
}

/// Downloads `offer` into [`crate::dir`] and checks it. Returns the MSI's path only if every
/// check passes: the digest GitHub published for it, a valid Authenticode signature by the same
/// publisher and root as this program's own, and the version the release names.
/// `step` hears each [`Step::Downloading`] then [`Step::Verifying`]; returning false cancels
/// the download, which then leaves nothing on disk.
pub fn download(offer: &Offer, step: &mut dyn FnMut(Step) -> bool) -> Result<PathBuf, String> {
    let mine = signer(&std::env::current_exe().map_err(|e| e.to_string())?).map_err(|e| {
        format!("this copy of blinkengraphs isn't signed ({e}), so it can't check who signed an update; install it from {}", offer.page)
    })?;
    let size = offer.size;
    let bytes = fetch(&offer.url, size + 1, Duration::from_secs(300), &mut |got| {
        step(Step::Downloading { got, size })
    })?;
    if !step(Step::Verifying) {
        return Err("cancelled".into());
    }
    if bytes.len() as u64 != offer.size {
        return Err(format!(
            "{} is {} bytes; the release says {}",
            offer.msi,
            bytes.len(),
            offer.size
        ));
    }
    let got = hex(&sha256(&bytes)?);
    if got != offer.sha256 {
        return Err(format!(
            "{} has SHA-256 {got}; the release says {}",
            offer.msi, offer.sha256
        ));
    }
    let dir = crate::dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    // Earlier downloads are never needed again.
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            if e.path().extension().is_some_and(|x| x == "msi") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let path = dir.join(&offer.msi);
    std::fs::write(&path, &bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let checked = (|| {
        let theirs = signer(&path)?;
        if theirs.subject != mine.subject || theirs.root != mine.root {
            return Err(format!(
                "{} is signed by {} (root {}), not by this program's publisher {} (root {})",
                offer.msi, theirs.subject, theirs.root, mine.subject, mine.root
            ));
        }
        let want = msi_version(&offer.version)
            .ok_or_else(|| format!("{} isn't a version this app releases", offer.version))?;
        let have = product_version(&path)?;
        if have != want {
            return Err(format!(
                "{} says it is version {have}; the release is {want}",
                offer.msi
            ));
        }
        Ok(())
    })();
    match checked {
        Ok(()) => Ok(path),
        Err(e) => {
            let _ = std::fs::remove_file(&path);
            Err(e)
        }
    }
}

/// Where this copy is installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// "Just me": `ALLUSERS=2 MSIINSTALLPERUSER=1`.
    User,
    /// "Everyone": `ALLUSERS=1`, which asks for elevation.
    Machine,
}

/// The installed product's scope, or `None` for the portable zip. An upgrade must use the
/// installed scope: in the other one, `MajorUpgrade` doesn't see the old product and both stay.
pub fn scope() -> Option<Scope> {
    let upgrade = wide("{6F3B5C2E-8D41-4A7E-9B2A-1C0DE5B16A70}");
    let (mut user, mut machine) = (false, false);
    for i in 0.. {
        let mut product = [0u16; 39];
        if unsafe { MsiEnumRelatedProductsW(upgrade.as_ptr(), 0, i, product.as_mut_ptr()) } != 0 {
            break;
        }
        for j in 0.. {
            let mut ctx: MSIINSTALLCONTEXT = 0;
            let r = unsafe {
                MsiEnumProductsExW(
                    product.as_ptr(),
                    null(),
                    MSIINSTALLCONTEXT_ALL as u32,
                    j,
                    null_mut(),
                    &mut ctx,
                    null_mut(),
                    null_mut(),
                )
            };
            if r != 0 {
                break;
            }
            match ctx {
                MSIINSTALLCONTEXT_MACHINE => machine = true,
                _ => user = true,
            }
        }
    }
    match (user, machine) {
        (false, false) => None,
        (true, false) => Some(Scope::User),
        (false, true) => Some(Scope::Machine),
        // Both installed: the one this program runs from.
        (true, true) => {
            let exe = std::env::current_exe().ok()?;
            let in_program_files = ["ProgramW6432", "ProgramFiles"]
                .iter()
                .any(|v| std::env::var_os(v).is_some_and(|p| exe.starts_with(PathBuf::from(p))));
            Some(if in_program_files {
                Scope::Machine
            } else {
                Scope::User
            })
        }
    }
}

/// GitHub and Windows Installer, for the running program at `version`.
pub struct Windows {
    pub version: &'static str,
}

impl Ports for Windows {
    fn now(&self) -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs())
    }

    fn load(&self) -> Checked {
        Checked::load()
    }

    fn save(&self, checked: &Checked) {
        let _ = checked.save();
    }

    fn check(&self, prereleases: bool) -> Result<Option<Offer>, String> {
        check(self.version, prereleases)
    }

    fn download(
        &self,
        offer: &Offer,
        step: &mut dyn FnMut(Step) -> bool,
    ) -> Result<PathBuf, String> {
        if scope().is_none() {
            return Err("This copy isn't installed by the MSI, so it can't update itself; use Release notes to download it.".into());
        }
        download(offer, step)
    }

    fn install(&self, msi: &Path) -> String {
        let Some(scope) = scope() else {
            return "This copy is no longer installed.".into();
        };
        match install(msi, scope).map(Installer::wait) {
            Ok(Ok(code)) => crate::still_running(code, &log()),
            Ok(Err(e)) | Err(e) => e,
        }
    }
}

/// A running `msiexec`.
pub struct Installer {
    pub pid: u32,
    process: windows_sys::Win32::Foundation::HANDLE,
}

impl Installer {
    /// Its exit code, once it ends.
    pub fn wait(self) -> Result<u32, String> {
        use windows_sys::Win32::{Foundation::WAIT_OBJECT_0, System::Threading::*};
        let mut code = 0;
        let ended = unsafe {
            WaitForSingleObject(self.process, INFINITE) == WAIT_OBJECT_0
                && GetExitCodeProcess(self.process, &mut code) != 0
        };
        if ended {
            Ok(code)
        } else {
            let e = std::io::Error::last_os_error();
            Err(format!("waiting for msiexec: {e}"))
        }
    }
}

impl Drop for Installer {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.process) };
    }
}

fn log() -> PathBuf {
    crate::dir().join("install.log")
}

/// Starts `msiexec` on a checked MSI and returns without waiting, so this program's own file
/// is free to replace. Restart Manager closes a running tray and starts the new one after,
/// since the tray registers with `RegisterApplicationRestart`.
pub fn install(msi: &Path, scope: Scope) -> Result<Installer, String> {
    use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::*};
    let system = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("System32");
    let exe = system.join("msiexec.exe");
    let log = log();
    let scope = match scope {
        Scope::User => "ALLUSERS=2 MSIINSTALLPERUSER=1",
        Scope::Machine => "ALLUSERS=1",
    };
    let mut cmd: Vec<u16> = format!(
        "\"{}\" /i \"{}\" /passive /norestart {scope} /l*v \"{}\"",
        exe.display(),
        msi.display(),
        log.display()
    )
    .encode_utf16()
    .chain([0])
    .collect();
    let app: Vec<u16> = exe.as_os_str().encode_wide().chain([0]).collect();
    let dir: Vec<u16> = system.as_os_str().encode_wide().chain([0]).collect();
    let si = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        ..unsafe { std::mem::zeroed() }
    };
    let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    let ok = unsafe {
        CreateProcessW(
            app.as_ptr(),
            cmd.as_mut_ptr(),
            null(),
            null(),
            0,
            DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP,
            null(),
            dir.as_ptr(),
            &si,
            &mut pi,
        )
    };
    if ok == 0 {
        return Err(format!(
            "starting msiexec: {}",
            std::io::Error::last_os_error()
        ));
    }
    unsafe {
        CloseHandle(pi.hThread);
    }
    Ok(Installer {
        pid: pi.dwProcessId,
        process: pi.hProcess,
    })
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// The body of an `https://` `GET` that answers 200, at most `max` bytes, through WinHTTP:
/// Windows' TLS, certificate store and proxy (ADR 0007). WinHTTP follows GitHub's redirect from
/// the asset URL to its storage host.
/// `progress` hears the bytes so far after each read; returning false stops with an error.
/// https://learn.microsoft.com/windows/win32/winhttp/winhttp-sessions-overview
pub fn fetch(
    url: &str,
    max: u64,
    timeout: Duration,
    progress: &mut dyn FnMut(u64) -> bool,
) -> Result<Vec<u8>, String> {
    use windows_sys::Win32::Networking::WinHttp::*;
    struct Handle(*mut core::ffi::c_void);
    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
    let err = |what: &str| format!("{what} {url}: {}", std::io::Error::last_os_error());
    let open = |h: *mut core::ffi::c_void, what: &str| {
        if h.is_null() {
            Err(err(what))
        } else {
            Ok(Handle(h))
        }
    };
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| format!("not an https URL: {url}"))?;
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let path = if path.is_empty() { "/" } else { path };
    let agent = wide(concat!("blinkengraphs/", env!("CARGO_PKG_VERSION")));
    let (host, verb, path) = (wide(host), wide("GET"), wide(path));
    let headers = wide("Accept: application/vnd.github+json, application/octet-stream\r\n");
    let session = open(
        unsafe {
            WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                null(),
                null(),
                0,
            )
        },
        "opening",
    )?;
    let ms = timeout.as_millis().min(i32::MAX as u128) as i32;
    unsafe { WinHttpSetTimeouts(session.0, ms, ms, ms, ms) };
    let connect = open(
        unsafe { WinHttpConnect(session.0, host.as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0) },
        "connecting to",
    )?;
    let request = open(
        unsafe {
            WinHttpOpenRequest(
                connect.0,
                verb.as_ptr(),
                path.as_ptr(),
                null(),
                null(),
                null(),
                WINHTTP_FLAG_SECURE,
            )
        },
        "requesting",
    )?;
    let sent = unsafe {
        WinHttpSendRequest(
            request.0,
            headers.as_ptr(),
            u32::MAX, // -1: the headers are NUL-terminated
            null(),
            0,
            0,
            0,
        )
    } != 0
        && unsafe { WinHttpReceiveResponse(request.0, null_mut()) } != 0;
    if !sent {
        return Err(err("fetching"));
    }
    let mut status: u32 = 0;
    let mut len = size_of::<u32>() as u32;
    unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&mut status as *mut u32).cast(),
            &mut len,
            null_mut(),
        )
    };
    if status != 200 {
        return Err(format!("{url} answered HTTP {status}"));
    }
    let mut body = Vec::new();
    let mut buf = vec![0u8; 64 << 10];
    loop {
        let mut n = 0u32;
        let read = unsafe {
            WinHttpReadData(request.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n)
        } != 0;
        if !read {
            return Err(err("reading"));
        }
        if n == 0 {
            return Ok(body);
        }
        body.extend_from_slice(&buf[..n as usize]);
        if body.len() as u64 > max {
            return Err(format!("{url} is larger than {max} bytes"));
        }
        if !progress(body.len() as u64) {
            return Err("cancelled".into());
        }
    }
}

/// SHA-256 through CNG, so the exe carries no hash code of its own.
/// https://learn.microsoft.com/windows/win32/api/bcrypt/nf-bcrypt-bcrypthash
pub fn sha256(bytes: &[u8]) -> Result<[u8; 32], String> {
    use windows_sys::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
    let mut out = [0u8; 32];
    let s = unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            null(),
            0,
            bytes.as_ptr(),
            u32::try_from(bytes.len()).map_err(|_| "too large to hash".to_string())?,
            out.as_mut_ptr(),
            32,
        )
    };
    if s == 0 {
        Ok(out)
    } else {
        Err(format!("BCryptHash failed: {s:#x}"))
    }
}

/// Who signed a file, once Windows has checked the signature.
#[derive(Debug, PartialEq, Eq)]
pub struct Signer {
    /// The leaf certificate's full subject.
    pub subject: String,
    /// The trusted root the chain ends at.
    pub root: String,
}

/// Checks `file`'s Authenticode signature with revocation, then names its signer and root.
/// Artifact Signing's certificates last days, so the subject and root identify the
/// publisher; a thumbprint would change with each renewal.
/// https://learn.microsoft.com/windows/win32/seccrypto/example-c-program--verifying-the-signature-of-a-pe-file
pub fn signer(file: &Path) -> Result<Signer, String> {
    use windows_sys::Win32::{Security::Cryptography::*, Security::WinTrust::*};
    let path: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
    let mut info = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: path.as_ptr(),
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_WHOLECHAIN,
        dwUnionChoice: WTD_CHOICE_FILE,
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT,
        ..Default::default()
    };
    data.Anonymous.pFile = &mut info;
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    let status = unsafe {
        WinVerifyTrust(
            null_mut(),
            &mut action,
            (&mut data as *mut WINTRUST_DATA).cast(),
        )
    };
    let named = (|| {
        if status != 0 {
            return Err(format!(
                "{}: signature not valid ({})",
                file.display(),
                std::io::Error::from_raw_os_error(status)
            ));
        }
        unsafe {
            let prov = WTHelperProvDataFromStateData(data.hWVTStateData);
            let sgnr = if prov.is_null() {
                null_mut()
            } else {
                WTHelperGetProvSignerFromChain(prov, 0, 0, 0)
            };
            if sgnr.is_null() || (*sgnr).csCertChain == 0 {
                return Err(format!("{}: no signer chain", file.display()));
            }
            let chain =
                std::slice::from_raw_parts((*sgnr).pasCertChain, (*sgnr).csCertChain as usize);
            let leaf = chain[0].pCert;
            let root = chain[chain.len() - 1].pCert;
            let mut buf = [0u16; 1024];
            let n = CertNameToStrW(
                X509_ASN_ENCODING,
                &(*(*leaf).pCertInfo).Subject,
                CERT_X500_NAME_STR,
                buf.as_mut_ptr(),
                buf.len() as u32,
            );
            let subject = String::from_utf16_lossy(&buf[..n.saturating_sub(1) as usize]);
            let n = CertGetNameStringW(
                root,
                CERT_NAME_SIMPLE_DISPLAY_TYPE,
                0,
                null(),
                buf.as_mut_ptr(),
                buf.len() as u32,
            );
            let root = String::from_utf16_lossy(&buf[..n.saturating_sub(1) as usize]);
            if subject.is_empty() || root.is_empty() {
                return Err(format!("{}: unnamed signer", file.display()));
            }
            Ok(Signer { subject, root })
        }
    })();
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    unsafe {
        WinVerifyTrust(
            null_mut(),
            &mut action,
            (&mut data as *mut WINTRUST_DATA).cast(),
        )
    };
    named
}

/// The `ProductVersion` property in an MSI's database.
pub fn product_version(msi: &Path) -> Result<String, String> {
    struct H(MSIHANDLE);
    impl Drop for H {
        fn drop(&mut self) {
            if self.0 != 0 {
                unsafe { MsiCloseHandle(self.0) };
            }
        }
    }
    let fail = |what: &str, r: u32| format!("{}: {what} failed ({r})", msi.display());
    let path: Vec<u16> = msi.as_os_str().encode_wide().chain([0]).collect();
    let query = wide("SELECT `Value` FROM `Property` WHERE `Property` = 'ProductVersion'");
    unsafe {
        let mut db = H(0);
        let r = MsiOpenDatabaseW(path.as_ptr(), MSIDBOPEN_READONLY, &mut db.0);
        if r != 0 {
            return Err(fail("opening", r));
        }
        let mut view = H(0);
        let r = MsiDatabaseOpenViewW(db.0, query.as_ptr(), &mut view.0);
        if r != 0 {
            return Err(fail("querying", r));
        }
        let r = MsiViewExecute(view.0, 0);
        if r != 0 {
            return Err(fail("querying", r));
        }
        let mut rec = H(0);
        let r = MsiViewFetch(view.0, &mut rec.0);
        if r != 0 {
            return Err(fail("reading ProductVersion", r));
        }
        let mut buf = [0u16; 64];
        let mut len = buf.len() as u32;
        let r = MsiRecordGetStringW(rec.0, 1, buf.as_mut_ptr(), &mut len);
        if r != 0 {
            return Err(fail("reading ProductVersion", r));
        }
        Ok(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

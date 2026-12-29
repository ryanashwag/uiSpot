//! The few Windows calls the app makes itself. All of its unsafe code is here.

use std::io;
use std::marker::PhantomData;
use std::mem::{size_of_val, zeroed};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Component, Path, Prefix};
use std::process::Child;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{GetLastError, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
use windows_sys::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption,
    WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_DISABLE_AUTHENTICATION,
    WINHTTP_DISABLE_COOKIES, WINHTTP_DISABLE_REDIRECTS, WINHTTP_FLAG_SECURE,
    WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};
use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Power::{
    SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED,
};
use windows_sys::Win32::System::Registry::{
    RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_SZ, RRF_RT_REG_DWORD,
    RRF_RT_REG_SZ,
};
use windows_sys::Win32::System::Threading::{CreateMutexW, GetCurrentProcessId};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetForegroundWindow, GetWindowThreadProcessId, IsIconic, SetForegroundWindow,
    ShowWindow, SW_RESTORE,
};

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// A Windows job object holding a process and everything it starts. They end
/// together: on `kill`, when this is dropped, and also if the app itself dies.
pub struct ProcessTree(OwnedHandle);

impl ProcessTree {
    pub fn new() -> io::Result<Self> {
        // SAFETY: no name and default security; the handle is checked and then owned.
        let job = unsafe {
            let handle = CreateJobObjectW(null(), null());
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            OwnedHandle::from_raw_handle(handle)
        };
        // SAFETY: the struct is plain data, passed with its own size.
        let set = unsafe {
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            )
        };
        if set == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(ProcessTree(job))
    }

    /// Children the process starts from now on belong to the tree too.
    pub fn add(&self, child: &Child) -> io::Result<()> {
        // SAFETY: both handles are open for as long as their owners are borrowed.
        match unsafe { AssignProcessToJobObject(self.0.as_raw_handle(), child.as_raw_handle()) } {
            0 => Err(io::Error::last_os_error()),
            _ => Ok(()),
        }
    }

    pub fn kill(&self) {
        // SAFETY: the job handle is open.
        unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) };
    }
}

/// Makes this the one running uiSpot, or brings the running one forward and
/// returns false: two at once would overwrite each other's settings and lists.
/// The mutex also shows the uninstaller that the app is open.
pub fn only_instance() -> bool {
    // A debug build trying things out in a folder of its own overwrites nothing.
    if cfg!(debug_assertions) && std::env::var_os("UISPOT_DATA").is_some() {
        return true;
    }
    // The name is also in installer/uispot.iss.
    let name = wide("uiSpot-running");
    // SAFETY: the name is NUL-terminated. The handle is never closed, so the
    // mutex lasts until the app ends.
    let taken = unsafe {
        let handle = CreateMutexW(null(), 0, name.as_ptr());
        let error = GetLastError();
        // Access is denied when the other one runs as administrator.
        error == ERROR_ALREADY_EXISTS || (handle.is_null() && error == ERROR_ACCESS_DENIED)
    };
    if taken {
        bring_forward();
    }
    !taken
}

/// Puts uiSpot's window in front, out of the taskbar if it is minimised.
pub fn bring_forward() {
    // The class name is set in tauri.conf.json; the title alone would also match an
    // Explorer window showing the uiSpot music folder.
    let (class, title) = (wide("uiSpotWindow"), wide("uiSpot"));
    // SAFETY: NUL-terminated strings; a window that is gone is simply refused.
    unsafe {
        let window = FindWindowW(class.as_ptr(), title.as_ptr());
        if !window.is_null() {
            if IsIconic(window) != 0 {
                ShowWindow(window, SW_RESTORE);
            }
            SetForegroundWindow(window);
        }
    }
}

/// True if the window in use is one of ours and not minimised.
pub fn is_active() -> bool {
    // SAFETY: a window that is gone by now gives no process; the id has room.
    unsafe {
        let window = GetForegroundWindow();
        let mut owner = 0;
        !window.is_null()
            && GetWindowThreadProcessId(window, &mut owner) != 0
            && owner == GetCurrentProcessId()
            && IsIconic(window) == 0
    }
}

/// Keeps Windows from going to sleep by itself while this lives; the screen may
/// still turn off. It counts for the thread that made it, so it stays on it.
pub struct Awake(PhantomData<*const ()>);

impl Awake {
    pub fn new() -> Option<Awake> {
        // SAFETY: only flags are passed.
        let before = unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
        (before != 0).then_some(Awake(PhantomData))
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        // SAFETY: only a flag is passed.
        unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
    }
}

/// Writes a text under HKEY_CURRENT_USER, making the key if it is not there.
pub fn set_user_value(key: &str, name: &str, value: &str) -> io::Result<()> {
    let (key, name, value) = (wide(key), wide(name), wide(value));
    let bytes = u32::try_from(size_of_val(value.as_slice())).map_err(io::Error::other)?;
    // SAFETY: NUL-terminated strings, and the value with its own size in bytes.
    let code = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            REG_SZ,
            value.as_ptr().cast(),
            bytes,
        )
    };
    match code {
        0 => Ok(()),
        code => Err(io::Error::from_raw_os_error(code as i32)),
    }
}

/// Such as "Windows 11 25H2 (build 26100.1234)".
pub fn windows_version() -> String {
    let key = wide(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
    let read = |name: &str, kind: u32, data: &mut [u16]| {
        let name = wide(name);
        let mut bytes = size_of_val(data) as u32;
        // SAFETY: NUL-terminated strings, and the buffer with its size in bytes.
        let code = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                name.as_ptr(),
                kind,
                null_mut(),
                data.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        code == 0
    };
    let text = |name: &str| {
        let mut data = [0u16; 64];
        let found = read(name, RRF_RT_REG_SZ, &mut data);
        let end = data.iter().position(|&c| c == 0).unwrap_or(0);
        if found { String::from_utf16_lossy(&data[..end]) } else { String::new() }
    };
    let mut update = [0u16; 2];
    let update = read("UBR", RRF_RT_REG_DWORD, &mut update)
        .then(|| u32::from(update[0]) | u32::from(update[1]) << 16);
    let build = text("CurrentBuild");
    // The registry still calls Windows 11 "Windows 10"; the build tells them apart.
    let name = match build.parse::<u32>() {
        Ok(number) if number >= 22000 => "Windows 11",
        Ok(_) => "Windows 10",
        Err(_) => "Windows",
    };
    let version = text("DisplayVersion");
    let update = update.map_or_else(String::new, |u| format!(".{u}"));
    format!("{name} {version} (build {build}{update})")
}

/// True for a full path on a drive of this computer: not relative, which would
/// depend on where the app was started, and not on a network.
pub fn on_this_computer(path: &Path) -> bool {
    const DRIVE_REMOTE: u32 = 4;
    let Some(Component::Prefix(prefix)) = path.components().next() else { return false };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
        return false;
    };
    let root = wide(&format!("{}:\\", letter as char));
    // SAFETY: the string is NUL-terminated.
    path.is_absolute() && unsafe { GetDriveTypeW(root.as_ptr()) } != DRIVE_REMOTE
}

/// The SHA-256 of `data` in lowercase hex.
pub fn sha256(data: &[u8]) -> Option<String> {
    let length = u32::try_from(data.len()).ok()?;
    let mut hash = [0u8; 32];
    // SAFETY: each pointer is passed with the length of what it points to.
    let status = unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            null(),
            0,
            data.as_ptr(),
            length,
            hash.as_mut_ptr(),
            hash.len() as u32,
        )
    };
    (status == 0).then(|| hash.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// A WinHTTP handle, closed when dropped.
struct Handle(*mut std::ffi::c_void);

impl Handle {
    fn new(handle: *mut std::ffi::c_void) -> Option<Handle> {
        (!handle.is_null()).then(|| Handle(handle))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is open and closed only here.
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// The body of a web page, through Windows with its proxy settings. None unless
/// the server answered 200 with at most `most` bytes within `limit`. No cookies,
/// no sign-in and no redirects, and nothing is said but that uiSpot asks.
pub fn get(url: &str, most: usize, limit: Duration) -> Option<Vec<u8>> {
    let (secure, rest) = match url.split_once("://")? {
        ("https", rest) => (true, rest),
        ("http", rest) => (false, rest),
        _ => return None,
    };
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let (host, port) = match host.split_once(':') {
        Some((host, port)) => (host, port.parse().ok()?),
        None => (host, if secure { 443 } else { 80 }),
    };
    let (host, path) = (wide(host), wide(&format!("/{path}")));
    let started = Instant::now();
    let milliseconds = i32::try_from(limit.as_millis()).ok()?;
    // SAFETY: every pointer is to a null-ended string or to a buffer passed with
    // its own length, all of which outlive the calls; handles are checked before
    // use and closed in the reverse order of opening.
    unsafe {
        let agent = wide("uiSpot");
        let session = Handle::new(WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        ))?;
        // Each is for one step; the caller stops waiting when all take too long.
        let step = milliseconds;
        if WinHttpSetTimeouts(session.0, step, step, step, step) == 0 {
            return None;
        }
        let server = Handle::new(WinHttpConnect(session.0, host.as_ptr(), port, 0))?;
        let flags = if secure { WINHTTP_FLAG_SECURE } else { 0 };
        let verb = wide("GET");
        let request = Handle::new(WinHttpOpenRequest(
            server.0,
            verb.as_ptr(),
            path.as_ptr(),
            null(),
            null(),
            null(),
            flags,
        ))?;
        let off: u32 =
            WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_AUTHENTICATION;
        let set = WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_DISABLE_FEATURE,
            (&raw const off).cast(),
            size_of_val(&off) as u32,
        );
        if set == 0
            || WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0) == 0
            || WinHttpReceiveResponse(request.0, null_mut()) == 0
        {
            return None;
        }
        let mut status = 0u32;
        let mut size = size_of_val(&status) as u32;
        let asked = WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&raw mut status).cast(),
            &mut size,
            null_mut(),
        );
        if asked == 0 || status != 200 {
            return None;
        }
        let mut body = Vec::new();
        let mut part = [0u8; 8192];
        loop {
            let mut read = 0;
            let room = part.len() as u32;
            if WinHttpReadData(request.0, part.as_mut_ptr().cast(), room, &mut read) == 0 {
                return None;
            }
            if read == 0 {
                return Some(body);
            }
            body.extend_from_slice(&part[..read as usize]);
            if body.len() > most || started.elapsed() > limit {
                return None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_like_sha256() {
        assert_eq!(
            sha256(b"abc").as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
    }

    #[test]
    fn stays_awake_only_while_held() {
        // What this thread had asked for is returned by each call.
        let asked = || unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
        asked();
        let awake = Awake::new().expect("Windows accepted it");
        // SAFETY: only flags are passed.
        let held = unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
        assert_eq!(held, ES_CONTINUOUS | ES_SYSTEM_REQUIRED);
        drop(awake);
        assert_eq!(asked(), ES_CONTINUOUS, "released");
    }

    #[test]
    fn names_this_windows() {
        let version = windows_version();
        assert!(version.starts_with("Windows 1") && version.contains("(build "), "{version}");
    }

    #[test]
    fn only_full_local_paths() {
        assert!(on_this_computer(&std::env::temp_dir()));
        for path in ["dist", r"\dist", "C:dist", r"\\server\share\dist", r"\\?\UNC\server\share", ""] {
            assert!(!on_this_computer(Path::new(path)), "{path}");
        }
    }
}

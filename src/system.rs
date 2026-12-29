//! The few Windows calls the app makes itself. All of its unsafe code is here.

use std::io;
use std::mem::{size_of_val, zeroed};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Component, Path, Prefix};
use std::process::Child;
use std::ptr::null;

use windows_sys::Win32::Foundation::{GetLastError, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE,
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
    !taken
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
    fn only_full_local_paths() {
        assert!(on_this_computer(&std::env::temp_dir()));
        for path in ["dist", r"\dist", "C:dist", r"\\server\share\dist", r"\\?\UNC\server\share", ""] {
            assert!(!on_this_computer(Path::new(path)), "{path}");
        }
    }
}

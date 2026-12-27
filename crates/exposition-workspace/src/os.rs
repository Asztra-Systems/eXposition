//! The Windows calls that have no safe wrapper among the dependencies.

#![allow(unsafe_code)]

use std::io;
use std::process::Child;

/// The logon session this process belongs to.
#[cfg(windows)]
pub fn logon_session() -> u32 {
    use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    let mut session = 0;
    // SAFETY: the pointer is to a live local. On failure it keeps its value.
    unsafe { ProcessIdToSessionId(std::process::id(), &mut session) };
    session
}

#[cfg(not(windows))]
pub fn logon_session() -> u32 {
    0
}

/// Whether the user turned the animations of Windows off.
#[cfg(windows)]
pub fn reduces_motion() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW};
    let mut animates: i32 = 1;
    // SAFETY: this query writes one BOOL, to a live local. On failure it keeps
    // its value.
    unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, std::ptr::from_mut(&mut animates).cast(), 0) };
    animates == 0
}

#[cfg(not(windows))]
pub fn reduces_motion() -> bool {
    false
}

/// Processes that end together, with whatever they start: when this is dropped
/// and also when this process ends, however it does.
#[cfg(windows)]
pub struct Family(usize);

#[cfg(windows)]
impl Family {
    pub fn new() -> io::Result<Self> {
        use windows_sys::Win32::System::JobObjects::{
            CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JobObjectExtendedLimitInformation, SetInformationJobObject,
        };
        // SAFETY: the structure is plain data for which zero is valid, and the
        // size passed is its own.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return Err(io::Error::last_os_error());
            }
            let family = Self(job as usize);
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let set = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&limits).cast(),
                size_of_val(&limits) as u32,
            );
            if set == 0 { Err(io::Error::last_os_error()) } else { Ok(family) }
        }
    }

    pub fn adopt(&self, child: &Child) -> io::Result<()> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
        // SAFETY: both handles are open.
        if unsafe { AssignProcessToJobObject(self.0 as _, child.as_raw_handle() as _) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

#[cfg(windows)]
impl Drop for Family {
    fn drop(&mut self) {
        // SAFETY: the handle is open and closed only here.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0 as _) };
    }
}

#[cfg(not(windows))]
pub struct Family;

#[cfg(not(windows))]
impl Family {
    pub fn new() -> io::Result<Self> {
        Ok(Self)
    }

    pub fn adopt(&self, _: &Child) -> io::Result<()> {
        Ok(())
    }
}

/// Make a child, and what it starts, end with this process, however this
/// process ends.
pub fn tie_to_this_process(child: &Child) -> io::Result<()> {
    static FAMILY: std::sync::OnceLock<Option<Family>> = std::sync::OnceLock::new();
    let family = FAMILY.get_or_init(|| Family::new().ok());
    family.as_ref().ok_or_else(|| io::Error::other("no job object for child processes"))?.adopt(child)
}

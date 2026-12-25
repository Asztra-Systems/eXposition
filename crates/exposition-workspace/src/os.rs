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

/// Make a child, and what it starts, end with this process, however this
/// process ends.
#[cfg(windows)]
pub fn tie_to_this_process(child: &Child) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use std::sync::OnceLock;

    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
    };

    // The handle is never closed here. Windows closes it when the process
    // ends, and that ends everything in the job.
    static JOB: OnceLock<Option<usize>> = OnceLock::new();
    let job = JOB.get_or_init(|| {
        // SAFETY: the structure is plain data for which zero is valid, and the
        // size passed is its own.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let set = !job.is_null()
                && SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    std::ptr::from_ref(&limits).cast(),
                    size_of_val(&limits) as u32,
                ) != 0;
            set.then_some(job as usize)
        }
    });
    let job = job.ok_or_else(|| io::Error::other("no job object for child processes"))?;
    // SAFETY: both handles are open.
    if unsafe { AssignProcessToJobObject(job as _, child.as_raw_handle() as _) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn tie_to_this_process(_: &Child) -> io::Result<()> {
    Ok(())
}

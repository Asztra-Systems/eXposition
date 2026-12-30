//! The Windows calls that have no safe wrapper among the dependencies.

#![allow(unsafe_code)]

use std::io;
use std::path::{Path, PathBuf};
use std::process::Child;

use crate::fence;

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

/// A time as the clock on the wall shows it here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalTime {
    pub year: u16,
    /// From 1.
    pub month: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
}

/// A time in milliseconds since 1970, where the user is.
#[cfg(windows)]
pub fn local_time(millis: u64) -> LocalTime {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    /// Between 1601 and 1970, in steps of 100 ns.
    const BEFORE: u64 = 116_444_736_000_000_000;
    let ticks = millis.saturating_mul(10_000).saturating_add(BEFORE);
    let file = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let zero = SYSTEMTIME {
        wYear: 1970,
        wMonth: 1,
        wDayOfWeek: 4,
        wDay: 1,
        wHour: 0,
        wMinute: 0,
        wSecond: 0,
        wMilliseconds: 0,
    };
    let (mut whole, mut local) = (zero, zero);
    // SAFETY: all of them are live, and without a zone it is that of the user.
    unsafe {
        if FileTimeToSystemTime(&file, &mut whole) == 0
            || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &whole, &mut local) == 0
        {
            local = whole;
        }
    }
    LocalTime { year: local.wYear, month: local.wMonth, day: local.wDay, hour: local.wHour, minute: local.wMinute }
}

#[cfg(not(windows))]
pub fn local_time(millis: u64) -> LocalTime {
    in_utc(millis)
}

fn in_utc(millis: u64) -> LocalTime {
    // The days since 1970 as a date, after Howard Hinnant.
    let (days, seconds) = (millis / 86_400_000 + 719_468, millis / 1000 % 86_400);
    let (era, of_era) = (days / 146_097, days % 146_097);
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let shifted = (5 * of_year + 2) / 153;
    let month = if shifted < 10 { shifted + 3 } else { shifted - 9 };
    LocalTime {
        year: (year + era * 400 + u64::from(month <= 2)) as u16,
        month: month as u16,
        day: (of_year - (153 * shifted + 2) / 5 + 1) as u16,
        hour: (seconds / 3600) as u16,
        minute: (seconds / 60 % 60) as u16,
    }
}

/// The minutes that the clock on the wall is ahead of UTC at a time.
pub fn ahead_of_utc(millis: u64) -> i32 {
    apart(local_time(millis), in_utc(millis))
}

/// The minutes from one time to another that is less than a day from it.
fn apart(there: LocalTime, here: LocalTime) -> i32 {
    let minutes = |time: LocalTime| i32::from(time.hour) * 60 + i32::from(time.minute);
    let date = |time: LocalTime| (time.year, time.month, time.day);
    let days = date(there).cmp(&date(here)) as i32;
    days * 24 * 60 + minutes(there) - minutes(here)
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

/// A text in the code page of the system, as programs that do not know Unicode
/// write it. What the code page lacks becomes something else.
#[cfg(windows)]
pub fn in_code_page(text: &str) -> Vec<u8> {
    use windows_sys::Win32::Globalization::{CP_ACP, WideCharToMultiByte};
    let wide: Vec<u16> = text.encode_utf16().collect();
    // One character takes no more than four bytes in any code page.
    let mut bytes = vec![0; wide.len() * 4];
    let none = std::ptr::null_mut();
    // SAFETY: both buffers are live and passed with their own lengths.
    let length = unsafe {
        let (from, to) = (wide.as_ptr(), bytes.as_mut_ptr());
        WideCharToMultiByte(CP_ACP, 0, from, wide.len() as i32, to, bytes.len() as i32, none as _, none as _)
    };
    bytes.truncate(length.max(0) as usize);
    bytes
}

#[cfg(not(windows))]
pub fn in_code_page(text: &str) -> Vec<u8> {
    text.as_bytes().to_vec()
}

/// Show where something is in File Explorer. Returns whether that was started.
pub fn reveal(path: &Path) -> bool {
    if fence::IS_ON {
        return fence::open_elsewhere(path).is_ok();
    }
    #[cfg(windows)]
    let mut program = {
        use std::os::windows::process::CommandExt;
        let mut program = std::process::Command::new("explorer.exe");
        // It reads its command line in its own way. No name contains a quote.
        program.raw_arg(format!("/select,\"{}\"", path.display().to_string().replace('/', "\\")));
        program
    };
    #[cfg(not(windows))]
    let mut program = {
        let mut program = std::process::Command::new("xdg-open");
        program.arg(path.parent().unwrap_or(path));
        program
    };
    program.spawn().is_ok()
}

/// The name of the same folder in letters that every program reads, if it has one.
pub fn short_name(path: &Path) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;
        let long: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut short = vec![0; 1024];
        // SAFETY: the text ends with a zero, and the length is that of the buffer.
        let length = unsafe { GetShortPathNameW(long.as_ptr(), short.as_mut_ptr(), short.len() as u32) } as usize;
        let short = short.get(..length).filter(|short| !short.is_empty())?;
        let short = PathBuf::from(std::ffi::OsString::from_wide(short));
        short.to_string_lossy().is_ascii().then_some(short)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        None
    }
}

/// Whether a file belongs to the system, such as one of its fonts.
pub fn is_of_the_system(path: &Path) -> bool {
    let plain = |path: &Path| path.to_string_lossy().replace('\\', "/").to_lowercase();
    let root = std::env::var_os("SystemRoot").map(|root| format!("{}/", plain(Path::new(&root))));
    if cfg!(windows) { root.is_some_and(|root| plain(path).starts_with(&root)) } else { path.starts_with("/usr") }
}

/// Hand a document to the program of this user for it: to print it, if that
/// program can be asked to, or else to show it. Returns whether it was to print.
/// Tests only write down what would be opened.
pub fn print_or_open(path: &Path) -> io::Result<bool> {
    if fence::IS_ON {
        return fence::open_elsewhere(path).map(|()| false);
    }
    #[cfg(windows)]
    return handed_over(path, "print").map(|()| true).or_else(|_| handed_over(path, "open").map(|()| false));
    #[cfg(not(windows))]
    std::process::Command::new("xdg-open").arg(path).spawn().map(|_| false)
}

#[cfg(windows)]
fn handed_over(path: &Path, verb: &str) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::{SEE_MASK_FLAG_NO_UI, SHELLEXECUTEINFOW, ShellExecuteExW};
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let verb: Vec<u16> = verb.encode_utf16().chain([0]).collect();
    // SAFETY: the structure is plain data for which zero is valid, its size is its
    // own, and both texts end with a zero and outlive the call.
    let is_done = unsafe {
        let mut asked: SHELLEXECUTEINFOW = std::mem::zeroed();
        asked.cbSize = size_of_val(&asked) as u32;
        // A program that cannot print is no reason for a message of Windows.
        asked.fMask = SEE_MASK_FLAG_NO_UI;
        (asked.lpVerb, asked.lpFile, asked.nShow) = (verb.as_ptr(), path.as_ptr(), SW_SHOWNORMAL);
        ShellExecuteExW(&mut asked)
    };
    if is_done == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// The folder for the documents of this user, wherever it was put. Tests have
/// another.
pub fn documents() -> Option<std::path::PathBuf> {
    if fence::IS_ON { fence::documents() } else { own_documents() }
}

#[cfg(windows)]
fn own_documents() -> Option<std::path::PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Documents, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    // SAFETY: the system allocates the text, which is copied before it is freed.
    unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_Documents, KF_FLAG_DEFAULT, None).ok()?;
        let text = path.to_string().ok();
        CoTaskMemFree(Some(path.as_ptr().cast()));
        text.map(Into::into)
    }
}

#[cfg(not(windows))]
fn own_documents() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME").map(Into::into)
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

    /// End all of them now, and wait until none has a file open any more.
    pub fn end(&self) {
        use windows_sys::Win32::System::JobObjects::{
            JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JobObjectBasicAccountingInformation, QueryInformationJobObject,
            TerminateJobObject,
        };
        // SAFETY: the handle is open.
        unsafe { TerminateJobObject(self.0 as _, 1) };
        for _ in 0..400 {
            // SAFETY: the structure is plain data for which zero is valid, and the
            // size passed is its own.
            let left = unsafe {
                let mut count: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = std::mem::zeroed();
                let size = size_of_val(&count) as u32;
                let told = std::ptr::from_mut(&mut count).cast();
                let none = std::ptr::null_mut();
                QueryInformationJobObject(self.0 as _, JobObjectBasicAccountingInformation, told, size, none);
                count.ActiveProcesses
            };
            if left == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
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

    pub fn end(&self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clock_may_show_another_day() {
        let at = |day, hour| LocalTime { year: 2026, month: 12, day, hour, minute: 30 };
        assert_eq!(in_utc(1_798_504_200_000), at(29, 0));
        // New Zealand in summer and in winter, Hawaii, and here.
        assert_eq!(apart(at(29, 1), at(28, 12)), 13 * 60);
        assert_eq!(apart(at(29, 0), at(28, 12)), 12 * 60);
        assert_eq!(apart(at(28, 14), at(29, 0)), -10 * 60);
        assert_eq!(apart(at(28, 7), at(28, 12)), -5 * 60);
        let new_year = LocalTime { year: 2027, month: 1, day: 1, hour: 2, minute: 30 };
        assert_eq!(apart(new_year, at(31, 13)), 13 * 60);
    }
}

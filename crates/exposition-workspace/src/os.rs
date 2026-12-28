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

/// Move a file or a folder on its volume. When something is at `to` already,
/// nothing happens and the error says so.
#[cfg(windows)]
pub fn move_without_replacing(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    // With its folder looked up, a path may have any length.
    let whole = |path: &Path| -> io::Result<Vec<u16>> {
        let folder = std::fs::canonicalize(path.parent().unwrap_or(Path::new(".")))?;
        Ok(folder.join(path.file_name().unwrap_or_default()).as_os_str().encode_wide().chain([0]).collect())
    };
    let (from, to) = (whole(from)?, whole(to)?);
    // SAFETY: both are live and end with a zero.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn move_without_replacing(from: &Path, to: &Path) -> io::Result<()> {
    if std::fs::symlink_metadata(to).is_ok() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    std::fs::rename(from, to)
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

/// Why something is not in the Recycle Bin.
#[derive(Debug)]
pub enum Kept {
    /// It would be deleted for good, or nobody can tell. It was left alone.
    NoBin,
    /// Another program has it.
    InUse,
    /// The deletion was cancelled, or did nothing.
    Stopped,
    /// It is gone, and Windows did not say that the bin has it.
    Lost,
    Io(io::Error),
}

/// Put a file or a folder in the Recycle Bin, or leave it alone if it is not
/// certain that it can be restored from there. Tests have another bin.
pub fn recycle(path: &Path) -> Result<(), Kept> {
    if fence::IS_ON {
        return fence::recycle(path);
    }
    #[cfg(windows)]
    return bin::recycle(path);
    #[cfg(not(windows))]
    Err(Kept::NoBin)
}

#[cfg(windows)]
mod bin {
    use std::ffi::OsStr;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::Kept;

    use windows::Win32::Foundation::E_ABORT;
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance, CoInitializeEx, CoUninitialize,
    };
    use windows::Win32::UI::Shell::{
        COPYENGINE_E_ACCESS_DENIED_SRC, COPYENGINE_E_RECYCLE_BIN_NOT_FOUND, COPYENGINE_E_RECYCLE_FORCE_NUKE,
        COPYENGINE_E_RECYCLE_PATH_TOO_LONG, COPYENGINE_E_RECYCLE_SIZE_TOO_BIG, COPYENGINE_E_RECYCLE_UNKNOWN_ERROR,
        COPYENGINE_E_SHARING_VIOLATION_SRC, COPYENGINE_E_USER_CANCELLED, FILEOPERATION_FLAGS, FOF_ALLOWUNDO,
        FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING, FOFX_EARLYFAILURE, FOFX_RECYCLEONDELETE,
        FileOperation, IFileOperation, IFileOperationProgressSink, IFileOperationProgressSink_Impl, IShellItem,
        SHCreateItemFromParsingName, SHQUERYRBINFO, SHQueryRecycleBinW, TSF_DELETE_RECYCLE_IF_POSSIBLE,
    };
    use windows::core::{HRESULT, HSTRING, PCWSTR, Ref, Result, implement};

    /// What Windows said about a deletion while it went on.
    #[derive(Default)]
    pub struct Seen {
        /// It was about to delete something for good, and was stopped.
        refused: AtomicBool,
        /// It named the item that is in the Recycle Bin now. For what is deleted
        /// for good it names none.
        recycled: AtomicBool,
    }

    /// Asked before each deletion and told after it. The flags say whether the
    /// item goes to the Recycle Bin or for good, and the latter is stopped here.
    #[implement(IFileOperationProgressSink)]
    struct Guard {
        seen: Arc<Seen>,
    }

    impl IFileOperationProgressSink_Impl for Guard_Impl {
        fn PreDeleteItem(&self, flags: u32, _: Ref<IShellItem>) -> Result<()> {
            if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 {
                self.seen.refused.store(true, Ordering::Relaxed);
                return Err(E_ABORT.into());
            }
            Ok(())
        }

        fn StartOperations(&self) -> Result<()> {
            Ok(())
        }
        fn FinishOperations(&self, _: HRESULT) -> Result<()> {
            Ok(())
        }
        fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
            Ok(())
        }
        fn PostRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> {
            Ok(())
        }
        fn PreMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
            Ok(())
        }
        fn PostMoveItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> Result<()> {
            Ok(())
        }
        fn PreCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
            Ok(())
        }
        fn PostCopyItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> Result<()> {
            Ok(())
        }
        fn PostDeleteItem(&self, _: u32, _: Ref<IShellItem>, done: HRESULT, new: Ref<IShellItem>) -> Result<()> {
            if done.is_ok() && !new.is_null() {
                self.seen.recycled.store(true, Ordering::Relaxed);
            }
            Ok(())
        }
        fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
            Ok(())
        }
        fn PostNewItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: &PCWSTR,
            _: u32,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> Result<()> {
            Ok(())
        }
        fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> {
            Ok(())
        }
        fn ResetTimer(&self) -> Result<()> {
            Ok(())
        }
        fn PauseTimer(&self) -> Result<()> {
            Ok(())
        }
        fn ResumeTimer(&self) -> Result<()> {
            Ok(())
        }
    }

    pub fn guard(seen: Arc<Seen>) -> IFileOperationProgressSink {
        Guard { seen }.into()
    }

    pub fn recycle(path: &Path) -> std::result::Result<(), Kept> {
        // The shell takes no `\\?\` paths.
        let whole = std::path::absolute(path).map_err(Kept::Io)?;
        if !Bin::of(&whole).is_some_and(|bin| bin.keeps(&whole)) {
            return Err(Kept::NoBin);
        }
        let seen = Arc::new(Seen::default());
        let told = seen.clone();
        // On a thread of its own, which can be initialized as this needs it.
        let done = std::thread::spawn(move || {
            // SAFETY: COM is initialized for this thread, which uses the
            // interfaces it gets before that ends, and passes live values.
            unsafe {
                CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok()?;
                let done = delete(&whole, told);
                CoUninitialize();
                done
            }
        });
        let done = done.join().unwrap_or_else(|_| Err(E_ABORT.into()));
        outcome(&seen, done, path.symlink_metadata().is_ok())
    }

    /// What became of an item. `PerformOperations` can succeed although it was
    /// cancelled, so only an item in the bin counts as success.
    pub fn outcome(seen: &Seen, done: Result<()>, is_there: bool) -> std::result::Result<(), Kept> {
        // The shell has words of its own for a file that is in use, and for a bin
        // that is not there or too small.
        const IN_USE: [HRESULT; 4] = [
            COPYENGINE_E_SHARING_VIOLATION_SRC,
            COPYENGINE_E_ACCESS_DENIED_SRC,
            HRESULT::from_win32(5),
            HRESULT::from_win32(32),
        ];
        const NO_BIN: [HRESULT; 5] = [
            COPYENGINE_E_RECYCLE_BIN_NOT_FOUND,
            COPYENGINE_E_RECYCLE_FORCE_NUKE,
            COPYENGINE_E_RECYCLE_PATH_TOO_LONG,
            COPYENGINE_E_RECYCLE_SIZE_TOO_BIG,
            COPYENGINE_E_RECYCLE_UNKNOWN_ERROR,
        ];
        if !is_there {
            return if seen.recycled.load(Ordering::Relaxed) { Ok(()) } else { Err(Kept::Lost) };
        }
        if seen.refused.load(Ordering::Relaxed) {
            return Err(Kept::NoBin);
        }
        Err(match done.map_err(|error| (error.code(), error)) {
            Ok(()) | Err((E_ABORT | COPYENGINE_E_USER_CANCELLED, _)) => Kept::Stopped,
            Err((code, _)) if IN_USE.contains(&code) => Kept::InUse,
            Err((code, _)) if NO_BIN.contains(&code) => Kept::NoBin,
            Err((HRESULT(code), _)) if code as u32 >> 16 == 0x8007 => {
                Kept::Io(io::Error::from_raw_os_error(code & 0xffff))
            }
            Err((HRESULT(code), error)) => {
                let message = format!("Windows gives the reason {code:08x}. {}", error.message().trim());
                Kept::Io(io::Error::other(message))
            }
        })
    }

    /// The Recycle Bin of one volume, as the researcher set it.
    #[derive(Debug)]
    pub struct Bin {
        /// How much it can hold and how much is in it, in bytes.
        pub most: u64,
        pub used: u64,
        /// Everything is deleted for good at once.
        pub is_off: bool,
    }

    impl Bin {
        /// Whether a file or a whole folder certainly fits. Windows deletes for
        /// good what is larger than the bin, and makes room for the rest by
        /// deleting older items for good.
        pub fn keeps(&self, path: &Path) -> bool {
            let mut left = self.most.saturating_sub(self.used);
            !self.is_off && fits(path, &mut left)
        }

        /// The bin for `path`. Nothing if it has none or not all of this is
        /// known: network folders, removable media, and volumes on which Windows
        /// has not set one up.
        pub fn of(path: &Path) -> Option<Self> {
            use windows_sys::Win32::Storage::FileSystem::{
                GetDriveTypeW, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW,
            };
            use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
            /// A disk that stays in the machine, or is attached like one.
            const FIXED: u32 = 3;
            let (mut mount, mut volume) = ([0u16; 1024], [0u16; 64]);
            let path = wide(path.as_os_str())?;
            // SAFETY: the strings end with a zero, and each buffer is passed with
            // its own length.
            let is_known = unsafe {
                GetVolumePathNameW(path.as_ptr(), mount.as_mut_ptr(), mount.len() as u32) != 0
                    && GetDriveTypeW(mount.as_ptr()) == FIXED
                    && GetVolumeNameForVolumeMountPointW(mount.as_ptr(), volume.as_mut_ptr(), volume.len() as u32) != 0
            };
            let volume = String::from_utf16_lossy(&volume);
            let volume = is_known.then(|| volume.get(volume.find('{')?..=volume.find('}')?))??;
            let key = format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{volume}");
            let policy = |name| {
                let key = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";
                [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().find_map(|hive| number(hive, key, name))
            };
            if policy("RecycleBinSize").is_some() {
                // A share of the disk that whoever manages it has set.
                return None;
            }
            let most = u64::from(number(HKEY_CURRENT_USER, &key, "MaxCapacity")?) * 1024 * 1024;
            let is_off = number(HKEY_CURRENT_USER, &key, "NukeOnDelete")? != 0
                || policy("NoRecycleFiles").is_some_and(|value| value != 0);
            let mut info = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
            // SAFETY: the name ends with a zero, and the structure says its size.
            unsafe { SHQueryRecycleBinW(PCWSTR(mount.as_ptr()), &mut info) }.ok()?;
            Some(Self { most, used: u64::try_from(info.i64Size).ok()?, is_off })
        }
    }

    /// Take the size of everything in `path` from what is `left`. What cannot be
    /// measured does not fit, nor does a path that is too long for the shell.
    fn fits(path: &Path, left: &mut u64) -> bool {
        const LONGEST: usize = 259;
        let Ok(data) = path.symlink_metadata() else { return false };
        if path.as_os_str().encode_wide().count() > LONGEST {
            return false;
        }
        if data.is_dir() {
            let Ok(mut entries) = std::fs::read_dir(path) else { return false };
            return entries.all(|entry| entry.is_ok_and(|entry| fits(&entry.path(), left)));
        }
        let rest = left.checked_sub(data.len());
        *left = rest.unwrap_or(0);
        rest.is_some()
    }

    fn wide(text: &OsStr) -> Option<widestring::U16CString> {
        widestring::U16CString::from_os_str(text).ok()
    }

    fn number(hive: windows_sys::Win32::System::Registry::HKEY, key: &str, name: &str) -> Option<u32> {
        use windows_sys::Win32::System::Registry::{RRF_RT_REG_DWORD, RegGetValueW};
        let (key, name) = (wide(key.as_ref())?, wide(name.as_ref())?);
        let (mut value, mut size) = (0u32, 4u32);
        // SAFETY: the strings end with a zero, and a DWORD is written to a live
        // local of its size.
        let status = unsafe {
            RegGetValueW(
                hive,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&raw mut value).cast(),
                &mut size,
            )
        };
        (status == 0).then_some(value)
    }

    pub unsafe fn delete(path: &Path, seen: Arc<Seen>) -> Result<()> {
        // SAFETY: as in `recycle`.
        unsafe {
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
            let operation: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            // `NOCONFIRMATION` means yes to every question. `WANTNUKEWARNING`
            // takes the one out whether to delete something for good. An error
            // ends all of it, since `EARLYFAILURE` goes with `NOERRORUI`.
            let quiet = FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT | FOF_WANTNUKEWARNING;
            operation
                .SetOperationFlags(FILEOPERATION_FLAGS(quiet.0 as _) | FOFX_RECYCLEONDELETE | FOFX_EARLYFAILURE)?;
            operation.DeleteItem(&item, &guard(seen))?;
            operation.PerformOperations()?;
            if operation.GetAnyOperationsAborted()?.as_bool() { Err(E_ABORT.into()) } else { Ok(()) }
        }
    }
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

#[cfg(all(test, windows))]
mod tests {
    use std::sync::Arc;

    use windows::Win32::Foundation::E_ABORT;
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
    use windows::Win32::UI::Shell::{
        COPYENGINE_E_RECYCLE_BIN_NOT_FOUND, COPYENGINE_E_RECYCLE_FORCE_NUKE, COPYENGINE_E_RECYCLE_SIZE_TOO_BIG,
        COPYENGINE_E_SHARING_VIOLATION_SRC, COPYENGINE_E_USER_CANCELLED, IShellItem, SHCreateItemFromParsingName,
        TSF_DELETE_RECYCLE_IF_POSSIBLE,
    };
    use windows::core::{HRESULT, HSTRING};

    use super::bin::{Bin, Seen, guard, outcome};
    use super::{Kept, LocalTime, apart, in_utc};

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

    #[test]
    fn what_the_recycle_bin_cannot_hold_is_left_alone() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir(folder.path().join("inside")).unwrap();
        std::fs::write(folder.path().join("inside/one"), [0; 600]).unwrap();
        std::fs::write(folder.path().join("two"), [0; 400]).unwrap();
        let keeps = |most, used, is_off| Bin { most, used, is_off }.keeps(folder.path());
        assert!(keeps(1000, 0, false));
        assert!(!keeps(999, 0, false));
        assert!(!keeps(1000, 0, true));
        // Older items would have to go for it.
        assert!(keeps(5000, 4000, false) && !keeps(5000, 4001, false) && !keeps(10, 20, false));
        // What cannot be measured may be too large.
        assert!(!Bin { most: 1000, used: 0, is_off: false }.keeps(&folder.path().join("gone")));
        // The bins of this machine are only asked about.
        println!("{:?}", Bin::of(folder.path()));
        assert!(Bin::of(std::path::Path::new(r"\\localhost\none\x.tex")).is_none());
    }

    /// Call the guard as the shell calls it, without deleting anything.
    fn told(flags: i32, done: HRESULT, new: Option<&IShellItem>) -> (bool, Arc<Seen>) {
        let seen = Arc::new(Seen::default());
        let guard = guard(seen.clone());
        // SAFETY: the guard lives, and what it is given is alive or nothing.
        unsafe {
            let may = guard.PreDeleteItem(flags as u32, None).is_ok();
            guard.PostDeleteItem(flags as u32, None, done, new).unwrap();
            (may, seen)
        }
    }

    #[test]
    fn only_what_windows_names_in_the_bin_counts_as_deleted() {
        let to_bin = TSF_DELETE_RECYCLE_IF_POSSIBLE.0;
        let failed = |code: HRESULT| Err(code.into());
        // SAFETY: each test has a thread of its own, which ends with it.
        let item: IShellItem = unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).unwrap();
            SHCreateItemFromParsingName(&HSTRING::from(std::env::temp_dir().as_path()), None).unwrap()
        };
        let (may, seen) = told(to_bin, HRESULT(0), Some(&item));
        assert!(may && outcome(&seen, Ok(()), false).is_ok());
        assert!(matches!(outcome(&seen, Ok(()), true), Err(Kept::Stopped)));

        // Windows is about to delete for good.
        let (may, seen) = told(0, E_ABORT, None);
        assert!(!may && matches!(outcome(&seen, failed(E_ABORT), true), Err(Kept::NoBin)));

        // It did so in spite of everything, whatever it calls that.
        let (_, seen) = told(to_bin, HRESULT(0), None);
        assert!(matches!(outcome(&seen, Ok(()), false), Err(Kept::Lost)));
        assert!(matches!(outcome(&seen, failed(E_ABORT), false), Err(Kept::Lost)));

        // Nothing happened, and success was reported, as after a cancellation.
        assert!(matches!(outcome(&seen, Ok(()), true), Err(Kept::Stopped)));
        let result = |code| outcome(&Seen::default(), failed(code), true).unwrap_err();
        assert!(matches!(result(E_ABORT), Kept::Stopped));
        assert!(matches!(result(COPYENGINE_E_USER_CANCELLED), Kept::Stopped));
        for code in
            [COPYENGINE_E_RECYCLE_BIN_NOT_FOUND, COPYENGINE_E_RECYCLE_FORCE_NUKE, COPYENGINE_E_RECYCLE_SIZE_TOO_BIG]
        {
            assert!(matches!(result(code), Kept::NoBin), "{code:?}");
        }
        assert!(matches!(result(COPYENGINE_E_SHARING_VIOLATION_SRC), Kept::InUse));
        assert!(matches!(result(HRESULT::from_win32(32)), Kept::InUse));
        assert!(matches!(result(HRESULT::from_win32(1450)), Kept::Io(_)));
    }
}

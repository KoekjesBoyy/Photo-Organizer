//! The few things the sorter asks the operating system: how much memory and disk space there
//! is, not to fall asleep during a run, and to let other programs go first.

use std::path::{Path, PathBuf};

/// The folder itself, or its nearest parent that exists.
fn existing(dir: &Path) -> Option<PathBuf> {
    dir.ancestors().find(|p| p.is_dir()).map(Path::to_path_buf)
}

/// Bytes that still fit in `dir` (which may not exist yet).
pub fn free_space(dir: &Path) -> Option<u64> {
    imp::free_space(&existing(dir)?)
}

/// Are both on the same disk, so that moving a photo is only a change of name?
pub fn same_disk(a: &Path, b: &Path) -> bool {
    match (existing(a), existing(b)) {
        (Some(a), Some(b)) => imp::same_disk(&a, &b),
        _ => false,
    }
}

/// Memory of the computer in bytes.
pub fn total_memory() -> Option<u64> {
    imp::total_memory()
}

/// Other programs, and the window of the app itself, go before the calling thread.
pub fn background_thread() {
    imp::background_thread()
}

/// Keeps the computer from falling asleep for as long as it exists. The screen may go dark
/// and closing the lid still works. Create and drop it on the same thread.
pub struct Awake(#[allow(dead_code)] imp::Awake);

impl Awake {
    pub fn new() -> Self {
        Self(imp::Awake::new())
    }
}

impl Default for Awake {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(unix)]
mod imp {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    use std::path::Path;
    use std::process::{Child, Command, Stdio};

    pub fn free_space(dir: &Path) -> Option<u64> {
        let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
        // SAFETY: `path` ends in a zero and `s` is a plain struct that statvfs fills.
        unsafe {
            let mut s: libc::statvfs = std::mem::zeroed();
            (libc::statvfs(path.as_ptr(), &mut s) == 0).then(|| s.f_bavail as u64 * s.f_frsize as u64)
        }
    }

    pub fn same_disk(a: &Path, b: &Path) -> bool {
        matches!((a.metadata(), b.metadata()), (Ok(a), Ok(b)) if a.dev() == b.dev())
    }

    pub fn total_memory() -> Option<u64> {
        // SAFETY: sysconf only returns a number.
        let (pages, size) = unsafe { (libc::sysconf(libc::_SC_PHYS_PAGES), libc::sysconf(libc::_SC_PAGESIZE)) };
        (pages > 0 && size > 0).then(|| pages as u64 * size as u64)
    }

    pub fn background_thread() {
        // On Linux "process 0" is the calling thread. macOS would move the thread to the
        // slow cores, and does not need it.
        #[cfg(target_os = "linux")]
        // SAFETY: a plain system call; when it is refused nothing changes.
        unsafe {
            libc::setpriority(libc::PRIO_PROCESS, 0, 5);
        }
    }

    pub struct Awake(Option<Child>);

    impl Awake {
        pub fn new() -> Self {
            let mut cmd = if cfg!(target_os = "macos") {
                let mut c = Command::new("/usr/bin/caffeinate");
                c.args(["-i", "-w", &std::process::id().to_string()]);
                c
            } else {
                let mut c = Command::new("systemd-inhibit");
                c.args(["--what=idle:sleep", "--who=MX Sorter", "--why=Sorting photos", "sleep", "infinity"]);
                c
            };
            let child = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
            if let Err(e) = &child {
                log::warn!("the computer may fall asleep during the run: {e}");
            }
            Self(child.ok())
        }
    }

    impl Drop for Awake {
        fn drop(&mut self) {
            if let Some(mut c) = self.0.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }
}

#[cfg(windows)]
mod imp {
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Component, Path, Prefix};

    #[repr(C)]
    struct MemoryStatus {
        length: u32,
        load: u32,
        total_phys: u64,
        avail_phys: u64,
        total_page_file: u64,
        avail_page_file: u64,
        total_virtual: u64,
        avail_virtual: u64,
        avail_extended_virtual: u64,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(dir: *const u16, available: *mut u64, total: *mut u64, free: *mut u64) -> i32;
        fn GlobalMemoryStatusEx(status: *mut MemoryStatus) -> i32;
        fn GetCurrentThread() -> isize;
        fn SetThreadPriority(thread: isize, priority: i32) -> i32;
        fn SetThreadExecutionState(flags: u32) -> u32;
    }

    const THREAD_PRIORITY_BELOW_NORMAL: i32 = -1;
    const ES_CONTINUOUS: u32 = 0x8000_0000;
    const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;

    pub fn free_space(dir: &Path) -> Option<u64> {
        let path: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
        let mut available = 0u64;
        // SAFETY: `path` ends in a zero; the numbers that are not needed may be null.
        let ok = unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut available, std::ptr::null_mut(), std::ptr::null_mut()) };
        (ok != 0).then_some(available)
    }

    pub fn same_disk(a: &Path, b: &Path) -> bool {
        // `C:` or `\\server\share`, after links are followed.
        let disk = |p: &Path| {
            let p = p.canonicalize().ok()?;
            let Some(Component::Prefix(prefix)) = p.components().next() else { return None };
            Some(match prefix.kind() {
                Prefix::Disk(d) | Prefix::VerbatimDisk(d) => (d as char).to_ascii_uppercase().to_string(),
                other => format!("{other:?}").to_uppercase(),
            })
        };
        matches!((disk(a), disk(b)), (Some(a), Some(b)) if a == b)
    }

    pub fn total_memory() -> Option<u64> {
        // SAFETY: `s` has the layout of MEMORYSTATUSEX and says how long it is.
        unsafe {
            let mut s: MemoryStatus = std::mem::zeroed();
            s.length = std::mem::size_of::<MemoryStatus>() as u32;
            (GlobalMemoryStatusEx(&mut s) != 0).then_some(s.total_phys)
        }
    }

    pub fn background_thread() {
        // SAFETY: the pseudo handle of the calling thread is always valid.
        unsafe {
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
        }
    }

    pub struct Awake;

    impl Awake {
        pub fn new() -> Self {
            // SAFETY: a flag of the calling thread, taken back in `drop`.
            if unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) } == 0 {
                log::warn!("the computer may fall asleep during the run");
            }
            Self
        }
    }

    impl Drop for Awake {
        fn drop(&mut self) {
            // SAFETY: see `new`.
            unsafe {
                SetThreadExecutionState(ES_CONTINUOUS);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_computer_answers() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(free_space(&tmp.path().join("not/there/yet")).unwrap() > 1_000_000);
        assert!(same_disk(tmp.path(), &tmp.path().join("new folder")));
        let memory = total_memory().unwrap();
        assert!((1 << 30..1 << 45).contains(&memory), "{memory} bytes");
        background_thread();
        drop(Awake::new());
    }
}

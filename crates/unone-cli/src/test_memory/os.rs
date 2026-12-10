//! What the OS reports about memory: the machine's total and available
//! memory, what a process uses now, and a finished process's peak.

#[cfg(not(any(windows, unix)))]
pub use other::{memory, using, wait_with_peak};
#[cfg(unix)]
pub use unix::{memory, using, wait_with_peak};
#[cfg(windows)]
pub use windows::{memory, using, wait_with_peak};

#[cfg(windows)]
mod windows {
    use crate::test_memory::Memory;
    use std::{
        io,
        os::windows::io::AsRawHandle,
        process::{Child, ExitStatus},
    };
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE},
        System::{
            ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
            SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
            Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ},
        },
    };

    pub fn memory() -> Option<Memory> {
        // SAFETY: MEMORYSTATUSEX is plain data; dwLength is set as the call requires.
        let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        status.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        (unsafe { GlobalMemoryStatusEx(&mut status) } != 0).then_some(Memory { total: status.ullTotalPhys, available: status.ullAvailPhys })
    }

    fn counters(process: HANDLE) -> Option<PROCESS_MEMORY_COUNTERS> {
        // SAFETY: plain data, with cb set to its size; the handle is valid for the call.
        let mut counters: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
        counters.cb = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        (unsafe { GetProcessMemoryInfo(process, &mut counters, counters.cb) } != 0).then_some(counters)
    }

    pub fn using(pid: u32) -> Option<u64> {
        // SAFETY: the handle is checked and closed here.
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, 0, pid) };
        if process.is_null() {
            return None;
        }
        let read = counters(process);
        unsafe { CloseHandle(process) };
        read.map(|counters| counters.WorkingSetSize as u64)
    }

    pub fn wait_with_peak(child: &mut Child) -> io::Result<(ExitStatus, Option<u64>)> {
        let status = child.wait()?;
        // The ended process keeps its counters while its handle is open.
        Ok((status, counters(child.as_raw_handle() as HANDLE).map(|counters| counters.PeakWorkingSetSize as u64)))
    }
}

#[cfg(unix)]
mod unix {
    use crate::test_memory::Memory;
    use std::{
        io,
        os::unix::process::ExitStatusExt,
        process::{Child, ExitStatus},
    };

    pub fn wait_with_peak(child: &mut Child) -> io::Result<(ExitStatus, Option<u64>)> {
        let pid = child.id() as libc::pid_t;
        let mut status: libc::c_int = 0;
        // SAFETY: rusage is plain data that wait4 fills.
        let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
        loop {
            if unsafe { libc::wait4(pid, &mut status, 0, &mut usage) } == pid {
                break;
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
        // Linux counts the peak in KiB, macOS in bytes.
        let scale = if cfg!(target_vendor = "apple") { 1 } else { 1024 };
        Ok((ExitStatus::from_raw(status), u64::try_from(usage.ru_maxrss).ok().map(|peak| peak * scale)))
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    fn kib(text: &str, key: &str) -> Option<u64> {
        let line = text.lines().find(|line| line.starts_with(key))?;
        line[key.len()..].trim().trim_end_matches("kB").trim().parse::<u64>().ok().map(|kib| kib * 1024)
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub fn memory() -> Option<Memory> {
        let text = std::fs::read_to_string("/proc/meminfo").ok()?;
        Some(Memory { total: kib(&text, "MemTotal:")?, available: kib(&text, "MemAvailable:")? })
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub fn using(pid: u32) -> Option<u64> {
        kib(&std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?, "VmRSS:")
    }

    #[cfg(target_vendor = "apple")]
    fn sysctl<T: Copy>(name: &str) -> Option<T> {
        let name = std::ffi::CString::new(name).ok()?;
        let mut value = std::mem::MaybeUninit::<T>::uninit();
        let mut size = size_of::<T>();
        // SAFETY: the buffer holds size bytes; the call writes at most that.
        let read = unsafe { libc::sysctlbyname(name.as_ptr(), value.as_mut_ptr().cast(), &mut size, std::ptr::null_mut(), 0) };
        (read == 0 && size == size_of::<T>()).then(|| unsafe { value.assume_init() })
    }

    #[cfg(target_vendor = "apple")]
    pub fn memory() -> Option<Memory> {
        let total: u64 = sysctl("hw.memsize")?;
        // The share of memory the kernel counts as available, in percent.
        let level: libc::c_int = sysctl("kern.memorystatus_level")?;
        Some(Memory { total, available: total / 100 * u64::try_from(level.clamp(0, 100)).ok()? })
    }

    #[cfg(target_vendor = "apple")]
    pub fn using(pid: u32) -> Option<u64> {
        // SAFETY: proc_taskinfo is plain data and the call writes at most its size.
        let mut info: libc::proc_taskinfo = unsafe { std::mem::zeroed() };
        let size = size_of::<libc::proc_taskinfo>() as libc::c_int;
        let read = unsafe {
            libc::proc_pidinfo(pid as libc::c_int, libc::PROC_PIDTASKINFO, 0, (&mut info as *mut libc::proc_taskinfo).cast(), size)
        };
        (read == size).then_some(info.pti_resident_size)
    }

    #[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
    pub fn memory() -> Option<Memory> {
        None
    }

    #[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
    pub fn using(_pid: u32) -> Option<u64> {
        None
    }
}

#[cfg(not(any(windows, unix)))]
mod other {
    use crate::test_memory::Memory;
    use std::{
        io,
        process::{Child, ExitStatus},
    };
    pub fn memory() -> Option<Memory> {
        None
    }
    pub fn using(_pid: u32) -> Option<u64> {
        None
    }
    pub fn wait_with_peak(child: &mut Child) -> io::Result<(ExitStatus, Option<u64>)> {
        Ok((child.wait()?, None))
    }
}

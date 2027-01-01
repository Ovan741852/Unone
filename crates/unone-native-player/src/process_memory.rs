//! What the whole process holds.

/// The bytes the system counts as this process's own: what it ends an app for when there are too many.
#[cfg(target_vendor = "apple")]
pub(crate) fn held() -> Option<u64> {
    unsafe extern "C" {
        static mach_task_self_: u32;
        fn task_info(task: u32, flavor: u32, info: *mut u32, count: *mut u32) -> i32;
    }
    // task_vm_info up to phys_footprint, its last field here.
    const TASK_VM_INFO: u32 = 22;
    let (mut info, mut count) = ([0u32; 38], 38);
    // Safety: `count` says how much `info` holds.
    let done = unsafe { task_info(mach_task_self_, TASK_VM_INFO, info.as_mut_ptr(), &mut count) };
    (done == 0 && count >= 38).then(|| u64::from(info[36]) | u64::from(info[37]) << 32)
}

#[cfg(any(target_os = "android", target_os = "linux"))]
pub(crate) fn held() -> Option<u64> {
    let pages: u64 = std::fs::read_to_string("/proc/self/statm").ok()?.split(' ').nth(1)?.parse().ok()?;
    Some(pages * 4096)
}

#[cfg(not(any(target_vendor = "apple", target_os = "android", target_os = "linux")))]
pub(crate) fn held() -> Option<u64> {
    None
}

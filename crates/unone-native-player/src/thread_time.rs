//! How long the processor worked for this thread. A machine busy with other programs lets a thread wait, which time on
//! the clock does not tell apart from work.
use std::time::Duration;

/// Since the thread began. None where the system tells it only in steps longer than a frame.
#[cfg(unix)]
pub(crate) fn thread_time() -> Option<Duration> {
    #[repr(C)]
    struct TimeSpec {
        seconds: std::ffi::c_long,
        nanoseconds: std::ffi::c_long,
    }
    unsafe extern "C" {
        fn clock_gettime(clock: std::ffi::c_int, time: *mut TimeSpec) -> std::ffi::c_int;
    }
    const THREAD_CLOCK: std::ffi::c_int = if cfg!(target_vendor = "apple") { 16 } else { 3 };
    let mut time = TimeSpec { seconds: 0, nanoseconds: 0 };
    let told = unsafe { clock_gettime(THREAD_CLOCK, &mut time) } == 0;
    told.then(|| Duration::new(time.seconds as u64, time.nanoseconds as u32))
}

#[cfg(not(unix))]
pub(crate) fn thread_time() -> Option<Duration> {
    None
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_thread_that_waits_does_not_work() {
        let begun = thread_time().unwrap();
        std::thread::sleep(Duration::from_millis(30));
        assert!(thread_time().unwrap() - begun < Duration::from_millis(15));
    }
}

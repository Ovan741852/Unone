//! One replay in its own worker process (`replay scenario-worker`), under
//! the request's deadline. On Windows a Job object also kills the worker if
//! this process dies first.
use anyhow::{Result, anyhow, bail};
use serde_json::Value;
use std::{
    io::Write,
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use super::{Request, read_json, status_report};

#[cfg(windows)]
mod worker_lifetime {
    use super::*;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE},
        System::JobObjects::*,
    };
    pub(super) struct Guard(HANDLE);
    impl Drop for Guard {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
    pub(super) fn bind(child: &std::process::Child) -> Result<Guard> {
        // Non-inheritable, unnamed handle. Only the parent owns the Job.
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        let guard = Guard(handle);
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let configured = unsafe {
            SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &limits as *const _ as *const _,
                std::mem::size_of_val(&limits) as u32,
            )
        };
        if configured == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        if unsafe { AssignProcessToJobObject(handle, child.as_raw_handle()) } == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(guard)
    }
}

pub(super) fn isolated(project: &Path, path: &Path) -> Result<Value> {
    let raw = read_json(path)?;
    let request: Request = serde_json::from_value(raw.clone())?;
    if !(1..=60000).contains(&request.timeout_ms) {
        bail!("timeoutMs must be 1..60000");
    }
    let mut input = tempfile::NamedTempFile::new()?;
    serde_json::to_writer(&mut input, &raw)?;
    input.flush()?;
    let output = tempfile::NamedTempFile::new()?;
    // Parent ownership ensures a killed worker cannot strand its staged assets.
    let staging = tempfile::tempdir()?;
    let mut child = spawn_worker(project, input.path(), output.path(), request.timeout_ms, staging.path())?;
    // Closing this non-inheritable Job handle kills the child if this parent
    // exits or crashes. Other targets also have the worker's own watchdog.
    #[cfg(windows)]
    let _lifetime = match worker_lifetime::bind(&child) {
        Ok(guard) => guard,
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
    };
    wait(&mut child, output.path(), request.timeout_ms)
}

fn spawn_worker(project: &Path, input: &Path, output: &Path, timeout_ms: u64, staging: &Path) -> Result<Child> {
    Ok(Command::new(std::env::current_exe()?)
        .args(["--project"])
        .arg(project.canonicalize()?)
        .args(["--json", "replay", "scenario-worker", "--request"])
        .arg(input)
        .arg("--output")
        .arg(output)
        .arg("--timeout-ms")
        .arg(timeout_ms.to_string())
        .env("UNONE_REPLAY_TEMP_ROOT", staging)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?)
}

/// The worker's report, or a timeout or failure report; a timed-out worker
/// is killed.
fn wait(child: &mut Child, output: &Path, timeout_ms: u64) -> Result<Value> {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            if !status.success() {
                if status.code() == Some(124) {
                    return Ok(status_report(
                        "incomplete",
                        "timeoutMs expired: the worker stopped itself before its parent did; no successful replay verdict",
                    ));
                }
                return Ok(status_report(
                    "execution_failed",
                    "Isolated worker failed; inspect request/schema/project with replay fingerprint",
                ));
            }
            let envelope = read_json(output)?;
            return envelope.get("value").cloned().filter(|v| !v.is_null()).ok_or_else(|| anyhow!("Worker returned no report: {envelope}"));
        }
        if start.elapsed() >= Duration::from_millis(timeout_ms) {
            child.kill()?;
            child.wait()?;
            return Ok(status_report(
                "incomplete",
                "timeoutMs expired, including staging/start/restore/update/inspection; no successful replay verdict",
            ));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

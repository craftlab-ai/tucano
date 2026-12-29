//! Subprocess lifecycle hardening: Windows Job Objects for deterministic tree-kill,
//! `CREATE_NO_WINDOW` helper, and bounded stderr ring buffer for diagnostics.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{ChildStderr, Command};

const STDERR_RING_CAP: usize = 32;
const STDERR_LINE_MAX_CHARS: usize = 400;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[cfg(target_os = "windows")]
mod win {
    use std::ffi::c_void;

    pub type Handle = *mut c_void;

    pub const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION: i32 = 9;
    pub const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;
    pub const PROCESS_TERMINATE: u32 = 0x0001;
    pub const PROCESS_SET_QUOTA: u32 = 0x0100;

    #[repr(C)]
    #[derive(Default)]
    #[allow(dead_code)]
    pub struct JobObjectBasicLimitInformation {
        pub per_process_user_time_limit: i64,
        pub per_job_user_time_limit: i64,
        pub limit_flags: u32,
        pub minimum_working_set_size: usize,
        pub maximum_working_set_size: usize,
        pub active_process_limit: u32,
        pub affinity: usize,
        pub priority_class: u32,
        pub scheduling_class: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    #[allow(dead_code)]
    pub struct IoCounters {
        pub read_operation_count: u64,
        pub write_operation_count: u64,
        pub other_operation_count: u64,
        pub read_transfer_count: u64,
        pub write_transfer_count: u64,
        pub other_transfer_count: u64,
    }

    #[repr(C)]
    #[derive(Default)]
    #[allow(dead_code)]
    pub struct JobObjectExtendedLimitInformation {
        pub basic_limit_information: JobObjectBasicLimitInformation,
        pub io_info: IoCounters,
        pub process_memory_limit: usize,
        pub job_memory_limit: usize,
        pub peak_process_memory_used: usize,
        pub peak_job_memory_used: usize,
    }

    #[link(name = "kernel32")]
    extern "system" {
        pub fn CreateJobObjectW(job_attributes: *mut c_void, name: *const u16) -> Handle;
        pub fn SetInformationJobObject(
            job: Handle,
            job_object_information_class: i32,
            job_object_information: *const c_void,
            job_object_information_length: u32,
        ) -> i32;
        pub fn AssignProcessToJobObject(job: Handle, process: Handle) -> i32;
        pub fn OpenProcess(
            desired_access: u32,
            inherit_handle: i32,
            process_id: u32,
        ) -> Handle;
        pub fn CloseHandle(object: Handle) -> i32;
    }

    pub struct OwnedHandle(Handle);

    // Windows kernel handles (job/process objects) are safe to transfer across threads
    // and share when only closed on Drop via OwnedHandle.
    unsafe impl Send for OwnedHandle {}
    unsafe impl Sync for OwnedHandle {}

    impl OwnedHandle {
        pub fn from_raw(raw: Handle) -> Option<Self> {
            if raw.is_null() {
                None
            } else {
                Some(Self(raw))
            }
        }

        pub fn as_raw(&self) -> Handle {
            self.0
        }
    }

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` is uniquely owned by this `OwnedHandle` and non-null.
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    pub fn create_kill_on_close_job() -> Option<OwnedHandle> {
        // SAFETY: Passing null attributes and null name creates an unnamed private job object.
        let job = OwnedHandle::from_raw(unsafe {
            CreateJobObjectW(std::ptr::null_mut(), std::ptr::null())
        })?;

        let info = JobObjectExtendedLimitInformation {
            basic_limit_information: JobObjectBasicLimitInformation {
                limit_flags: JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                ..Default::default()
            },
            ..Default::default()
        };

        // SAFETY: `job` is a valid job object handle and `info` has exact Windows ABI layout.
        let ok = unsafe {
            SetInformationJobObject(
                job.as_raw(),
                JOB_OBJECT_EXTENDED_LIMIT_INFORMATION,
                (&info as *const JobObjectExtendedLimitInformation).cast::<c_void>(),
                std::mem::size_of::<JobObjectExtendedLimitInformation>() as u32,
            )
        };
        if ok == 0 {
            return None;
        }
        Some(job)
    }

    pub fn attach_pid_to_job(pid: u32) -> Option<OwnedHandle> {
        if pid == 0 {
            return None;
        }
        let job = create_kill_on_close_job()?;
        // SAFETY: Requests only the rights required by AssignProcessToJobObject.
        let process = OwnedHandle::from_raw(unsafe {
            OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid)
        })?;
        // SAFETY: Both `job` and `process` are valid, non-null handles owned in this scope.
        let ok = unsafe { AssignProcessToJobObject(job.as_raw(), process.as_raw()) };
        if ok == 0 {
            return None;
        }
        Some(job)
    }
}

/// Guards a spawned subprocess tree. On Windows, dropping this guard closes a
/// `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` Job Object, terminating the entire tree
/// (including `.cmd` -> `node.exe`, Chromium helpers, and MCP children).
pub struct ProcessGuard {
    #[cfg(target_os = "windows")]
    _job: win::OwnedHandle,
}

/// Attaches `pid` to a dedicated Windows Job Object configured to kill all descendant
/// processes when the returned `ProcessGuard` is dropped. Returns `None` on non-Windows
/// platforms or if the OS denies job assignment (callers should still use `kill_on_drop`).
pub fn attach_child_pid(pid: u32) -> Option<ProcessGuard> {
    #[cfg(target_os = "windows")]
    {
        let job = win::attach_pid_to_job(pid)?;
        Some(ProcessGuard { _job: job })
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = pid;
        None
    }
}

/// Configures a `tokio::process::Command` with `CREATE_NO_WINDOW` on Windows.
pub fn apply_no_window(cmd: &mut Command) {
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);
    #[cfg(not(target_os = "windows"))]
    let _ = cmd;
}

/// Configures a `std::process::Command` with `CREATE_NO_WINDOW` on Windows.
#[allow(dead_code)]
pub fn apply_no_window_std(cmd: &mut std::process::Command) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(target_os = "windows"))]
    let _ = cmd;
}

/// Bounded ring buffer retaining the last 32 non-empty stderr lines for diagnostics.
#[derive(Debug, Clone, Default)]
pub struct StderrRing {
    lines: Arc<Mutex<VecDeque<String>>>,
}

impl StderrRing {
    fn push_line(&self, raw: &str) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return;
        }
        let line = if trimmed.chars().count() > STDERR_LINE_MAX_CHARS {
            let mut s: String = trimmed
                .chars()
                .take(STDERR_LINE_MAX_CHARS.saturating_sub(1))
                .collect();
            s.push('…');
            s
        } else {
            trimmed.to_string()
        };

        let mut guard = self
            .lines
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.push_back(line);
        while guard.len() > STDERR_RING_CAP {
            guard.pop_front();
        }
    }

    /// Returns the buffered stderr lines joined with `\n`, or an empty string if none.
    pub fn snapshot(&self) -> String {
        let guard = self
            .lines
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Spawns a background Tokio task draining `stderr` into a bounded [`StderrRing`].
pub fn spawn_stderr_reader(stderr: ChildStderr) -> StderrRing {
    let ring = StderrRing::default();
    let writer_ring = ring.clone();
    tokio::spawn(async move {
        let mut lines = BufReader::new(stderr).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            writer_ring.push_line(&line);
        }
    });
    ring
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stderr_ring_truncates_to_capacity_and_skips_blanks() {
        let ring = StderrRing::default();
        ring.push_line("   ");
        ring.push_line("\r\n");
        assert!(ring.snapshot().is_empty());

        for i in 1..=40 {
            ring.push_line(&format!("linha {}", i));
        }
        let snap = ring.snapshot();
        let kept: Vec<&str> = snap.lines().collect();
        assert_eq!(kept.len(), STDERR_RING_CAP);
        assert_eq!(kept.first().copied(), Some("linha 9"));
        assert_eq!(kept.last().copied(), Some("linha 40"));
    }

    #[test]
    fn stderr_ring_truncates_long_utf8_lines_safely() {
        let ring = StderrRing::default();
        let long = "ação-".repeat(120);
        ring.push_line(&long);
        let snap = ring.snapshot();
        assert_eq!(snap.chars().count(), STDERR_LINE_MAX_CHARS);
        assert!(snap.ends_with('…'));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_job_object_layout_and_creation() {
        #[cfg(target_pointer_width = "64")]
        assert_eq!(
            std::mem::size_of::<win::JobObjectExtendedLimitInformation>(),
            144
        );
        #[cfg(target_pointer_width = "32")]
        assert_eq!(
            std::mem::size_of::<win::JobObjectExtendedLimitInformation>(),
            112
        );
        assert!(win::create_kill_on_close_job().is_some());
        assert!(attach_child_pid(0).is_none());
    }
}

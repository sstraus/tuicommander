//! Ownership of an isolated subprocess group (Unix) or kill-on-close job (Windows).

use std::io;
use std::process::Command;

pub(crate) struct ProcessTree {
    #[cfg(unix)]
    group: Option<u32>,
    #[cfg(windows)]
    job: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(unix)]
impl ProcessTree {
    pub(crate) fn prepare(cmd: &mut Command) -> io::Result<Self> {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
        Ok(Self { group: None })
    }

    pub(crate) fn assign(&mut self, child: &std::process::Child) -> io::Result<()> {
        self.group = Some(child.id());
        Ok(())
    }

    pub(crate) fn assign_tokio(&mut self, child: &tokio::process::Child) -> io::Result<()> {
        self.group = child.id();
        Ok(())
    }
}

#[cfg(windows)]
impl ProcessTree {
    pub(crate) fn prepare(cmd: &mut Command) -> io::Result<Self> {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::JobObjects::{
            CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        };
        use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};

        // Rust's Child does not expose its primary thread on stable Windows.
        // Suspend creation so no launcher can fork before job assignment.
        cmd.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);

        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = Self { job: handle };
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let ok = unsafe {
            SetInformationJobObject(
                job.job,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&limits).cast(),
                std::mem::size_of_val(&limits) as u32,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }

    pub(crate) fn assign(&mut self, child: &std::process::Child) -> io::Result<()> {
        use std::os::windows::io::AsRawHandle;
        self.assign_handle(child.as_raw_handle(), child.id())
    }

    pub(crate) fn assign_tokio(&mut self, child: &tokio::process::Child) -> io::Result<()> {
        let (Some(handle), Some(pid)) = (child.raw_handle(), child.id()) else {
            return Err(io::Error::other("child already exited"));
        };
        self.assign_handle(handle, pid)
    }

    fn assign_handle(&self, handle: std::os::windows::io::RawHandle, pid: u32) -> io::Result<()> {
        use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;

        if unsafe { AssignProcessToJobObject(self.job, handle) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Self::resume_primary_thread(pid)
    }

    fn resume_primary_thread(pid: u32) -> io::Result<()> {
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
        };
        use windows_sys::Win32::System::Threading::{
            OpenThread, ResumeThread, THREAD_SUSPEND_RESUME,
        };

        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let mut entry = THREADENTRY32 {
            dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        let mut found = None;
        let mut has_entry = unsafe { Thread32First(snapshot, &mut entry) };
        while has_entry != 0 {
            if entry.th32OwnerProcessID == pid {
                found = Some(entry.th32ThreadID);
                break;
            }
            has_entry = unsafe { Thread32Next(snapshot, &mut entry) };
        }
        unsafe { CloseHandle(snapshot) };
        let thread_id = found.ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "child primary thread not found")
        })?;
        let thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, thread_id) };
        if thread.is_null() {
            return Err(io::Error::last_os_error());
        }
        let previous_count = unsafe { ResumeThread(thread) };
        let error = if previous_count == u32::MAX {
            Some(io::Error::last_os_error())
        } else if previous_count != 1 {
            Some(io::Error::other(format!(
                "child primary thread had suspend count {previous_count}"
            )))
        } else {
            None
        };
        unsafe { CloseHandle(thread) };
        if let Some(error) = error {
            return Err(error);
        }
        Ok(())
    }
}

impl ProcessTree {
    /// A successful plugin call may leave Unix descendants behind. Windows
    /// cannot detach members from the job: closing it still kills them.
    pub(crate) fn detach(self) {
        #[cfg(unix)]
        {
            let mut tree = self;
            tree.group = None;
        }
        #[cfg(windows)]
        drop(self);
    }
}

impl Drop for ProcessTree {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(pid) = self.group {
            // Created with process_group(0); never signal the caller's group.
            unsafe { libc::kill(-(pid as libc::pid_t), libc::SIGKILL) };
        }
        #[cfg(windows)]
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.job);
        }
    }
}

// SAFETY: the job handle is owned, never borrowed; assignment requires
// exclusive access and drop closes it exactly once.
#[cfg(windows)]
unsafe impl Send for ProcessTree {}

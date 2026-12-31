//! Native process birth tokens for the identified terminal writer protocol.
//! Contract: docs/backend/agent-state-detection.md in the application repository.

#[cfg(target_os = "macos")]
pub fn started(pid: u32) -> Option<u64> {
    use libc;
    // KERN_PROC_PID's 64-bit Darwin kinfo_proc: timeval at 0, PID at 40.
    let mut mib = [
        libc::CTL_KERN,
        libc::KERN_PROC,
        libc::KERN_PROC_PID,
        pid.try_into().ok()?,
    ];
    let mut storage = [0u64; 81];
    let mut len = std::mem::size_of_val(&storage);
    // SAFETY: mib and the aligned, initialized output buffer have the stated sizes.
    if unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            4,
            storage.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    } != 0
        || len < 44
    {
        return None;
    }
    let bytes = unsafe {
        std::slice::from_raw_parts(
            storage.as_ptr().cast::<u8>(),
            std::mem::size_of_val(&storage),
        )
    };
    if u32::from_ne_bytes(bytes[40..44].try_into().ok()?) != pid {
        return None;
    }
    let seconds = i64::from_ne_bytes(bytes[..8].try_into().ok()?);
    let micros = i32::from_ne_bytes(bytes[8..12].try_into().ok()?);
    u64::try_from(seconds)
        .ok()?
        .checked_mul(1_000_000)?
        .checked_add(u64::try_from(micros).ok()?)
}

#[cfg(target_os = "linux")]
pub fn started(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // Field 22, after the parenthesized comm (which can itself contain spaces).
    stat.get(stat.rfind(')')? + 1..)?
        .split_whitespace()
        .nth(19)?
        .parse()
        .ok()
}

#[cfg(windows)]
pub fn started(pid: u32) -> Option<u64> {
    use std::ffi::c_void;
    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn GetProcessTimes(
            process: *mut c_void,
            created: *mut FileTime,
            exited: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }
    // SAFETY: query-only access, valid initialized outputs, handle closed once.
    unsafe {
        let handle = OpenProcess(0x1000, 0, pid); // PROCESS_QUERY_LIMITED_INFORMATION
        if handle.is_null() {
            return None;
        }
        let (mut created, mut exited, mut kernel, mut user) = (
            FileTime::default(),
            FileTime::default(),
            FileTime::default(),
            FileTime::default(),
        );
        let ok = GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user);
        CloseHandle(handle);
        (ok != 0).then(|| (u64::from(created.high) << 32) | u64::from(created.low))
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
pub fn started(_pid: u32) -> Option<u64> {
    None
}

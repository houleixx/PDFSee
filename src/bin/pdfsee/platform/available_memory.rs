// Approximate reclaimable physical memory. Called on the render worker only.
#[cfg(target_os = "macos")]
#[allow(deprecated)]
pub fn bytes() -> Option<u64> {
    use std::sync::OnceLock;
    static HOST: OnceLock<libc::mach_port_t> = OnceLock::new();
    // SAFETY: retain one process-wide host send right. The buffer and count
    // use the same SDK layout, and we read the fields only on success.
    unsafe {
        let host = *HOST.get_or_init(|| libc::mach_host_self());
        let mut info: libc::vm_statistics64 = std::mem::zeroed();
        let mut count = libc::HOST_VM_INFO64_COUNT;
        let status = libc::host_statistics64(
            host,
            libc::HOST_VM_INFO64,
            std::ptr::addr_of_mut!(info).cast(),
            &mut count,
        );
        let size = libc::sysconf(libc::_SC_PAGESIZE);
        if status != libc::KERN_SUCCESS || count < 3 || size <= 0 {
            return None;
        }
        Some((u64::from(info.free_count) + u64::from(info.inactive_count)) * size as u64)
    }
}

#[cfg(windows)]
pub fn bytes() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: the structure contains only integers and dwLength identifies its size.
    unsafe {
        let mut status: MEMORYSTATUSEX = std::mem::zeroed();
        status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        (GlobalMemoryStatusEx(&mut status) != 0).then_some(status.ullAvailPhys)
    }
}

#[cfg(target_os = "linux")]
pub fn bytes() -> Option<u64> {
    std::fs::read_to_string("/proc/meminfo")
        .ok()?
        .lines()
        .find_map(|line| line.strip_prefix("MemAvailable:"))?
        .split_whitespace()
        .next()?
        .parse::<u64>()
        .ok()?
        .checked_mul(1024)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub fn bytes() -> Option<u64> {
    None
}

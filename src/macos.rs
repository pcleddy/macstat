#[cfg(not(target_os = "macos"))]
compile_error!("macstat supports macOS only");

use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::fmt;
use std::mem::{size_of, MaybeUninit};
use std::time::Instant;

type KernReturn = c_int;
type MachPort = c_uint;
type MachMsgTypeNumber = c_uint;
type VmSize = c_uint;

const KERN_SUCCESS: KernReturn = 0;
const HOST_VM_INFO64: c_int = 4;
const PROC_PIDTHREADINFO: c_int = 5;
const PROC_PIDLISTTHREADS: c_int = 6;
const TH_STATE_RUNNING: i32 = 1;
const TH_STATE_UNINTERRUPTIBLE: i32 = 4;
const TH_FLAGS_IDLE: i32 = 0x2;
const RTM_IFINFO2: u8 = 0x12;
const IFF_LOOPBACK: i32 = 0x8;
const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
const K_CF_NUMBER_SINT64_TYPE: c_int = 4;

#[repr(C)]
#[derive(Clone, Copy)]
struct VmStatistics64 {
    free_count: u32,
    active_count: u32,
    inactive_count: u32,
    wire_count: u32,
    zero_fill_count: u64,
    reactivations: u64,
    pageins: u64,
    pageouts: u64,
    faults: u64,
    cow_faults: u64,
    lookups: u64,
    hits: u64,
    purges: u64,
    purgeable_count: u32,
    speculative_count: u32,
    decompressions: u64,
    compressions: u64,
    swapins: u64,
    swapouts: u64,
    compressor_page_count: u32,
    throttled_count: u32,
    external_page_count: u32,
    internal_page_count: u32,
    total_uncompressed_pages_in_compressor: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct XswUsage {
    total: u64,
    available: u64,
    used: u64,
    page_size: u32,
    encrypted: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ProcThreadInfo {
    user_time: u64,
    system_time: u64,
    cpu_usage: i32,
    policy: i32,
    run_state: i32,
    flags: i32,
    sleep_time: i32,
    current_priority: i32,
    priority: i32,
    max_priority: i32,
    name: [c_char; 64],
}

#[derive(Debug, Default)]
struct DiskCounters {
    bytes_read: u64,
    bytes_written: u64,
    read_operations: u64,
    write_operations: u64,
    read_time_ns: u64,
    write_time_ns: u64,
}

#[derive(Debug, Default)]
struct NetworkCounters {
    bytes_received: u64,
    bytes_sent: u64,
}

extern "C" {
    fn mach_host_self() -> MachPort;
    fn host_page_size(host: MachPort, page_size: *mut VmSize) -> KernReturn;
    fn host_statistics64(
        host: MachPort,
        flavor: c_int,
        host_info: *mut c_int,
        count: *mut MachMsgTypeNumber,
    ) -> KernReturn;
    fn sysctlbyname(
        name: *const c_char,
        old_value: *mut c_void,
        old_len: *mut usize,
        new_value: *mut c_void,
        new_len: usize,
    ) -> c_int;
    fn getloadavg(load_average: *mut f64, count: c_int) -> c_int;
    fn proc_listallpids(buffer: *mut c_void, buffer_size: c_int) -> c_int;
    fn proc_pidinfo(
        pid: c_int,
        flavor: c_int,
        argument: u64,
        buffer: *mut c_void,
        buffer_size: c_int,
    ) -> c_int;
    fn sysctl(
        name: *mut c_int,
        name_length: c_uint,
        old_value: *mut c_void,
        old_length: *mut usize,
        new_value: *mut c_void,
        new_length: usize,
    ) -> c_int;
}

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IOServiceMatching(name: *const c_char) -> *const c_void;
    fn IOServiceGetMatchingServices(
        main_port: MachPort,
        matching: *const c_void,
        iterator: *mut c_uint,
    ) -> KernReturn;
    fn IOIteratorNext(iterator: c_uint) -> c_uint;
    fn IOObjectRelease(object: c_uint) -> KernReturn;
    fn IORegistryEntryCreateCFProperty(
        entry: c_uint,
        key: *const c_void,
        allocator: *const c_void,
        options: c_uint,
    ) -> *const c_void;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFStringCreateWithCString(
        allocator: *const c_void,
        string: *const c_char,
        encoding: c_uint,
    ) -> *const c_void;
    fn CFDictionaryGetValue(dictionary: *const c_void, key: *const c_void) -> *const c_void;
    fn CFNumberGetValue(number: *const c_void, number_type: c_int, value: *mut c_void) -> u8;
    fn CFRelease(object: *const c_void);
}

struct IoObject(c_uint);

impl Drop for IoObject {
    fn drop(&mut self) {
        // SAFETY: this wrapper owns the IOKit object reference.
        let _ = unsafe { IOObjectRelease(self.0) };
    }
}

struct CfOwned(*const c_void);

impl Drop for CfOwned {
    fn drop(&mut self) {
        // SAFETY: this wrapper owns the Core Foundation reference.
        unsafe { CFRelease(self.0) };
    }
}

#[derive(Debug)]
pub struct MemorySnapshot {
    pub captured_at: Instant,
    pub page_size: u64,
    pub physical_bytes: u64,
    pub free_pages: u64,
    pub wired_pages: u64,
    pub compressed_pages: u64,
    pub pageins: u64,
    pub pageouts: u64,
    pub swap_used_bytes: u64,
    pub swap_total_bytes: u64,
    pub load_average: [f64; 3],
    pub runnable_processes: u64,
    pub blocked_threads: u64,
    pub disk_bytes_read: u64,
    pub disk_bytes_written: u64,
    pub disk_read_operations: u64,
    pub disk_write_operations: u64,
    pub disk_read_time_ns: u64,
    pub disk_write_time_ns: u64,
    pub network_bytes_received: u64,
    pub network_bytes_sent: u64,
}

#[derive(Debug)]
pub struct CollectionError(String);

impl fmt::Display for CollectionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for CollectionError {}

pub fn capture() -> Result<MemorySnapshot, CollectionError> {
    let captured_at = Instant::now();
    let host = unsafe { mach_host_self() };
    let page_size = read_page_size(host)?;
    let stats = read_vm_statistics(host)?;
    let disk = read_disk_counters()?;
    let network = read_network_counters()?;
    let (runnable_threads, blocked_threads) = read_scheduler_counts()?;
    let swap = read_swap_usage()?;

    Ok(MemorySnapshot {
        captured_at,
        page_size,
        physical_bytes: read_sysctl_u64(c"hw.memsize")?,
        free_pages: stats.free_count.into(),
        wired_pages: stats.wire_count.into(),
        compressed_pages: stats.compressor_page_count.into(),
        pageins: stats.pageins,
        pageouts: stats.pageouts,
        swap_used_bytes: swap.used,
        swap_total_bytes: swap.total,
        load_average: read_load_average()?,
        runnable_processes: runnable_threads,
        blocked_threads,
        disk_bytes_read: disk.bytes_read,
        disk_bytes_written: disk.bytes_written,
        disk_read_operations: disk.read_operations,
        disk_write_operations: disk.write_operations,
        disk_read_time_ns: disk.read_time_ns,
        disk_write_time_ns: disk.write_time_ns,
        network_bytes_received: network.bytes_received,
        network_bytes_sent: network.bytes_sent,
    })
}

fn read_load_average() -> Result<[f64; 3], CollectionError> {
    let mut averages = [0.0; 3];
    // SAFETY: the output array contains three writable doubles, matching `count`.
    let result = unsafe { getloadavg(averages.as_mut_ptr(), averages.len() as c_int) };
    if result == averages.len() as c_int {
        Ok(averages)
    } else {
        Err(CollectionError(format!(
            "getloadavg returned {result} values instead of 3"
        )))
    }
}

fn read_scheduler_counts() -> Result<(u64, u64), CollectionError> {
    // Asking with no buffer returns the number of PIDs needed at that instant.
    let required = unsafe { proc_listallpids(std::ptr::null_mut(), 0) };
    if required <= 0 {
        return Err(CollectionError(format!(
            "proc_listallpids failed: {}",
            std::io::Error::last_os_error()
        )));
    }

    // Leave room for processes created between the sizing and collection calls.
    let mut pids = vec![0_i32; required as usize + 32];
    let buffer_size = pids
        .len()
        .checked_mul(size_of::<i32>())
        .and_then(|size| c_int::try_from(size).ok())
        .ok_or_else(|| CollectionError("process list is too large".to_owned()))?;
    // SAFETY: `pids` is writable for exactly `buffer_size` bytes.
    let count = unsafe { proc_listallpids(pids.as_mut_ptr().cast(), buffer_size) };
    if count < 0 {
        return Err(CollectionError(format!(
            "proc_listallpids failed: {}",
            std::io::Error::last_os_error()
        )));
    }

    let mut runnable = 0_u64;
    let mut blocked = 0_u64;
    // libproc does not provide a sizing query for this flavor. Reuse a buffer
    // large enough for 4096 thread IDs per process (well beyond normal counts).
    let mut thread_ids = vec![0_u64; 4096];
    let thread_buffer_size = c_int::try_from(thread_ids.len() * size_of::<u64>())
        .map_err(|_| CollectionError("thread list buffer is too large".to_owned()))?;
    for &pid in pids.iter().take(count as usize).filter(|&&pid| pid > 0) {
        // SAFETY: `thread_ids` is writable for `thread_buffer_size` bytes.
        let bytes = unsafe {
            proc_pidinfo(
                pid,
                PROC_PIDLISTTHREADS,
                0,
                thread_ids.as_mut_ptr().cast(),
                thread_buffer_size,
            )
        };
        if bytes <= 0 {
            continue;
        }
        for &thread_id in thread_ids.iter().take(bytes as usize / size_of::<u64>()) {
            let mut info = MaybeUninit::<ProcThreadInfo>::zeroed();
            // SAFETY: `info` is the documented output type for this thread flavor.
            let info_bytes = unsafe {
                proc_pidinfo(
                    pid,
                    PROC_PIDTHREADINFO,
                    thread_id,
                    info.as_mut_ptr().cast(),
                    size_of::<ProcThreadInfo>() as c_int,
                )
            };
            if info_bytes != size_of::<ProcThreadInfo>() as c_int {
                continue;
            }
            // SAFETY: a full-sized successful result initialized the structure.
            let info = unsafe { info.assume_init() };
            if info.run_state == TH_STATE_RUNNING && info.flags & TH_FLAGS_IDLE == 0 {
                runnable = runnable.saturating_add(1);
            } else if info.run_state == TH_STATE_UNINTERRUPTIBLE {
                blocked = blocked.saturating_add(1);
            }
        }
        // Processes and threads can exit while being enumerated; failures are skipped.
    }
    Ok((runnable, blocked))
}

fn make_cf_string(value: &CStr) -> Result<CfOwned, CollectionError> {
    // SAFETY: `value` is NUL-terminated and UTF-8-compatible for these ASCII keys.
    let string = unsafe {
        CFStringCreateWithCString(std::ptr::null(), value.as_ptr(), K_CF_STRING_ENCODING_UTF8)
    };
    if string.is_null() {
        Err(CollectionError(format!(
            "cannot create Core Foundation string for {}",
            value.to_string_lossy()
        )))
    } else {
        Ok(CfOwned(string))
    }
}

fn cf_dictionary_u64(dictionary: *const c_void, key: &CfOwned) -> Option<u64> {
    // SAFETY: both pointers reference live Core Foundation objects for this call.
    let number = unsafe { CFDictionaryGetValue(dictionary, key.0) };
    if number.is_null() {
        return None;
    }
    let mut value = 0_i64;
    // SAFETY: the documented statistics values are CFNumbers and `value` is writable.
    let success = unsafe {
        CFNumberGetValue(
            number,
            K_CF_NUMBER_SINT64_TYPE,
            (&mut value as *mut i64).cast(),
        )
    };
    (success != 0 && value >= 0).then_some(value as u64)
}

fn read_disk_counters() -> Result<DiskCounters, CollectionError> {
    // SAFETY: the class name is a static NUL-terminated string.
    let matching = unsafe { IOServiceMatching(c"IOBlockStorageDriver".as_ptr()) };
    if matching.is_null() {
        return Err(CollectionError(
            "cannot create IOKit disk-service match".to_owned(),
        ));
    }

    let mut iterator = 0;
    // SAFETY: IOKit consumes `matching` and initializes `iterator` on success.
    let result = unsafe { IOServiceGetMatchingServices(0, matching, &mut iterator) };
    if result != KERN_SUCCESS {
        return Err(CollectionError(format!(
            "IOServiceGetMatchingServices failed with IOKit error {result}"
        )));
    }
    let iterator = IoObject(iterator);
    let statistics_key = make_cf_string(c"Statistics")?;
    let bytes_read_key = make_cf_string(c"Bytes (Read)")?;
    let bytes_written_key = make_cf_string(c"Bytes (Write)")?;
    let reads_key = make_cf_string(c"Operations (Read)")?;
    let writes_key = make_cf_string(c"Operations (Write)")?;
    let read_time_key = make_cf_string(c"Total Time (Read)")?;
    let write_time_key = make_cf_string(c"Total Time (Write)")?;
    let mut counters = DiskCounters::default();
    let mut devices = 0_u64;

    loop {
        // SAFETY: the iterator remains live for the duration of the loop.
        let service = unsafe { IOIteratorNext(iterator.0) };
        if service == 0 {
            break;
        }
        let service = IoObject(service);
        // SAFETY: `service` and the key are live; the returned reference is owned.
        let statistics = unsafe {
            IORegistryEntryCreateCFProperty(service.0, statistics_key.0, std::ptr::null(), 0)
        };
        if statistics.is_null() {
            continue;
        }
        let statistics = CfOwned(statistics);
        let Some(bytes_read) = cf_dictionary_u64(statistics.0, &bytes_read_key) else {
            continue;
        };
        devices = devices.saturating_add(1);
        counters.bytes_read = counters.bytes_read.saturating_add(bytes_read);
        counters.bytes_written = counters
            .bytes_written
            .saturating_add(cf_dictionary_u64(statistics.0, &bytes_written_key).unwrap_or(0));
        counters.read_operations = counters
            .read_operations
            .saturating_add(cf_dictionary_u64(statistics.0, &reads_key).unwrap_or(0));
        counters.write_operations = counters
            .write_operations
            .saturating_add(cf_dictionary_u64(statistics.0, &writes_key).unwrap_or(0));
        counters.read_time_ns = counters
            .read_time_ns
            .saturating_add(cf_dictionary_u64(statistics.0, &read_time_key).unwrap_or(0));
        counters.write_time_ns = counters
            .write_time_ns
            .saturating_add(cf_dictionary_u64(statistics.0, &write_time_key).unwrap_or(0));
    }

    if devices == 0 {
        Err(CollectionError(
            "no IOKit block-storage statistics are available".to_owned(),
        ))
    } else {
        Ok(counters)
    }
}

fn read_network_counters() -> Result<NetworkCounters, CollectionError> {
    // CTL_NET, PF_ROUTE, protocol 0, address family 0, NET_RT_IFLIST2, interface 0.
    let mut mib = [4, 17, 0, 0, 6, 0];
    let mut length = 0_usize;
    // SAFETY: MIB and output-length pointers are valid; a null output requests size.
    let sizing_result = unsafe {
        sysctl(
            mib.as_mut_ptr(),
            mib.len() as c_uint,
            std::ptr::null_mut(),
            &mut length,
            std::ptr::null_mut(),
            0,
        )
    };
    if sizing_result != 0 {
        return Err(CollectionError(format!(
            "network interface sysctl failed: {}",
            std::io::Error::last_os_error()
        )));
    }
    let mut buffer = vec![0_u8; length];
    // SAFETY: `buffer` is writable for `length` bytes and MIB remains valid.
    let result = unsafe {
        sysctl(
            mib.as_mut_ptr(),
            mib.len() as c_uint,
            buffer.as_mut_ptr().cast(),
            &mut length,
            std::ptr::null_mut(),
            0,
        )
    };
    if result != 0 {
        return Err(CollectionError(format!(
            "network interface sysctl failed: {}",
            std::io::Error::last_os_error()
        )));
    }

    let mut counters = NetworkCounters::default();
    let mut offset = 0_usize;
    while offset + 4 <= length {
        let message = &buffer[offset..length];
        let message_length = u16::from_ne_bytes([message[0], message[1]]) as usize;
        if message_length < 4 || message_length > message.len() {
            return Err(CollectionError(
                "network interface sysctl returned a malformed message".to_owned(),
            ));
        }
        if message[3] == RTM_IFINFO2 && message_length >= 112 {
            let flags =
                i32::from_ne_bytes(message[8..12].try_into().map_err(|_| {
                    CollectionError("network message has invalid flags".to_owned())
                })?);
            if flags & IFF_LOOPBACK == 0 {
                let received = u64::from_ne_bytes(message[96..104].try_into().map_err(|_| {
                    CollectionError("network message has invalid receive bytes".to_owned())
                })?);
                let sent = u64::from_ne_bytes(message[104..112].try_into().map_err(|_| {
                    CollectionError("network message has invalid send bytes".to_owned())
                })?);
                counters.bytes_received = counters.bytes_received.saturating_add(received);
                counters.bytes_sent = counters.bytes_sent.saturating_add(sent);
            }
        }
        offset += message_length;
    }
    Ok(counters)
}

fn read_page_size(host: MachPort) -> Result<u64, CollectionError> {
    let mut page_size = 0;
    // SAFETY: `page_size` points to writable storage of the API's required type.
    let result = unsafe { host_page_size(host, &mut page_size) };
    if result == KERN_SUCCESS {
        Ok(page_size.into())
    } else {
        Err(CollectionError(format!(
            "host_page_size failed with Mach error {result}"
        )))
    }
}

fn read_vm_statistics(host: MachPort) -> Result<VmStatistics64, CollectionError> {
    let mut stats = MaybeUninit::<VmStatistics64>::zeroed();
    let mut count = (size_of::<VmStatistics64>() / size_of::<c_int>()) as MachMsgTypeNumber;
    // SAFETY: `stats` is correctly aligned, writable, zero-initialized storage; `count`
    // describes that storage in natural-sized integer units as required by Mach.
    let result = unsafe {
        host_statistics64(
            host,
            HOST_VM_INFO64,
            stats.as_mut_ptr().cast::<c_int>(),
            &mut count,
        )
    };
    if result != KERN_SUCCESS {
        return Err(CollectionError(format!(
            "host_statistics64 failed with Mach error {result}"
        )));
    }
    // SAFETY: a successful call initialized the VM statistics structure.
    Ok(unsafe { stats.assume_init() })
}

fn read_sysctl_u64(name: &CStr) -> Result<u64, CollectionError> {
    let mut value = 0_u64;
    let mut length = size_of::<u64>();
    // SAFETY: the name is NUL-terminated and the output buffer and length are valid.
    let result = unsafe {
        sysctlbyname(
            name.as_ptr(),
            (&mut value as *mut u64).cast(),
            &mut length,
            std::ptr::null_mut(),
            0,
        )
    };
    if result == 0 && length == size_of::<u64>() {
        Ok(value)
    } else {
        Err(last_sysctl_error(name))
    }
}

fn read_swap_usage() -> Result<XswUsage, CollectionError> {
    let name = c"vm.swapusage";
    let mut usage = MaybeUninit::<XswUsage>::zeroed();
    let mut length = size_of::<XswUsage>();
    // SAFETY: the name is NUL-terminated and `usage` is a suitably sized, writable
    // buffer for the public `xsw_usage` structure.
    let result = unsafe {
        sysctlbyname(
            name.as_ptr(),
            usage.as_mut_ptr().cast(),
            &mut length,
            std::ptr::null_mut(),
            0,
        )
    };
    if result == 0 && length == size_of::<XswUsage>() {
        // SAFETY: successful sysctl initialized the complete structure.
        Ok(unsafe { usage.assume_init() })
    } else {
        Err(last_sysctl_error(name))
    }
}

fn last_sysctl_error(name: &CStr) -> CollectionError {
    CollectionError(format!(
        "sysctl {} failed: {}",
        name.to_string_lossy(),
        std::io::Error::last_os_error()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_struct_sizes_match_darwin_abi() {
        assert_eq!(size_of::<VmStatistics64>(), 152);
        assert_eq!(size_of::<XswUsage>(), 32);
        assert_eq!(size_of::<ProcThreadInfo>(), 112);
    }

    #[test]
    fn captures_plausible_snapshot() {
        let snapshot = capture().unwrap();
        assert!(snapshot.page_size > 0);
        assert!(snapshot.physical_bytes > 0);
        assert!(snapshot.load_average.iter().all(|value| value.is_finite()));
        assert!(snapshot.runnable_processes > 0);
    }
}

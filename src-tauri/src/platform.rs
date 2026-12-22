//! Small, audited platform-specific helpers.

#[derive(Default, Clone, Copy)]
pub struct MemBreakdown {
    /// Memory used by applications (anonymous, non-purgeable).
    pub app: u64,
    pub wired: u64,
    pub compressed: u64,
    /// File cache: reclaimable by the OS at any time.
    pub cached: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pressure {
    Normal,
    Warn,
    Critical,
}

impl Pressure {
    pub fn as_str(self) -> &'static str {
        match self {
            Pressure::Normal => "normal",
            Pressure::Warn => "warn",
            Pressure::Critical => "critical",
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::{MemBreakdown, Pressure};

    /// The OS's own verdict on thermals: "serious" means it is already
    /// throttling to protect the hardware.
    pub fn thermal_state() -> Option<&'static str> {
        use objc2_foundation::{NSProcessInfo, NSProcessInfoThermalState as T};
        let state = NSProcessInfo::processInfo().thermalState();
        Some(match state {
            T::Nominal => "nominal",
            T::Fair => "fair",
            T::Serious => "serious",
            T::Critical => "critical",
            _ => return None,
        })
    }
    use std::sync::OnceLock;

    #[repr(C)]
    #[derive(Default)]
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

    const HOST_VM_INFO64: i32 = 4;

    extern "C" {
        fn mach_host_self() -> u32;
        fn host_statistics64(host: u32, flavor: i32, info: *mut i32, count: *mut u32) -> i32;
    }

    fn host_port() -> u32 {
        // Cache the port: every mach_host_self() call adds a send right.
        static PORT: OnceLock<u32> = OnceLock::new();
        *PORT.get_or_init(|| unsafe { mach_host_self() })
    }

    pub fn mem_breakdown() -> Option<MemBreakdown> {
        let mut stats = VmStatistics64::default();
        let mut count = (std::mem::size_of::<VmStatistics64>() / std::mem::size_of::<i32>()) as u32;
        // SAFETY: `stats` is a properly sized, aligned repr(C) buffer and
        // `count` tells the kernel its size in integer_t units.
        let ret = unsafe {
            host_statistics64(
                host_port(),
                HOST_VM_INFO64,
                &mut stats as *mut _ as *mut i32,
                &mut count,
            )
        };
        if ret != 0 {
            return None;
        }
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        if page <= 0 {
            return None;
        }
        let page = page as u64;
        let app = (stats.internal_page_count as u64).saturating_sub(stats.purgeable_count as u64);
        Some(MemBreakdown {
            app: app * page,
            wired: stats.wire_count as u64 * page,
            compressed: stats.compressor_page_count as u64 * page,
            cached: (stats.external_page_count as u64 + stats.purgeable_count as u64) * page,
        })
    }

    pub fn pressure() -> Option<Pressure> {
        let mut level: libc::c_int = 0;
        let mut size = std::mem::size_of::<libc::c_int>();
        // SAFETY: the name is NUL-terminated and the output buffer matches `size`.
        let ret = unsafe {
            libc::sysctlbyname(
                c"kern.memorystatus_vm_pressure_level".as_ptr(),
                &mut level as *mut _ as *mut libc::c_void,
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        if ret != 0 {
            return None;
        }
        Some(match level {
            4 => Pressure::Critical,
            2 => Pressure::Warn,
            _ => Pressure::Normal,
        })
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::{MemBreakdown, Pressure};

    pub fn thermal_state() -> Option<&'static str> {
        None
    }

    /// Uses PSI (pressure stall information) when available: the share of
    /// time tasks were stalled waiting for memory over the last 10 s.
    pub fn pressure() -> Option<Pressure> {
        let s = std::fs::read_to_string("/proc/pressure/memory").ok()?;
        let some = s.lines().find(|l| l.starts_with("some"))?;
        let avg10: f32 = some
            .split_whitespace()
            .find_map(|kv| kv.strip_prefix("avg10="))?
            .parse()
            .ok()?;
        Some(if avg10 > 20.0 {
            Pressure::Critical
        } else if avg10 > 5.0 {
            Pressure::Warn
        } else {
            Pressure::Normal
        })
    }

    pub fn mem_breakdown() -> Option<MemBreakdown> {
        let s = std::fs::read_to_string("/proc/meminfo").ok()?;
        let get = |key: &str| -> u64 {
            s.lines()
                .find(|l| l.starts_with(key))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0)
                * 1024
        };
        let cached = get("Cached:") + get("Buffers:") + get("SReclaimable:");
        let total = get("MemTotal:");
        let free = get("MemFree:");
        let used = total.saturating_sub(free).saturating_sub(cached);
        Some(MemBreakdown {
            app: used.saturating_sub(get("Shmem:")),
            wired: get("Unevictable:") + get("Mlocked:"),
            compressed: 0,
            cached,
        })
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod imp {
    use super::{MemBreakdown, Pressure};
    pub fn pressure() -> Option<Pressure> {
        None
    }
    pub fn thermal_state() -> Option<&'static str> {
        None
    }
    pub fn mem_breakdown() -> Option<MemBreakdown> {
        None
    }
}

pub use imp::{mem_breakdown, pressure, thermal_state};

/// Current real user id; used to only ever act on the user's own processes.
pub fn current_uid() -> u32 {
    // SAFETY: getuid never fails.
    unsafe { libc::getuid() }
}

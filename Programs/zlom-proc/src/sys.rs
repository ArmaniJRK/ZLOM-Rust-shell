//! Warstwa systemowa: własne FFI do libc przez `extern "C"`
//! (zero zależności zewnętrznych, jak w ZLOM-ie). Deklarujemy tylko
//! funkcje naprawdę używane: kill(2), geteuid(2), setpriority(2),
//! getpriority(2), sysconf(3), setsid(2).

#[cfg(unix)]
mod ffi {
    use std::os::raw::{c_int, c_long};
    extern "C" {
        pub fn kill(pid: c_int, sig: c_int) -> c_int;
        pub fn geteuid() -> u32;
        pub fn setpriority(which: c_int, who: c_int, prio: c_int) -> c_int;
        pub fn getpriority(which: c_int, who: c_int) -> c_int;
        pub fn sysconf(name: c_int) -> c_long;
        pub fn setsid() -> c_int;
        #[cfg(target_os = "android")]
        pub fn __errno() -> *mut c_int;
        #[cfg(target_os = "macos")]
        pub fn __error() -> *mut c_int;
        #[cfg(not(any(target_os = "android", target_os = "macos")))]
        pub fn __errno_location() -> *mut c_int;
    }
}

/// PRIO_PROCESS z <sys/resource.h>.
pub const PRIO_PROCESS: i32 = 0;

#[cfg(unix)]
fn errno() -> i32 {
    #[cfg(target_os = "android")]
    unsafe {
        *ffi::__errno()
    }
    #[cfg(target_os = "macos")]
    unsafe {
        *ffi::__error()
    }
    #[cfg(not(any(target_os = "android", target_os = "macos")))]
    unsafe {
        *ffi::__errno_location()
    }
}

#[cfg(unix)]
fn clear_errno() {
    #[cfg(target_os = "android")]
    unsafe {
        *ffi::__errno() = 0;
    }
    #[cfg(target_os = "macos")]
    unsafe {
        *ffi::__error() = 0;
    }
    #[cfg(not(any(target_os = "android", target_os = "macos")))]
    unsafe {
        *ffi::__errno_location() = 0;
    }
}

pub fn errno_text(e: i32) -> String {
    let what = match e {
        1 => "brak uprawnień (EPERM)",
        3 => "nie ma takiego procesu (ESRCH)",
        13 => "odmowa dostępu (EACCES)",
        22 => "zły argument (EINVAL)",
        _ => "błąd systemowy",
    };
    format!("{what}, errno {e}")
}

/// Wysyła sygnał do procesu. Błąd zwraca errno.
#[cfg(unix)]
pub fn kill(pid: i32, sig: i32) -> Result<(), i32> {
    if unsafe { ffi::kill(pid, sig) } == 0 {
        Ok(())
    } else {
        Err(errno())
    }
}

#[cfg(not(unix))]
pub fn kill(_pid: i32, _sig: i32) -> Result<(), i32> {
    Err(1)
}

#[cfg(unix)]
pub fn geteuid() -> u32 {
    unsafe { ffi::geteuid() }
}

#[cfg(not(unix))]
pub fn geteuid() -> u32 {
    u32::MAX
}

/// Ustawia nice procesu (PRIO_PROCESS). Błąd zwraca errno.
#[cfg(unix)]
pub fn setpriority(pid: i32, nice: i32) -> Result<(), i32> {
    if unsafe { ffi::setpriority(PRIO_PROCESS, pid, nice) } == 0 {
        Ok(())
    } else {
        Err(errno())
    }
}

#[cfg(not(unix))]
pub fn setpriority(_pid: i32, _nice: i32) -> Result<(), i32> {
    Err(1)
}

/// Czyta nice procesu. getpriority zwraca -1 też przy błędzie,
/// więc errno zerujemy przed wywołaniem (jak każe man).
#[cfg(unix)]
pub fn getpriority(pid: i32) -> Result<i32, i32> {
    unsafe {
        clear_errno();
        let v = ffi::getpriority(PRIO_PROCESS, pid);
        let e = errno();
        if v == -1 && e != 0 {
            Err(e)
        } else {
            Ok(v)
        }
    }
}

#[cfg(not(unix))]
pub fn getpriority(_pid: i32) -> Result<i32, i32> {
    Err(1)
}

/// Ticki zegara na sekundę (_SC_CLK_TCK = 2 na Linuksie/Androidzie),
/// do przeliczania utime/stime/starttime z /proc. Fallback 100.
#[cfg(unix)]
pub fn clk_tck() -> u64 {
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    return 100;
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let v = unsafe { ffi::sysconf(2) };
    if v > 0 {
        v as u64
    } else {
        100
    }
}

#[cfg(not(unix))]
pub fn clk_tck() -> u64 {
    100
}

/// Rozmiar strony (_SC_PAGESIZE = 30 na Linuksie/Androidzie),
/// do przeliczania rss (w stronach) na bajty. Fallback 4096.
#[cfg(unix)]
pub fn page_size() -> u64 {
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    return 4096;
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let v = unsafe { ffi::sysconf(30) };
    if v > 0 {
        v as u64
    } else {
        4096
    }
}

#[cfg(not(unix))]
pub fn page_size() -> u64 {
    4096
}

/// setsid(2) — tylko do wywołania w pre_exec dziecka (detach).
/// Zwraca io::Error z errno, gdy się nie uda.
#[cfg(unix)]
pub fn setsid() -> std::io::Result<()> {
    if unsafe { ffi::setsid() } < 0 {
        Err(std::io::Error::from_raw_os_error(errno()))
    } else {
        Ok(())
    }
}

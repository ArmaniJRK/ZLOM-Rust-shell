//! Warstwa systemowa: własne FFI do libc przez `extern "C"`.
//!
//! Decyzja: zero zależności zewnętrznych (jedyny wyjątek to własny
//! crate `translations` z tego repozytorium), więc zamiast crate'a
//! `libc` deklarujemy tu tylko te funkcje, których naprawdę używamy:
//! sygnały, grupy procesów, terminal (termios/tcsetpgrp), waitpid.
//! Działa na Linuxie i w Termuxie (Android/bionic) — numery sygnałów
//! i flagi termios są zgodne; różni się tylko offset `c_cc` w
//! strukturze termios (patrz [`TermiosGuard`]).

#![allow(dead_code)]

use std::sync::atomic::{AtomicBool, Ordering};

// Numery sygnałów (Linux x86_64/ARM64, Android tak samo).
pub const SIGHUP: i32 = 1;
pub const SIGINT: i32 = 2;
pub const SIGQUIT: i32 = 3;
pub const SIGKILL: i32 = 9;
pub const SIGTERM: i32 = 15;
pub const SIGCHLD: i32 = 17;
pub const SIGCONT: i32 = 18;
pub const SIGSTOP: i32 = 19;
pub const SIGTSTP: i32 = 20;
pub const SIGTTIN: i32 = 21;
pub const SIGTTOU: i32 = 22;

/// Sygnały, które interaktywna powłoka ignoruje (job control),
/// a dzieci dostają z powrotem domyślne zachowanie.
pub const JOB_SIGNALS: [i32; 4] = [SIGINT, SIGTSTP, SIGTTIN, SIGTTOU];

#[cfg(unix)]
mod ffi {
    use std::os::raw::{c_int, c_void};
    extern "C" {
        pub fn signal(signum: c_int, handler: usize) -> usize;
        pub fn kill(pid: c_int, sig: c_int) -> c_int;
        pub fn getpid() -> c_int;
        pub fn getpgrp() -> c_int;
        pub fn setpgid(pid: c_int, pgid: c_int) -> c_int;
        pub fn tcgetpgrp(fd: c_int) -> c_int;
        pub fn tcsetpgrp(fd: c_int, pgrp: c_int) -> c_int;
        pub fn isatty(fd: c_int) -> c_int;
        pub fn tcgetattr(fd: c_int, termios: *mut u8) -> c_int;
        pub fn tcsetattr(fd: c_int, action: c_int, termios: *const u8) -> c_int;
        pub fn waitpid(pid: c_int, status: *mut c_int, options: c_int) -> c_int;
        pub fn getuid() -> u32;
        pub fn getgid() -> u32;
        pub fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
        #[cfg(target_os = "android")]
        pub fn __errno() -> *mut c_int;
        #[cfg(not(target_os = "android"))]
        pub fn __errno_location() -> *mut c_int;
        pub fn setrlimit(resource: c_int, rlim: *const Rlimit) -> c_int;
        pub fn getrlimit(resource: c_int, rlim: *mut Rlimit) -> c_int;
        pub fn ioctl(fd: c_int, request: usize, arg: *mut c_void) -> c_int;
        #[link_name = "poll"]
        pub fn poll_ffi(fds: *mut c_void, nfds: u64, timeout: c_int) -> c_int;
        pub fn time(t: *mut i64) -> i64;
        pub fn localtime_r(timep: *const i64, result: *mut u8) -> *mut u8;
    }

    /// struct rlimit (Linux/Android): dwa rlim_t (u64 na 64-bit).
    #[repr(C)]
    pub struct Rlimit {
        pub rlim_cur: u64,
        pub rlim_max: u64,
    }

    /// struct pollfd.
    #[repr(C)]
    pub struct PollFd {
        pub fd: c_int,
        pub events: i16,
        pub revents: i16,
    }

    pub fn errno() -> i32 {
        #[cfg(target_os = "android")]
        unsafe {
            *__errno()
        }
        #[cfg(not(target_os = "android"))]
        unsafe {
            *__errno_location()
        }
    }
}

const SIG_DFL: usize = 0;
const SIG_IGN: usize = 1;

/// Ustawia ignorowanie sygnału (SIG_IGN).
pub fn ignore_signal(sig: i32) {
    #[cfg(unix)]
    unsafe {
        ffi::signal(sig, SIG_IGN);
    }
    #[cfg(not(unix))]
    let _ = sig;
}

/// Przywraca domyślne zachowanie sygnału (SIG_DFL) — dla dzieci.
pub fn default_signal(sig: i32) {
    #[cfg(unix)]
    unsafe {
        ffi::signal(sig, SIG_DFL);
    }
    #[cfg(not(unix))]
    let _ = sig;
}

/// Interaktywna powłoka: ignoruj SIGINT/SIGTSTP/SIGTTIN/SIGTTOU,
/// żeby Ctrl-C/Ctrl-Z działały na zadanie pierwszoplanowe, nie na nią.
pub fn ignore_job_signals() {
    for sig in JOB_SIGNALS {
        ignore_signal(sig);
    }
}

/// Dziecko (po fork / w pre_exec): domyślne zachowanie sygnałów
/// job-control i SIGQUIT/SIGCHLD, niezależnie od tego, co ignoruje
/// powłoka rodzicielska. Ignorowane dyspozycje przeżywają exec,
/// więc bez tego `sleep` w tle nie reagowałby na Ctrl-C.
pub fn reset_child_signals() {
    for sig in JOB_SIGNALS {
        default_signal(sig);
    }
    default_signal(SIGQUIT);
    default_signal(SIGCHLD);
}

pub fn kill(pid: i32, sig: i32) -> Result<(), i32> {
    #[cfg(unix)]
    {
        if unsafe { ffi::kill(pid, sig) } == 0 {
            Ok(())
        } else {
            Err(ffi::errno())
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (pid, sig);
        Err(1)
    }
}

pub fn getpid() -> i32 {
    #[cfg(unix)]
    {
        unsafe { ffi::getpid() }
    }
    #[cfg(not(unix))]
    {
        std::process::id() as i32
    }
}

pub fn getpgrp() -> i32 {
    #[cfg(unix)]
    {
        unsafe { ffi::getpgrp() }
    }
    #[cfg(not(unix))]
    {
        getpid()
    }
}

/// setpgid(2); błędy ignorujemy celowo (wyścig rodzic/dziecko:
/// obie strony próbują, jedna wygrywa, druga dostaje EACCES/EINVAL).
pub fn setpgid(pid: i32, pgid: i32) {
    #[cfg(unix)]
    unsafe {
        ffi::setpgid(pid, pgid);
    }
    #[cfg(not(unix))]
    let _ = (pid, pgid);
}

pub fn tcgetpgrp(fd: i32) -> i32 {
    #[cfg(unix)]
    {
        unsafe { ffi::tcgetpgrp(fd) }
    }
    #[cfg(not(unix))]
    {
        let _ = fd;
        -1
    }
}

/// Oddaje terminal grupie procesów `pgrp`. Powłoka ignoruje SIGTTOU,
/// więc samo tcsetpgrp z tła nie zatrzyma powłoki.
pub fn tcsetpgrp(fd: i32, pgrp: i32) {
    #[cfg(unix)]
    unsafe {
        ffi::tcsetpgrp(fd, pgrp);
    }
    #[cfg(not(unix))]
    let _ = (fd, pgrp);
}

pub fn isatty(fd: i32) -> bool {
    #[cfg(unix)]
    {
        unsafe { ffi::isatty(fd) == 1 }
    }
    #[cfg(not(unix))]
    {
        let _ = fd;
        false
    }
}

pub fn getgid() -> u32 {
    #[cfg(unix)]
    {
        unsafe { ffi::getgid() }
    }
    #[cfg(not(unix))]
    {
        0
    }
}

pub fn getuid() -> u32 {
    #[cfg(unix)]
    {
        unsafe { ffi::getuid() }
    }
    #[cfg(not(unix))]
    {
        0
    }
}

/// Czyta porcję bajtów z fd (bez buforowania std). 0 = EOF/błąd.
pub fn read_chunk(fd: i32, buf: &mut [u8]) -> usize {
    #[cfg(unix)]
    {
        loop {
            let n =
                unsafe { ffi::read(fd, buf.as_mut_ptr() as *mut std::os::raw::c_void, buf.len()) };
            if n > 0 {
                return n as usize;
            }
            if n < 0 && ffi::errno() == 4 {
                continue; // EINTR: to nie EOF
            }
            return 0;
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (fd, buf);
        0
    }
}

// ---------------------------------------------------------------------------
// waitpid ze statusami stopped/continued (job control)
// ---------------------------------------------------------------------------

pub const WNOHANG: i32 = 1;
pub const WUNTRACED: i32 = 2;
pub const WCONTINUED: i32 = 8;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WaitEvent {
    /// Proces zakończył się; kod jak w powłoce (kod albo 128+sygnał).
    Exited(i32),
    /// Proces zatrzymany sygnałem (SIGTSTP/SIGSTOP/SIGTTIN/SIGTTOU).
    Stopped(i32),
    /// Proces wznowiony po zatrzymaniu (SIGCONT).
    Continued,
}

/// Dekoduje status waitpid(2) na zdarzenie. Czysta funkcja (testowalna).
pub fn decode_wait_event(status: i32) -> WaitEvent {
    let low = status & 0x7f;
    if status == 0xffff {
        WaitEvent::Continued
    } else if low == 0 {
        WaitEvent::Exited((status >> 8) & 0xff)
    } else if low == 0x7f {
        // WIFSTOPPED: sygnał zatrzymujący w starszym bajcie.
        WaitEvent::Stopped((status >> 8) & 0xff)
    } else {
        WaitEvent::Exited(128 + low)
    }
}

/// waitpid(pid, options). `None` = brak zdarzenia (WNOHANG)
/// albo nie ma takiego dziecka (ECHILD).
pub fn waitpid_event(pid: u32, options: i32) -> Option<WaitEvent> {
    #[cfg(unix)]
    {
        let mut status = 0i32;
        loop {
            let result = unsafe { ffi::waitpid(pid as i32, &mut status, options) };
            if result == pid as i32 {
                return Some(decode_wait_event(status));
            }
            if result < 0 && ffi::errno() == 4 {
                // EINTR: ponów, chyba że WNOHANG — wtedy po prostu brak.
                if options & WNOHANG != 0 {
                    return None;
                }
                continue;
            }
            return None;
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (pid, options);
        Some(WaitEvent::Exited(127))
    }
}

// ---------------------------------------------------------------------------
// trap INT: handler ustawia tylko flagę (async-signal-safe)
// ---------------------------------------------------------------------------

static SIGINT_SEEN: AtomicBool = AtomicBool::new(false);

extern "C" fn on_sigint(_sig: i32) {
    SIGINT_SEEN.store(true, Ordering::SeqCst);
}

/// Instaluje handler SIGINT dla `trap '...' INT`. Wykonawca sprawdza
/// flagę między komendami i uruchamia treść trapa w normalnym kontekście.
pub fn install_sigint_trap() {
    #[cfg(unix)]
    unsafe {
        ffi::signal(SIGINT, on_sigint as *const () as usize);
    }
}

pub fn take_sigint() -> bool {
    SIGINT_SEEN.swap(false, Ordering::SeqCst)
}

// ---------------------------------------------------------------------------
// termios: tryb raw edytora linii
// ---------------------------------------------------------------------------

// Flagi termios (Linux/Android zgodne).
const ICRNL: u32 = 0x0100;
const IXON: u32 = 0x0400;
const ISIG: u32 = 0x0001;
const ICANON: u32 = 0x0002;
const ECHO: u32 = 0x0008;
const IEXTEN: u32 = 0x8000;
const TCSANOW: i32 = 0;

/// Offset pola `c_cc` w struct termios: glibc ma dodatkowy bajt
/// `c_line` po flagach (cc od 17), bionic (Termux) nie (cc od 16).
#[cfg(target_os = "android")]
const CC_OFFSET: usize = 16;
#[cfg(not(target_os = "android"))]
const CC_OFFSET: usize = 17;
const VTIME: usize = 5;
const VMIN: usize = 6;

/// Strażnik trybu raw: zapisuje oryginalne termios, przełącza fd
/// w tryb raw (bez echo/kanonicznego/ISIG — Ctrl-C i Ctrl-Z przychodzą
/// jako bajty do edytora), przy Drop przywraca oryginał.
/// Bufor 128 B mieści termios glibc (60 B) i bionic (52 B) z zapasem;
/// modyfikujemy tylko flagi na znanych offsetach i VMIN/VTIME.
/// Bufor termios/tm z wyrównaniem 8: libc pisze do niego pola u32/
/// wskaźniki, gołe [u8; N] ma wyrównanie 1 (UB na ARM przy pechu).
#[repr(C, align(8))]
pub struct AlignedBuf(pub [u8; 128]);

pub struct TermiosGuard {
    fd: i32,
    original: AlignedBuf,
    active: bool,
}

impl TermiosGuard {
    pub fn raw(fd: i32) -> Option<TermiosGuard> {
        #[cfg(unix)]
        {
            let mut original = AlignedBuf([0u8; 128]);
            if unsafe { ffi::tcgetattr(fd, original.0.as_mut_ptr()) } != 0 {
                return None;
            }
            let mut raw = AlignedBuf(original.0);
            let read_flag = |buf: &[u8; 128], offset: usize| -> u32 {
                u32::from_ne_bytes([
                    buf[offset],
                    buf[offset + 1],
                    buf[offset + 2],
                    buf[offset + 3],
                ])
            };
            let write_flag = |buf: &mut [u8; 128], offset: usize, value: u32| {
                buf[offset..offset + 4].copy_from_slice(&value.to_ne_bytes());
            };
            // c_iflag @0: bez IXON (Ctrl-S/Q) i ICRNL (CR zostaje CR).
            let iflag = read_flag(&raw.0, 0) & !(IXON | ICRNL);
            write_flag(&mut raw.0, 0, iflag);
            // c_lflag @12: bez ISIG/ICANON/ECHO/IEXTEN.
            let lflag = read_flag(&raw.0, 12) & !(ISIG | ICANON | ECHO | IEXTEN);
            write_flag(&mut raw.0, 12, lflag);
            // VMIN=1, VTIME=0: read czeka na co najmniej 1 bajt.
            raw.0[CC_OFFSET + VMIN] = 1;
            raw.0[CC_OFFSET + VTIME] = 0;
            if unsafe { ffi::tcsetattr(fd, TCSANOW, raw.0.as_ptr()) } != 0 {
                return None;
            }
            Some(TermiosGuard {
                fd,
                original,
                active: true,
            })
        }
        #[cfg(not(unix))]
        {
            let _ = fd;
            None
        }
    }
}

impl Drop for TermiosGuard {
    fn drop(&mut self) {
        #[cfg(unix)]
        if self.active {
            unsafe {
                ffi::tcsetattr(self.fd, TCSANOW, self.original.0.as_ptr());
            }
            self.active = false;
        }
    }
}

// ---------------------------------------------------------------------------
// trap TERM: jak INT, handler ustawia tylko flagę (sandbox forwarduje
// sygnał do grupy procesów dziecka zamiast osierocać je)
// ---------------------------------------------------------------------------

static SIGTERM_SEEN: AtomicBool = AtomicBool::new(false);

extern "C" fn on_sigterm(_sig: i32) {
    SIGTERM_SEEN.store(true, Ordering::SeqCst);
}

pub fn install_sigterm_trap() {
    #[cfg(unix)]
    unsafe {
        ffi::signal(SIGTERM, on_sigterm as *const () as usize);
    }
}

pub fn take_sigterm() -> bool {
    SIGTERM_SEEN.swap(false, Ordering::SeqCst)
}

// ---------------------------------------------------------------------------
// setrlimit: limity zasobów dziecka (sandbox, patrz sandbox.rs)
// ---------------------------------------------------------------------------

// Numery zasobów RLIMIT_* (Linux/Android zgodne).
pub const RLIMIT_CPU: i32 = 0;
pub const RLIMIT_FSIZE: i32 = 1;
pub const RLIMIT_CORE: i32 = 4;
pub const RLIMIT_NPROC: i32 = 6;
pub const RLIMIT_NOFILE: i32 = 7;
pub const RLIMIT_AS: i32 = 9;

const RLIM_INFINITY: u64 = u64::MAX;

/// Obniża miękki limit `resource` do co najwyżej `value`
/// (twardego limitu nie ruszamy; jeśli twardy jest niższy, wygrywa on).
/// Zwraca true, gdy setrlimit się powiódł. Bezpieczne w pre_exec:
/// tylko getrlimit/setrlimit, bez alokacji.
pub fn lower_rlimit(resource: i32, value: u64) -> bool {
    #[cfg(unix)]
    {
        let mut limits = ffi::Rlimit {
            rlim_cur: RLIM_INFINITY,
            rlim_max: RLIM_INFINITY,
        };
        if unsafe { ffi::getrlimit(resource, &mut limits) } != 0 {
            return false;
        }
        let mut cur = value;
        if limits.rlim_max != RLIM_INFINITY && cur > limits.rlim_max {
            cur = limits.rlim_max;
        }
        if limits.rlim_cur != RLIM_INFINITY && limits.rlim_cur <= cur {
            return true; // już jest co najwyżej taki
        }
        limits.rlim_cur = cur;
        unsafe { ffi::setrlimit(resource, &limits) == 0 }
    }
    #[cfg(not(unix))]
    {
        let _ = (resource, value);
        false
    }
}

/// Bieżący miękki limit (None = nieskończony albo błąd).
pub fn current_rlimit(resource: i32) -> Option<u64> {
    #[cfg(unix)]
    {
        let mut limits = ffi::Rlimit {
            rlim_cur: RLIM_INFINITY,
            rlim_max: RLIM_INFINITY,
        };
        if unsafe { ffi::getrlimit(resource, &mut limits) } != 0 {
            return None;
        }
        if limits.rlim_cur == RLIM_INFINITY {
            None
        } else {
            Some(limits.rlim_cur)
        }
    }
    #[cfg(not(unix))]
    {
        let _ = resource;
        None
    }
}

// ---------------------------------------------------------------------------
// Rozmiar terminala (ioctl TIOCGWINSZ) i poll z timeoutem
// ---------------------------------------------------------------------------

/// Szerokość terminala w kolumnach; None, gdy fd nie jest tty
/// albo terminal zgłasza 0.
pub fn terminal_width(fd: i32) -> Option<usize> {
    #[cfg(unix)]
    {
        // struct winsize: ws_row, ws_col, ws_xpixel, ws_ypixel (u16).
        let mut winsize = [0u16; 4];
        const TIOCGWINSZ: usize = 0x5413;
        let result = unsafe {
            ffi::ioctl(
                fd,
                TIOCGWINSZ,
                winsize.as_mut_ptr() as *mut std::os::raw::c_void,
            )
        };
        if result == 0 && winsize[1] > 0 {
            Some(winsize[1] as usize)
        } else {
            None
        }
    }
    #[cfg(not(unix))]
    {
        let _ = fd;
        None
    }
}

/// Czy na `fd` czeka bajt do odczytu (poll, timeout w ms).
/// Edytor używa tego, by odróżnić goły ESC od sekwencji escape.
pub fn poll_readable(fd: i32, timeout_ms: i32) -> bool {
    #[cfg(unix)]
    {
        const POLLIN: i16 = 0x1;
        let mut pfd = ffi::PollFd {
            fd,
            events: POLLIN,
            revents: 0,
        };
        unsafe {
            ffi::poll_ffi(
                &mut pfd as *mut ffi::PollFd as *mut std::os::raw::c_void,
                1,
                timeout_ms,
            ) > 0
                && pfd.revents & POLLIN != 0
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (fd, timeout_ms);
        true
    }
}

// ---------------------------------------------------------------------------
// Czas lokalny (prompt HH:MM, znaczniki audytu) bez crate'a chrono
// ---------------------------------------------------------------------------

/// (rok, miesiąc, dzień, godzina, minuta, sekunda) w czasie lokalnym
/// dla znacznika uniksowego. localtime_r przez FFI; pierwsze sześć
/// pól struct tm (int) ma ten sam układ w glibc i bionic.
/// Awaryjnie (brak FFI / błąd) liczymy UTC algorytmem cywilnym.
pub fn local_time_parts(unix_secs: i64) -> (i32, u32, u32, u32, u32, u32) {
    #[cfg(unix)]
    {
        // struct tm: 56 B glibc, mniej w bionic; bufor z zapasem.
        let mut tm = AlignedBuf([0u8; 128]);
        let result = unsafe { ffi::localtime_r(&unix_secs, tm.0.as_mut_ptr()) };
        if !result.is_null() {
            let field = |index: usize| -> i32 {
                i32::from_ne_bytes([
                    tm.0[index * 4],
                    tm.0[index * 4 + 1],
                    tm.0[index * 4 + 2],
                    tm.0[index * 4 + 3],
                ])
            };
            // tm_sec, tm_min, tm_hour, tm_mday, tm_mon (0-11), tm_year (od 1900)
            return (
                field(5) + 1900,
                (field(4) + 1) as u32,
                field(3) as u32,
                field(2) as u32,
                field(1) as u32,
                field(0) as u32,
            );
        }
    }
    utc_time_parts(unix_secs)
}

/// Czysty przelicznik UTC (algorytm dni cywilnych H. Hinnanta).
pub fn utc_time_parts(unix_secs: i64) -> (i32, u32, u32, u32, u32, u32) {
    let days = unix_secs.div_euclid(86_400);
    let secs = unix_secs.rem_euclid(86_400);
    let (hour, minute, second) = (
        (secs / 3600) as u32,
        ((secs % 3600) / 60) as u32,
        (secs % 60) as u32,
    );
    // Dni od 1970-01-01 -> data cywilna.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097); // dzień ery [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // rok ery
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // dzień roku od 1 marca
    let mp = (5 * doy + 2) / 153; // miesiąc od marca [0, 11]
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = if month <= 2 { year + 1 } else { year };
    (year as i32, month, day, hour, minute, second)
}

/// Bieżący czas lokalny: (rok, miesiąc, dzień, godzina, minuta, sekunda).
pub fn now_local() -> (i32, u32, u32, u32, u32, u32) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    local_time_parts(secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_conversion() {
        assert_eq!(utc_time_parts(0), (1970, 1, 1, 0, 0, 0));
        // 2026-12-30 09:31:32 UTC
        assert_eq!(utc_time_parts(1_798_623_092), (2026, 12, 30, 9, 31, 32));
        // Rok przestępny: 2024-02-29 23:59:59 UTC
        assert_eq!(utc_time_parts(1_709_251_199), (2024, 2, 29, 23, 59, 59));
        assert_eq!(utc_time_parts(-1), (1969, 12, 31, 23, 59, 59));
    }

    #[test]
    fn wait_status_decoding() {
        // exit(3): status = 3 << 8
        assert_eq!(decode_wait_event(3 << 8), WaitEvent::Exited(3));
        assert_eq!(decode_wait_event(0), WaitEvent::Exited(0));
        // zabity SIGTERM (15): status = 15
        assert_eq!(decode_wait_event(15), WaitEvent::Exited(143));
        assert_eq!(decode_wait_event(9), WaitEvent::Exited(137));
        // zatrzymany SIGTSTP (20): status = (20 << 8) | 0x7f
        assert_eq!(decode_wait_event((20 << 8) | 0x7f), WaitEvent::Stopped(20));
        assert_eq!(decode_wait_event((19 << 8) | 0x7f), WaitEvent::Stopped(19));
        // wznowiony: 0xffff
        assert_eq!(decode_wait_event(0xffff), WaitEvent::Continued);
    }
}

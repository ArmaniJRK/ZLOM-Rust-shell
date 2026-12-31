//! Warstwa systemowa: własne FFI do libc przez `extern "C"`.
//!
//! Decyzja: zero zależności zewnętrznych (jedyny wyjątek to własny
//! crate `translations` z tego repozytorium), więc zamiast crate'a
//! `libc` deklarujemy tu tylko te funkcje, których naprawdę używamy:
//! sygnały, grupy procesów, terminal (termios/tcsetpgrp), waitpid.
//! Działa na Linuxie i w Termuxie (Android/bionic) — numery sygnałów
//! i flagi termios są zgodne; różni się tylko offset `c_cc` w
//! strukturze termios (patrz [`TermiosGuard`]). macOS jest
//! przygotowany: numery sygnałów CHLD/CONT/STOP/TSTP, errno
//! (__error), układ termios (tcflag_t = unsigned long), RLIMIT_*
//! i TIOCGWINSZ mają osobne stałe cfg(target_os = "macos").
//! Windows: wszystkie funkcje degradują się do no-op / błędu,
//! a warstwa wyżej (os::capabilities) zgłasza jasny komunikat.

#![allow(dead_code)]

use std::sync::atomic::{AtomicU64, Ordering};

// Numery sygnałów. HUP/INT/QUIT/KILL/TERM/TTIN/TTOU są zgodne
// Linux/Android/macOS; CHLD/CONT/STOP/TSTP macOS numeruje inaczej
// (BSD: STOP=17, TSTP=18, CONT=19, CHLD=20).
pub const SIGHUP: i32 = 1;
pub const SIGINT: i32 = 2;
pub const SIGQUIT: i32 = 3;
pub const SIGKILL: i32 = 9;
pub const SIGTERM: i32 = 15;
#[cfg(not(target_os = "macos"))]
pub const SIGCHLD: i32 = 17;
#[cfg(target_os = "macos")]
pub const SIGCHLD: i32 = 20;
#[cfg(not(target_os = "macos"))]
pub const SIGCONT: i32 = 18;
#[cfg(target_os = "macos")]
pub const SIGCONT: i32 = 19;
#[cfg(not(target_os = "macos"))]
pub const SIGSTOP: i32 = 19;
#[cfg(target_os = "macos")]
pub const SIGSTOP: i32 = 17;
#[cfg(not(target_os = "macos"))]
pub const SIGTSTP: i32 = 20;
#[cfg(target_os = "macos")]
pub const SIGTSTP: i32 = 18;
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
        pub fn geteuid() -> u32;
        pub fn getgid() -> u32;
        pub fn getppid() -> c_int;
        pub fn gethostname(name: *mut u8, len: usize) -> c_int;
        pub fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
        #[cfg(target_os = "android")]
        pub fn __errno() -> *mut c_int;
        #[cfg(target_os = "macos")]
        pub fn __error() -> *mut c_int;
        #[cfg(not(any(target_os = "android", target_os = "macos")))]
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
        #[cfg(target_os = "macos")]
        unsafe {
            *__error()
        }
        #[cfg(not(any(target_os = "android", target_os = "macos")))]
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
    #[cfg(windows)]
    {
        win::kill(pid, sig)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (pid, sig);
        Err(1)
    }
}

/// Rejestruje uchwyt dziecka do późniejszego waitpid po pidzie.
/// Unix: uchwyt jest porzucany (czekamy waitpid(2), drop nie
/// zabija). Windows: uchwyt MUSI zostać — bez niego proces po
/// szybkim zakończeniu znika i kod wyjścia jest nie do odzyskania
/// po samym pidzie (OpenProcess po fakcie to wyścig).
pub fn register_child(child: std::process::Child) {
    #[cfg(windows)]
    win::register_child(child);
    #[cfg(not(windows))]
    drop(child);
}

// Windows: własne FFI WinAPI (kernel32, linkowany przez std) +
// rejestr uchwytów dzieci. Sygnały POSIX nie istnieją: kill
// obsługuje 0 (istnienie) oraz TERM/KILL (TerminateProcess),
// reszta zwraca błąd, a builtin `kill` mówi to wprost.
#[cfg(windows)]
mod win {
    use std::collections::HashMap;
    use std::os::raw::c_void;
    use std::process::Child;
    use std::sync::Mutex;

    type Handle = *mut c_void;
    const PROCESS_TERMINATE: u32 = 0x0001;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const WAIT_OBJECT_0: u32 = 0;
    const WAIT_TIMEOUT: u32 = 258;
    const INFINITE: u32 = 0xFFFF_FFFF;
    const STILL_ACTIVE: u32 = 259;

    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
        fn WaitForSingleObject(handle: Handle, millis: u32) -> u32;
        fn GetExitCodeProcess(handle: Handle, code: *mut u32) -> i32;
        fn TerminateProcess(handle: Handle, code: u32) -> i32;
        fn CloseHandle(handle: Handle) -> i32;
    }

    static CHILDREN: Mutex<Option<HashMap<u32, Child>>> = Mutex::new(None);

    pub fn register_child(child: Child) {
        let pid = child.id();
        if let Ok(mut guard) = CHILDREN.lock() {
            guard.get_or_insert_with(HashMap::new).insert(pid, child);
        }
    }

    fn open(pid: u32, access: u32) -> Option<Handle> {
        let handle = unsafe { OpenProcess(access, 0, pid) };
        if handle.is_null() {
            None
        } else {
            Some(handle)
        }
    }

    pub fn kill(pid: i32, sig: i32) -> Result<(), i32> {
        if pid <= 0 {
            return Err(1); // brak grup procesów w sensie POSIX
        }
        let pid = pid as u32;
        if sig == 0 {
            let known = CHILDREN
                .lock()
                .map(|guard| {
                    guard
                        .as_ref()
                        .map(|map| map.contains_key(&pid))
                        .unwrap_or(false)
                })
                .unwrap_or(false);
            if known {
                return Ok(());
            }
            return match open(pid, PROCESS_QUERY_LIMITED_INFORMATION) {
                Some(handle) => {
                    unsafe { CloseHandle(handle) };
                    Ok(())
                }
                None => Err(3), // ESRCH
            };
        }
        if sig != super::SIGTERM && sig != super::SIGKILL {
            return Err(1);
        }
        // Najpierw własne dziecko z rejestru (Child::kill =
        // TerminateProcess), potem obcy proces po pidzie.
        if let Ok(mut guard) = CHILDREN.lock() {
            if let Some(child) = guard.as_mut().and_then(|map| map.get_mut(&pid)) {
                return child.kill().map_err(|_| 1);
            }
        }
        match open(pid, PROCESS_TERMINATE) {
            Some(handle) => {
                let ok = unsafe { TerminateProcess(handle, 128 + sig as u32) };
                unsafe { CloseHandle(handle) };
                if ok != 0 {
                    Ok(())
                } else {
                    Err(1)
                }
            }
            None => Err(3),
        }
    }

    pub fn waitpid_event(pid: u32, options: i32) -> Option<super::WaitEvent> {
        let nohang = options & super::WNOHANG != 0;
        // Własne dziecko: try_wait/wait na zachowanym uchwycie.
        // Uwaga: wait() trzyma lock rejestru — pierwszoplanowe
        // oczekiwanie i tak blokuje powłokę, poll/kill poczekają.
        if let Ok(mut guard) = CHILDREN.lock() {
            let in_registry = guard
                .as_ref()
                .map(|map| map.contains_key(&pid))
                .unwrap_or(false);
            if in_registry {
                let map = guard.as_mut().expect("rejestr istnieje");
                let child = map.get_mut(&pid).expect("dziecko w rejestrze");
                let status = if nohang {
                    match child.try_wait() {
                        Ok(Some(status)) => Some(status),
                        Ok(None) => return None,
                        Err(_) => None,
                    }
                } else {
                    child.wait().ok()
                };
                return match status {
                    Some(status) => {
                        map.remove(&pid);
                        Some(super::WaitEvent::Exited(status.code().unwrap_or(127)))
                    }
                    None => {
                        map.remove(&pid);
                        Some(super::WaitEvent::Exited(127))
                    }
                };
            }
        }
        // Obcy proces (nie nasze dziecko): OpenProcess + wait.
        let handle = open(pid, SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION)?;
        let waited = unsafe { WaitForSingleObject(handle, if nohang { 0 } else { INFINITE }) };
        let result = if waited == WAIT_OBJECT_0 {
            let mut code = STILL_ACTIVE;
            let ok = unsafe { GetExitCodeProcess(handle, &mut code) };
            if ok != 0 && code != STILL_ACTIVE {
                Some(super::WaitEvent::Exited(code as i32))
            } else if nohang {
                None
            } else {
                Some(super::WaitEvent::Exited(127))
            }
        } else if waited == WAIT_TIMEOUT {
            None
        } else {
            None
        };
        unsafe { CloseHandle(handle) };
        result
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

/// Czy fd jest otwarty w tym procesie (fcntl F_GETFD).
pub fn fd_is_open(fd: i32) -> bool {
    #[cfg(unix)]
    {
        extern "C" {
            fn fcntl(fd: i32, cmd: i32, arg: i32) -> i32;
        }
        unsafe { fcntl(fd, 1, 0) >= 0 }
    }
    #[cfg(not(unix))]
    {
        let _ = fd;
        false
    }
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

pub fn geteuid() -> u32 {
    #[cfg(unix)]
    {
        unsafe { ffi::geteuid() }
    }
    #[cfg(not(unix))]
    {
        0
    }
}

pub fn getppid() -> i32 {
    #[cfg(unix)]
    {
        unsafe { ffi::getppid() }
    }
    #[cfg(not(unix))]
    {
        0
    }
}

/// Nazwa hosta (gethostname); pusta, gdy niedostępna.
pub fn hostname() -> String {
    #[cfg(unix)]
    {
        let mut buf = [0u8; 256];
        let rc = unsafe { ffi::gethostname(buf.as_mut_ptr(), buf.len()) };
        if rc == 0 {
            let end = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
            return String::from_utf8_lossy(&buf[..end]).to_string();
        }
        String::new()
    }
    #[cfg(not(unix))]
    {
        std::env::var("COMPUTERNAME").unwrap_or_default()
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
#[cfg(not(target_os = "macos"))]
pub const WCONTINUED: i32 = 8;
#[cfg(target_os = "macos")]
pub const WCONTINUED: i32 = 0x10;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WaitEvent {
    /// Proces zakończył się; kod jak w powłoce (kod albo 128+sygnał).
    Exited(i32),
    /// Proces zatrzymany sygnałem (SIGTSTP/SIGSTOP/SIGTTIN/SIGTTOU).
    Stopped(i32),
    /// Proces wznowiony po zatrzymaniu (SIGCONT).
    Continued,
    /// waitpid przerwany sygnałem, na który jest trap (EINTR):
    /// `wait` ma wtedy wrócić z kodem 128+sygnał, a trap wykonać się
    /// zaraz potem (jak w bashu). Dziecko nadal działa.
    Interrupted(i32),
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
                // Sygnał z trapem przerywa oczekiwanie (bash: `wait`
                // wraca z kodem >128 i trap wykonuje się od razu).
                // Wołający, który ma czekać dalej (potok pierwszoplanowy),
                // ignoruje Interrupted i woła ponownie.
                if let Some(sig) = pending_trap_signal() {
                    return Some(WaitEvent::Interrupted(sig));
                }
                continue;
            }
            return None;
        }
    }
    #[cfg(windows)]
    {
        win::waitpid_event(pid, options)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (pid, options);
        None
    }
}

// ---------------------------------------------------------------------------
// trapy sygnałów: handler ustawia tylko bit w masce (async-signal-safe),
// wykonawca sprawdza maskę między komendami i uruchamia treść trapa
// w normalnym kontekście. Bit (sig-1) dla sygnałów 1..=64.
// ---------------------------------------------------------------------------

static TRAP_PENDING: AtomicU64 = AtomicU64::new(0);

extern "C" fn on_trap_signal(sig: i32) {
    if (1..=64).contains(&sig) {
        TRAP_PENDING.fetch_or(1u64 << (sig - 1), Ordering::SeqCst);
    }
}

/// Instaluje handler dla `trap '...' SYGNAŁ` (dowolny łapalny sygnał).
pub fn install_trap_handler(sig: i32) {
    #[cfg(unix)]
    unsafe {
        ffi::signal(sig, on_trap_signal as *const () as usize);
    }
    #[cfg(not(unix))]
    let _ = sig;
}

/// Zabiera maskę oczekujących sygnałów trapów (i czyści ją).
pub fn take_trap_pending() -> u64 {
    TRAP_PENDING.swap(0, Ordering::SeqCst)
}

/// Najniższy oczekujący sygnał trapa bez czyszczenia maski.
pub fn pending_trap_signal() -> Option<i32> {
    let mask = TRAP_PENDING.load(Ordering::SeqCst);
    if mask == 0 {
        None
    } else {
        Some(mask.trailing_zeros() as i32 + 1)
    }
}

/// Czyści oczekujący bit jednego sygnału (np. po `trap - SYGNAŁ`).
pub fn clear_trap_pending(sig: i32) {
    if (1..=64).contains(&sig) {
        TRAP_PENDING.fetch_and(!(1u64 << (sig - 1)), Ordering::SeqCst);
    }
}

/// Ustawia oczekujący bit sygnału programowo (emulacja `kill $BASHPID`
/// w podpowłoce wykonywanej w tym samym procesie oraz odroczenie
/// sygnału do rodzica po wyjściu z podpowłoki).
pub fn raise_trap_pending(sig: i32) {
    if (1..=64).contains(&sig) {
        TRAP_PENDING.fetch_or(1u64 << (sig - 1), Ordering::SeqCst);
    }
}

/// Zabiera oczekujący bit jednego sygnału; true, gdy był ustawiony.
fn take_trap_signal(sig: i32) -> bool {
    if !(1..=64).contains(&sig) {
        return false;
    }
    let bit = 1u64 << (sig - 1);
    TRAP_PENDING.fetch_and(!bit, Ordering::SeqCst) & bit != 0
}

pub fn install_sigint_trap() {
    install_trap_handler(SIGINT);
}

pub fn take_sigint() -> bool {
    take_trap_signal(SIGINT)
}

// ---------------------------------------------------------------------------
// termios: tryb raw edytora linii
// ---------------------------------------------------------------------------

// Flagi termios. Linux/Android zgodne; macOS (Darwin/BSD) ma inne
// wartości ISIG/ICANON/IEXTEN/IXON i tcflag_t = unsigned long,
// więc c_lflag jest pod offsetem 24, a c_cc od 32. Flagi mieszczą
// się w młodszych 4 bajtach (little-endian na x86_64 i aarch64),
// więc maskowanie u32 na offsecie pola działa w obu układach.
const ICRNL: u32 = 0x0100;
#[cfg(not(target_os = "macos"))]
const IXON: u32 = 0x0400;
#[cfg(target_os = "macos")]
const IXON: u32 = 0x0200;
#[cfg(not(target_os = "macos"))]
const ISIG: u32 = 0x0001;
#[cfg(target_os = "macos")]
const ISIG: u32 = 0x0080;
#[cfg(not(target_os = "macos"))]
const ICANON: u32 = 0x0002;
#[cfg(target_os = "macos")]
const ICANON: u32 = 0x0100;
const ECHO: u32 = 0x0008;
#[cfg(not(target_os = "macos"))]
const IEXTEN: u32 = 0x8000;
#[cfg(target_os = "macos")]
const IEXTEN: u32 = 0x0400;
const TCSANOW: i32 = 0;

/// Offset pola `c_lflag`: 3 pola tcflag_t przed nim (u32 Linux/
/// Android = 12, unsigned long macOS = 24).
#[cfg(target_os = "macos")]
const LFLAG_OFFSET: usize = 24;
#[cfg(not(target_os = "macos"))]
const LFLAG_OFFSET: usize = 12;

/// Offset pola `c_cc` w struct termios: glibc ma dodatkowy bajt
/// `c_line` po flagach (cc od 17), bionic (Termux) nie (cc od 16),
/// macOS: 4 pola unsigned long (cc od 32).
#[cfg(target_os = "android")]
const CC_OFFSET: usize = 16;
#[cfg(target_os = "macos")]
const CC_OFFSET: usize = 32;
#[cfg(not(any(target_os = "android", target_os = "macos")))]
const CC_OFFSET: usize = 17;
#[cfg(not(target_os = "macos"))]
const VTIME: usize = 5;
#[cfg(target_os = "macos")]
const VTIME: usize = 17;
#[cfg(not(target_os = "macos"))]
const VMIN: usize = 6;
#[cfg(target_os = "macos")]
const VMIN: usize = 16;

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
            // c_lflag: bez ISIG/ICANON/ECHO/IEXTEN.
            let lflag = read_flag(&raw.0, LFLAG_OFFSET) & !(ISIG | ICANON | ECHO | IEXTEN);
            write_flag(&mut raw.0, LFLAG_OFFSET, lflag);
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

pub fn install_sigterm_trap() {
    install_trap_handler(SIGTERM);
}

pub fn take_sigterm() -> bool {
    take_trap_signal(SIGTERM)
}

// ---------------------------------------------------------------------------
// setrlimit: limity zasobów dziecka (sandbox, patrz sandbox.rs)
// ---------------------------------------------------------------------------

// Numery zasobów RLIMIT_*. CPU/FSIZE/CORE zgodne; macOS:
// AS=5, NPROC=7, NOFILE=8 (Linux/Android: NPROC=6, NOFILE=7, AS=9).
pub const RLIMIT_CPU: i32 = 0;
pub const RLIMIT_FSIZE: i32 = 1;
pub const RLIMIT_CORE: i32 = 4;
#[cfg(not(target_os = "macos"))]
pub const RLIMIT_NPROC: i32 = 6;
#[cfg(target_os = "macos")]
pub const RLIMIT_NPROC: i32 = 7;
#[cfg(not(target_os = "macos"))]
pub const RLIMIT_NOFILE: i32 = 7;
#[cfg(target_os = "macos")]
pub const RLIMIT_NOFILE: i32 = 8;
#[cfg(not(target_os = "macos"))]
pub const RLIMIT_AS: i32 = 9;
#[cfg(target_os = "macos")]
pub const RLIMIT_AS: i32 = 5;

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
        #[cfg(not(target_os = "macos"))]
        const TIOCGWINSZ: usize = 0x5413;
        #[cfg(target_os = "macos")]
        const TIOCGWINSZ: usize = 0x4008_7468;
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

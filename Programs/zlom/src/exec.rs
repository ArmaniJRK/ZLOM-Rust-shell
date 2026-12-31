//! Wykonawca: listy komend, konstrukcje złożone (if/for/while/case/funkcje),
//! potoki, przekierowania, tło, podstawienie komendy.
//!
//! Kluczowe decyzje:
//! - Źródło dzielimy na segmenty po `;`/nowej linii/`&` oraz po
//!   `&&`/`||` na głębokości 0 konstrukcji i wykonujemy po kolei,
//!   rozwijając aliasy przed każdym segmentem (warunkowo dla &&/||).
//!   Dzięki temu alias zdefiniowany w tej samej linii działa po
//!   dowolnym operatorze `; && || |` (świadome odstępstwo od basha,
//!   na życzenie Armaniego). Alias po `|` działa, gdy lewa strona
//!   potoku to sama definicja aliasu; dodatkowo nieznana komenda
//!   będąca aliasem rozwija się dynamicznie (też w konstrukcjach).
//! - Przekierowania i wejście/wyjście potoku realizujemy dup2(2) na
//!   deskryptorach 0/1/2 procesu powłoki (z zapisem i przywróceniem),
//!   więc działają tak samo dla builtinów, funkcji, konstrukcji złożonych
//!   i komend zewnętrznych (dziedziczą fd). Własne FFI, zero zależności.
//! - Element potoku wykonywany w procesie (builtin/funkcja/konstrukcja)
//!   działa na migawce stanu przywracanej po elemencie — jak podpowłoka
//!   w bashu: `echo hi | read x` nie ustawia x w powłoce, `cd / | cat`
//!   nie zmienia katalogu. To samo dla `$(...)` i `(...)`.
//! - Konstrukcja złożona w tle (`{ ...; } &`, funkcja &, łańcuch && &)
//!   idzie przez fork(2); na zadania czekamy waitpid(2) z WUNTRACED,
//!   więc zatrzymanie (Ctrl-Z/SIGSTOP) jest widoczne jako stan zadania.
//! - Job control: interaktywna powłoka ignoruje SIGINT/SIGTSTP/
//!   SIGTTIN/SIGTTOU, dzieci dostają domyślne dyspozycje i własne
//!   grupy procesów (setpgid), terminal przechodzi do grupy
//!   pierwszoplanowej (tcsetpgrp). Własne FFI, bez crate'a libc.
//! - Strażnik bezpieczeństwa (guard.rs) sprawdza prostą komendę po
//!   ekspansji; potoki i podstawienia komend używają pipe(2),
//!   nie plików tymczasowych.

use crate::builtins;
use crate::expand::{expand_pattern, expand_word, expand_word_single, pattern_match};
use crate::guard::{self, GuardDecision};
use crate::lexer::{tokenize_pos, RedirKind, Token, Word};
use crate::parser::{
    parse_pos, split_assignment, AndOr, AssignValue, Assignment, CaseTerm, CommandKind,
    CommandList, CommandNode, CondPart, Pipeline, Redirect, SimpleCommand,
};
use crate::shell::{Flow, Frame, Shell};
use crate::sys::{self, WaitEvent};
use std::io::{self, Read, Write};

use std::process::{Command, Stdio};

// ---------------------------------------------------------------------------
// FFI (libc przez extern "C", bez crate'ów)
// ---------------------------------------------------------------------------

#[cfg(unix)]
mod ffi {
    use std::os::raw::{c_char, c_int, c_void};
    extern "C" {
        pub fn dup(oldfd: c_int) -> c_int;
        pub fn dup2(oldfd: c_int, newfd: c_int) -> c_int;
        pub fn close(fd: c_int) -> c_int;
        pub fn pipe2(fds: *mut c_int, flags: c_int) -> c_int;
        pub fn fcntl(fd: c_int, cmd: c_int, arg: c_int) -> c_int;
        pub fn fork() -> c_int;
        pub fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
        pub fn _exit(code: c_int) -> !;
        pub fn execve(
            file: *const c_char,
            argv: *const *const c_char,
            envp: *const *const c_char,
        ) -> c_int;
        #[cfg(target_os = "android")]
        pub fn __errno() -> *mut c_int;
        #[cfg(not(target_os = "android"))]
        pub fn __errno_location() -> *mut c_int;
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

#[cfg(unix)]
fn sys_dup(fd: i32) -> i32 {
    // F_DUPFD_CLOEXEC: kopia nie przechodzi do dzieci przez exec,
    // inaczej dziecko trzymałoby np. koniec zapisu własnego stdin.
    let copy = unsafe { ffi::fcntl(fd, 1030, 10) };
    if copy >= 0 {
        copy
    } else {
        unsafe { ffi::dup(fd) }
    }
}
#[cfg(not(unix))]
fn sys_dup(_fd: i32) -> i32 {
    -1
}

#[cfg(unix)]
fn sys_dup2(old: i32, new: i32) -> i32 {
    unsafe { ffi::dup2(old, new) }
}
#[cfg(not(unix))]
fn sys_dup2(_old: i32, _new: i32) -> i32 {
    -1
}

#[cfg(unix)]
fn sys_close(fd: i32) {
    unsafe {
        ffi::close(fd);
    }
}
#[cfg(not(unix))]
fn sys_close(_fd: i32) {}

#[cfg(unix)]
fn sys_pipe() -> Option<(i32, i32)> {
    let mut fds = [0i32; 2];
    // O_CLOEXEC: końce potoku nie wyciekają do procesów zewnętrznych;
    // dup2 na 0/1/2 czyści flagę tam, gdzie fd ma zostać.
    if unsafe { ffi::pipe2(fds.as_mut_ptr(), 0o2000000) } == 0 {
        Some((fds[0], fds[1]))
    } else {
        None
    }
}
#[cfg(not(unix))]
fn sys_pipe() -> Option<(i32, i32)> {
    None
}

/// kill(2) dla builtina `kill`. Błąd zwraca errno.
pub fn sys_kill(pid: i32, sig: i32) -> Result<(), i32> {
    sys::kill(pid, sig)
}

/// Jeden bajt z fd (bez buforowania — `read` i REPL nie kradną sobie
/// danych z potoku). None = EOF albo błąd.
pub fn read_fd_byte(fd: i32) -> Option<u8> {
    #[cfg(unix)]
    {
        let mut byte = 0u8;
        loop {
            let n = unsafe { ffi::read(fd, &mut byte as *mut u8 as *mut std::os::raw::c_void, 1) };
            if n == 1 {
                return Some(byte);
            }
            if n < 0 && ffi::errno() == 4 {
                continue; // EINTR to nie EOF
            }
            return None;
        }
    }
    #[cfg(not(unix))]
    {
        let _ = fd;
        None
    }
}

/// Linia ze stdin czytana bajt po bajcie (REPL): bez znaku nowej linii.
/// None tylko przy EOF bez żadnych danych.
pub fn read_stdin_line() -> Option<String> {
    const MAX_LINE: usize = 1024 * 1024;
    let mut bytes = Vec::new();
    let mut overflow = false;
    loop {
        match read_fd_byte(0) {
            None => {
                if bytes.is_empty() && !overflow {
                    return None;
                }
                break;
            }
            Some(b'\n') => break,
            Some(byte) => {
                if bytes.len() < MAX_LINE {
                    bytes.push(byte);
                } else {
                    // Drenujemy do końca linii, ale nie rośniemy w pamięci.
                    overflow = true;
                }
            }
        }
    }
    if overflow {
        eprintln!("zlom: linia wejścia przekracza limit {MAX_LINE} bajtów — odrzucam ją");
        return Some(String::new());
    }
    if bytes.last() == Some(&b'\r') {
        bytes.pop();
    }
    Some(String::from_utf8_lossy(&bytes).to_string())
}

/// waitpid(WNOHANG) dla zadań z forka. None = jeszcze działa.
#[allow(dead_code)]
pub fn waitpid_nohang(pid: u32) -> Option<i32> {
    match sys::waitpid_event(pid, sys::WNOHANG) {
        Some(WaitEvent::Exited(code)) => Some(code),
        Some(WaitEvent::Interrupted(_)) => None,
        Some(_) => None,
        None => {
            if sys::kill(pid as i32, 0).is_err() {
                Some(127)
            } else {
                None
            }
        }
    }
}

/// waitpid blokujący (fg/wait). Zatrzymanie zwraca 128+sygnał
/// i NIE gubi zadania — wywołujący decyduje, co dalej.
pub fn waitpid_block(pid: u32) -> i32 {
    loop {
        match sys::waitpid_event(pid, sys::WUNTRACED) {
            Some(WaitEvent::Exited(code)) => return code,
            Some(WaitEvent::Stopped(sig)) => return 128 + sig,
            // Sygnał z trapem przerywa `wait` (bash: kod >128, trap
            // wykonuje się zaraz potem w check_traps).
            Some(WaitEvent::Interrupted(sig)) => return 128 + sig,
            Some(WaitEvent::Continued) => continue,
            None => return 127,
        }
    }
}

/// Czeka na zakończenie zadania (wszystkie pidy), obsługując
/// zatrzymanie: zwraca (status, Option<(sygnał, pozostałe pidy)>).
/// Używane przez fg/wait i potok pierwszoplanowy.
pub fn wait_for_pids(pids: &[u32]) -> (i32, Option<(i32, Vec<u32>)>) {
    let mut status = 0;
    let mut stopped: Option<(i32, Vec<u32>)> = None;
    for (idx, pid) in pids.iter().enumerate() {
        loop {
            match sys::waitpid_event(*pid, sys::WUNTRACED) {
                Some(WaitEvent::Exited(code)) => {
                    if idx + 1 == pids.len() {
                        status = code;
                    }
                    break;
                }
                Some(WaitEvent::Stopped(sig)) => {
                    status = 128 + sig;
                    match &mut stopped {
                        Some((_, remaining)) => remaining.push(*pid),
                        None => stopped = Some((sig, vec![*pid])),
                    }
                    break;
                }
                Some(WaitEvent::Continued) => continue,
                Some(WaitEvent::Interrupted(sig)) => {
                    // `wait` przerwany trapem: kod 128+sygnał, a zadanie
                    // wraca na listę (dziecko nadal działa) — wołający
                    // traktuje to jak zatrzymanie.
                    let remaining: Vec<u32> = pids[idx..].to_vec();
                    return (128 + sig, Some((sig, remaining)));
                }
                None => {
                    if idx + 1 == pids.len() {
                        status = 127;
                    }
                    break;
                }
            }
        }
    }
    (status, stopped)
}

/// Sygnały, których zachowanie domyślne to ignorowanie
/// (CHLD, CONT, URG, WINCH) — reset trapa w podpowłoce ich nie zabija.
fn default_ignores(sig: i32) -> bool {
    // CHLD, CONT, URG, WINCH — numery zależne od platformy
    // (macOS: CHLD=20, CONT=19, URG=16, WINCH=28).
    #[cfg(target_os = "macos")]
    let ignored = [sys::SIGCHLD, sys::SIGCONT, 16, 28];
    #[cfg(not(target_os = "macos"))]
    let ignored = [sys::SIGCHLD, sys::SIGCONT, 23, 28];
    ignored.contains(&sig)
}

/// Sygnały zatrzymujące proces (TSTP, TTIN, TTOU) zamiast kończyć.
fn default_stops(sig: i32) -> bool {
    // TSTP/TTIN/TTOU (numery z sys, macOS TSTP=18).
    [sys::SIGTSTP, sys::SIGTTIN, sys::SIGTTOU].contains(&sig)
}

/// Wykonuje oczekujące trapy sygnałów (handler ustawił bity w masce).
/// Wołane między komendami i po zakończeniu potoku pierwszoplanowego,
/// jak w bashu. Status `$?` sprzed trapa zostaje zachowany, chyba że
/// trap sam wywoła `exit`.
pub fn check_traps(shell: &mut Shell) {
    if shell.in_trap {
        return;
    }
    let mask = sys::take_trap_pending();
    if mask == 0 {
        return;
    }
    for sig in 1..=64 {
        if mask & (1u64 << (sig - 1)) == 0 {
            continue;
        }
        match shell.traps.get(&sig).cloned() {
            Some(crate::shell::TrapAction::Command(command)) => {
                if shell.subshell_signal == Some(sig) {
                    shell.subshell_signal = None;
                }
                let saved_status = shell.last_status;
                shell.in_trap = true;
                run_source(shell, &command);
                shell.in_trap = false;
                if shell.should_exit.is_none() {
                    shell.last_status = saved_status;
                }
            }
            Some(crate::shell::TrapAction::Ignore) => {
                if shell.subshell_signal == Some(sig) {
                    shell.subshell_signal = None;
                }
            }
            // Trap zresetowany w podpowłoce (Inherited) albo zdjęty
            // w podpowłoce: sygnał działa domyślnie, ale tylko
            // w obrębie podpowłoki — kończy ją ze statusem 128+sygnał,
            // rodzic działa dalej (jak osobny proces w bashu).
            Some(crate::shell::TrapAction::Inherited(_)) | None if shell.subshell_depth > 0 => {
                if shell.subshell_signal == Some(sig) {
                    // `kill $BASHPID`: sygnał tylko do podpowłoki.
                    shell.subshell_signal = None;
                    if !default_ignores(sig) && !default_stops(sig) {
                        shell.should_exit = Some(128 + sig);
                        shell.last_status = 128 + sig;
                    }
                } else {
                    // Sygnał do procesu głównego (np. `kill $$`
                    // z podpowłoki): trap rodzica wykona się po
                    // wyjściu z podpowłoki, jak w bashu.
                    sys::raise_trap_pending(sig);
                }
            }
            Some(crate::shell::TrapAction::Inherited(_)) => {
                // Poza podpowłoką Inherited nie występuje; dla pewności
                // zachowanie domyślne przez ponowne wysłanie sygnału.
                if !default_ignores(sig) {
                    sys::default_signal(sig);
                    let _ = sys::kill(sys::getpid(), sig);
                    if !default_stops(sig) {
                        shell.should_exit = Some(128 + sig);
                    }
                }
            }
            None => {}
        }
    }
}

/// trap ERR: po potoku zakończonym błędem (warunki jak przy `set -e`:
/// nie w warunku, nie po negacji, nie w środku łańcucha &&/||).
fn check_err_trap(shell: &mut Shell, pipeline: &Pipeline, status: i32, is_last: bool) {
    if shell.in_trap
        || status == 0
        || !is_last
        || pipeline.negate
        || pipeline.background
        || shell.condition_depth > 0
        || shell.flow != Flow::None
        || shell.should_exit.is_some()
    {
        return;
    }
    if let Some(crate::shell::TrapAction::Command(command)) =
        shell.traps.get(&crate::shell::TRAP_ERR).cloned()
    {
        shell.in_trap = true;
        run_source(shell, &command);
        shell.in_trap = false;
        if shell.should_exit.is_none() {
            shell.last_status = status;
        }
    }
}

/// trap EXIT: uruchamiany przy wyjściu powłoki (main). W podpowłoce
/// trap EXIT jest zresetowany (Inherited) i się nie wykonuje.
pub fn run_exit_trap(shell: &mut Shell) {
    if shell.in_trap {
        return;
    }
    if let Some(crate::shell::TrapAction::Command(command)) =
        shell.traps.remove(&crate::shell::TRAP_EXIT)
    {
        shell.in_trap = true;
        let saved_status = shell.last_status;
        run_source(shell, &command);
        shell.in_trap = false;
        // Status wyjścia bez jawnego exit w trapie zostaje bez zmian,
        // chyba że trap sam wywołał exit.
        if shell.should_exit.is_none() {
            shell.last_status = saved_status;
        }
    }
}

fn flush_stdio() {
    let _ = io::stdout().flush();
    let _ = io::stderr().flush();
}

// ---------------------------------------------------------------------------
// Wejście publiczne: źródło -> segmenty -> listy
// ---------------------------------------------------------------------------

/// Wykonuje tekst źródła (linia REPL, -c, skrypt, source, eval, $(...)).
/// Konstrukcje wielolinijkowe działają wszędzie tak samo.
pub fn run_source(shell: &mut Shell, input: &str) -> i32 {
    let segments = split_segments(input);
    let mut status = shell.last_status;
    // Flaga błędu składni jest lokalna dla tego źródła: zagnieżdżone
    // eval/trap/cmdsub nie przerywa zewnętrznego źródła.
    let outer_syntax_error = std::mem::replace(&mut shell.syntax_error, false);
    for segment in segments {
        check_traps(shell);
        if shell.should_exit.is_some() || shell.flow != Flow::None {
            break;
        }
        if let Some(message) = &segment.syntax_error {
            eprintln!(
                "zlom: błąd składni: linia {}, kolumna {}: {message}",
                segment.line, segment.col
            );
            status = 2;
            shell.last_status = status;
            break;
        }
        // Łącznik &&/||: segment warunkowy; pominięty nie zmienia
        // statusu (jak w bashu `a && b || c`). Pominięty segment
        // nadal musi być poprawny składniowo (`false && fi` to
        // błąd składni, nie ciche pominięcie).
        match segment.connector {
            Connector::And if status != 0 => {
                if !validate_segment(shell, &segment) {
                    status = 2;
                    shell.last_status = status;
                    break;
                }
                continue;
            }
            Connector::Or if status == 0 => {
                if !validate_segment(shell, &segment) {
                    status = 2;
                    shell.last_status = status;
                    break;
                }
                continue;
            }
            _ => {}
        }
        if guard::is_fork_bomb(&segment.text)
            && !check_guard(shell, "bomba forkowa: funkcja wywołująca samą siebie w tle")
        {
            status = 1;
            shell.last_status = status;
            continue;
        }
        let text = segment.text.trim();
        if text.is_empty() {
            continue;
        }
        let expanded = expand_aliases(shell, &segment.text);
        let to_run = if segment.background {
            format!("{expanded} &")
        } else {
            expanded
        };
        // Segment, po którym stoi jeszcze &&/||, nie jest ostatnim
        // ogniwem łańcucha: set -e nie może na nim wyjść.
        if segment.chain_continues {
            shell.condition_depth += 1;
        }
        status = if segment.stdin_null {
            // Prawa strona `alias x='...' | x`: definicja aliasu nie
            // produkuje wyjścia, więc stdin to /dev/null (jak pusty potok).
            let mut guard = FdGuard::new();
            if let Ok(file) = std::fs::File::open("/dev/null") {
                guard.redirect(file_raw_fd(&file), 0);
                drop(file);
            }
            let status = run_parsed(shell, &to_run, segment.line, segment.col);
            drop(guard);
            status
        } else {
            run_parsed(shell, &to_run, segment.line, segment.col)
        };
        if segment.chain_continues {
            shell.condition_depth -= 1;
        }
        shell.last_status = status;
        if shell.syntax_error {
            // Błąd składni przerywa resztę źródła (jak bash):
            // późniejszy segment nie może przykryć kodu 2.
            status = 2;
            shell.last_status = status;
            break;
        }
    }
    shell.syntax_error = outer_syntax_error;
    status
}

/// Sama walidacja składni pominiętego segmentu &&/|| (bez wykonania).
/// False = błąd składni (już wypisany).
fn validate_segment(shell: &Shell, segment: &Segment) -> bool {
    let expanded = expand_aliases(shell, &segment.text);
    if expanded.trim().is_empty() {
        return true;
    }
    let tokens = match tokenize_pos(&expanded) {
        Ok(tokens) => tokens,
        Err(msg) => {
            eprintln!("zlom: {}", msg.shifted(segment.line, segment.col));
            return false;
        }
    };
    if tokens
        .iter()
        .all(|(t, _)| matches!(t, Token::Newline | Token::Semi))
    {
        return true;
    }
    match parse_pos(tokens) {
        Ok(_) => true,
        Err(msg) => {
            eprintln!(
                "zlom: błąd składni: {}",
                msg.shifted(segment.line, segment.col)
            );
            false
        }
    }
}

/// Jedna linia (REPL po zebraniu kontynuacji PS2).
#[allow(dead_code)]
pub fn run_line(shell: &mut Shell, line: &str) -> i32 {
    run_source(shell, line)
}

/// Linia z ekspansją aliasów — aliasy rozwija `run_source` per segment,
/// więc alias zdefiniowany wcześniej w tej samej linii działa po
/// `;`, `&&`, `||` i `|`.
pub fn run_line_expanded(shell: &mut Shell, line: &str) -> i32 {
    run_source(shell, line)
}

/// Skrypt: cała treść naraz (konstrukcje wielolinijkowe), nie linia po linii.
pub fn run_script(shell: &mut Shell, content: &str) -> i32 {
    // `zlom plik` dla pliku bez obcego rozszerzenia, ale z obcym
    // shebangiem (#!/usr/bin/env python3): main.rs woła nas z treścią
    // pliku $0, więc wykrywamy to po zgodności treści z plikiem $0
    // i uruchamiamy natywnie / przez auto-tłumaczenie zamiast
    // parsować obcy kod jako powłokę. source obsługuje to wcześniej
    // w cmd_source, więc tu trafia głównie ścieżka `zlom plik`.
    if crate::translate_cmd::foreign_shebang(content) {
        let path = shell.arg0.clone();
        if std::fs::read_to_string(&path)
            .map(|c| c == content)
            .unwrap_or(false)
        {
            let args = shell.positional.clone();
            let mut err = io::stderr();
            if let Some(status) = crate::translate_cmd::try_auto_run(shell, &path, &args, &mut err)
            {
                shell.last_status = status;
                return status;
            }
        }
    }
    run_source(shell, content)
}

/// Parsuje i wykonuje segment; `base_line`/`base_col` to początek
/// segmentu w całym źródle, żeby błędy składni wskazywały prawdziwą
/// linię i kolumnę w skrypcie, nie w segmencie.
fn run_parsed(shell: &mut Shell, text: &str, base_line: usize, base_col: usize) -> i32 {
    shell.current_line = base_line;
    let tokens = match tokenize_pos(text) {
        Ok(tokens) => tokens,
        Err(msg) => {
            eprintln!("zlom: {}", msg.shifted(base_line, base_col));
            shell.last_status = 2;
            shell.syntax_error = true;
            return 2;
        }
    };
    if tokens
        .iter()
        .all(|(t, _)| matches!(t, Token::Newline | Token::Semi))
    {
        return shell.last_status;
    }
    let list = match parse_pos(tokens) {
        Ok(list) => list,
        Err(msg) => {
            eprintln!("zlom: błąd składni: {}", msg.shifted(base_line, base_col));
            shell.last_status = 2;
            shell.syntax_error = true;
            return 2;
        }
    };
    run_list(shell, &list)
}

/// Podstawienie komendy: podpowłoka (migawka stanu) + przechwycenie stdout.
/// Końcowe znaki nowej linii są ucinane, jak w bashu.
pub fn run_cmdsub(shell: &mut Shell, script: &str) -> String {
    if shell.cmdsub_depth >= 64 {
        eprintln!("zlom: za głębokie zagnieżdżenie $(...) (limit 64)");
        shell.last_cmdsub_status = Some(1);
        return String::new();
    }
    shell.cmdsub_depth += 1;
    let result = run_cmdsub_inner(shell, script);
    shell.cmdsub_depth -= 1;
    result
}

fn run_cmdsub_inner(shell: &mut Shell, script: &str) -> String {
    // Idiom $(<plik): treść pliku bez uruchamiania komendy.
    let trimmed = script.trim();
    if let Some(target) = trimmed.strip_prefix('<') {
        let target = target.trim();
        if !target.is_empty()
            && !target
                .chars()
                .any(|c| matches!(c, ' ' | '\t' | '\n' | ';' | '|' | '&' | '<' | '>' | '`'))
        {
            let path = match crate::lexer::lex_fragment(target) {
                Ok(word) => expand_word_single(shell, &word),
                Err(_) => target.to_string(),
            };
            // Limit: $(< /dev/zero) nie może zalać pamięci.
            let capped = crate::secure_io::read_capped_string(
                std::path::Path::new(&path),
                crate::secure_io::MAX_SCRIPT_BYTES,
            );
            return match capped {
                Ok(mut content) => {
                    shell.last_cmdsub_status = Some(0);
                    while content.ends_with('\n') {
                        content.pop();
                    }
                    content
                }
                Err(e) => {
                    eprintln!("zlom: {path}: {e}");
                    shell.last_cmdsub_status = Some(1);
                    String::new()
                }
            };
        }
    }
    let snapshot = shell.snapshot();
    shell.begin_subshell();
    let (status, bytes) = with_stdout_capture(shell, |shell| run_source(shell, script));
    // `exit`/sygnał w podpowłoce podstawienia: status z should_exit.
    let status = shell.should_exit.unwrap_or(status);
    shell.restore(snapshot);
    shell.last_cmdsub_status = Some(status);
    let mut text = String::from_utf8_lossy(&bytes).to_string();
    while text.ends_with('\n') {
        text.pop();
    }
    text
}

/// Podstawienie procesu `<(cmd)` / `>(cmd)`: fork z potokiem,
/// rozwija się do ścieżki /dev/fd/N. Fd zamyka wykonawca po komendzie
/// (jak bash — przypisanie x=<(cmd) nie trzyma fd na później).
pub fn run_procsub(shell: &mut Shell, script: &str, output: bool) -> String {
    if shell.procsub_fds.len() >= 64 {
        eprintln!("zlom: za dużo aktywnych podstawień procesów (limit 64)");
        return "/dev/null".to_string();
    }
    flush_stdio();
    let (read_fd, write_fd) = match sys_pipe() {
        Some(pair) => pair,
        None => return "/dev/null".to_string(),
    };
    // Fd zwracany komendzie musi przetrwać exec (ścieżka /dev/fd/N).
    let parent_fd = if output { write_fd } else { read_fd };
    clear_cloexec(parent_fd);
    #[cfg(unix)]
    {
        let pid = unsafe { ffi::fork() };
        if pid == 0 {
            shell.apply_child_signal_dispositions();
            shell.begin_subshell();
            let bashpid = sys::getpid().to_string();
            shell.set_var("BASHPID", &bashpid, false);
            shell.job_control = false;
            if output {
                sys_dup2(read_fd, 0);
            } else {
                sys_dup2(write_fd, 1);
            }
            sys_close(read_fd);
            sys_close(write_fd);
            shell.should_exit = None;
            shell.flow = Flow::None;
            let status = run_source(shell, script);
            let status = shell.should_exit.unwrap_or(status);
            shell.last_status = status;
            run_exit_trap(shell);
            let status = shell.should_exit.unwrap_or(status);
            flush_stdio();
            unsafe { ffi::_exit(status) }
        } else if pid > 0 {
            sys_close(if output { read_fd } else { write_fd });
            shell.procsub_fds.push(parent_fd);
            return format!("/dev/fd/{parent_fd}");
        }
    }
    sys_close(read_fd);
    sys_close(write_fd);
    "/dev/null".to_string()
}

#[cfg(unix)]
fn clear_cloexec(fd: i32) {
    // F_SETFD = 2, FD_CLOEXEC = 1: zerujemy flagę.
    unsafe {
        ffi::fcntl(fd, 2, 0);
    }
}
#[cfg(not(unix))]
fn clear_cloexec(_fd: i32) {}

fn close_procsub_fds(shell: &mut Shell) {
    for fd in shell.procsub_fds.drain(..) {
        sys_close(fd);
    }
}

/// Uruchamia `f` z fd 1 przekierowanym do potoku czytanego w wątku
/// (bez zakleszczenia przy wyjściu większym niż bufor potoku).
fn with_stdout_capture<F>(shell: &mut Shell, f: F) -> (i32, Vec<u8>)
where
    F: FnOnce(&mut Shell) -> i32,
{
    flush_stdio();
    let (read_fd, write_fd) = match sys_pipe() {
        Some(pair) => pair,
        None => return (f(shell), Vec::new()),
    };
    let reader = spawn_pipe_reader(read_fd, crate::secure_io::MAX_CAPTURE_BYTES);
    let mut guard = FdGuard::new();
    guard.redirect(write_fd, 1);
    sys_close(write_fd);
    let status = f(shell);
    flush_stdio();
    drop(guard);
    let bytes = reader.join().unwrap_or_default();
    (status, bytes)
}

fn spawn_pipe_reader(read_fd: i32, cap: usize) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        #[cfg(unix)]
        {
            use std::os::unix::io::FromRawFd;
            let mut file = unsafe { std::fs::File::from_raw_fd(read_fd) };
            let mut buf = [0u8; 8192];
            let mut truncated = false;
            loop {
                match file.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        let room = cap.saturating_sub(bytes.len());
                        if room > 0 {
                            bytes.extend_from_slice(&buf[..n.min(room)]);
                        }
                        if n > room {
                            truncated = true;
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
            if truncated {
                eprintln!("zlom: przechwycone wyjście przekracza limit {cap} bajtów — obcinam");
            }
        }
        #[cfg(not(unix))]
        {
            let _ = read_fd;
        }
        bytes
    })
}

fn spawn_pipe_writer(write_fd: i32, bytes: Vec<u8>) {
    std::thread::spawn(move || {
        #[cfg(unix)]
        {
            use std::os::unix::io::FromRawFd;
            let mut file = unsafe { std::fs::File::from_raw_fd(write_fd) };
            let _ = file.write_all(&bytes);
        }
        #[cfg(not(unix))]
        {
            let _ = (write_fd, bytes);
        }
    });
}

// ---------------------------------------------------------------------------
// Dzielenie źródła na segmenty (alias w tej samej linii po ;)
// ---------------------------------------------------------------------------

/// Łącznik przed segmentem: `;`/nowa linia, `&&`, `||`, albo `|`
/// po samej definicji aliasu (wtedy stdin segmentu to /dev/null).
#[derive(Clone, Copy, PartialEq)]
enum Connector {
    Seq,
    And,
    Or,
    PipeAlias,
}

struct Segment {
    text: String,
    /// Początek segmentu w źródle (1-based), do pozycji błędów składni.
    line: usize,
    col: usize,
    background: bool,
    connector: Connector,
    stdin_null: bool,
    /// Po segmencie stoi jeszcze &&/|| (set -e nie wychodzi na nim).
    chain_continues: bool,
    /// Segment syntetyczny: błąd składni wykryty przy dzieleniu
    /// (wiszący `&&`/`||`, pusty segment przed `;`), którego parser
    /// by nie zobaczył, bo separator zniknął przy dzieleniu.
    syntax_error: Option<String>,
}

/// Skaner współdzielony przez dzielenie na segmenty i ekspansję aliasów:
/// pilnuje cytowania, $( ), ${ }, (( )), [[ ]], heredoców i zagnieżdżenia
/// konstrukcji if/for/while/case, żeby separatory i słowa kluczowe
/// rozpoznawać tylko tam, gdzie naprawdę są.
struct Scanner {
    chars: Vec<char>,
    i: usize,
    /// Stos konstrukcji: "if", "for", "while", "until", "case", "select".
    constructs: Vec<&'static str>,
    brace_depth: usize,
    paren_depth: usize,
    cond_depth: usize,
    at_command_start: bool,
    /// W case: następne słowo to wzorzec, nie komenda.
    expect_case_pattern: bool,
    prev_word: String,
    pending_heredocs: Vec<(String, bool)>,
}

impl Scanner {
    fn new(input: &str) -> Self {
        Scanner {
            chars: input.chars().collect(),
            i: 0,
            constructs: Vec::new(),
            brace_depth: 0,
            paren_depth: 0,
            cond_depth: 0,
            at_command_start: true,
            expect_case_pattern: false,
            prev_word: String::new(),
            pending_heredocs: Vec::new(),
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.i).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<char> {
        self.chars.get(self.i + offset).copied()
    }

    fn depth(&self) -> usize {
        self.constructs.len() + self.brace_depth + self.paren_depth + self.cond_depth
    }

    /// Przeskakuje cytowany fragment od znaku cudzysłowu/apostrofu/backticka.
    fn skip_quoted(&mut self) {
        let quote = self.chars[self.i];
        self.i += 1;
        while self.i < self.chars.len() {
            let c = self.chars[self.i];
            if quote != '\'' && c == '\\' {
                self.i += 2;
                continue;
            }
            self.i += 1;
            if c == quote {
                break;
            }
        }
        self.at_command_start = false;
    }

    /// Przeskakuje ${...} (z zagnieżdżeniem) od znaku $.
    fn skip_braced(&mut self) {
        let mut depth = 0i32;
        while self.i < self.chars.len() {
            match self.chars[self.i] {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    self.i += 1;
                    if depth == 0 {
                        break;
                    }
                    continue;
                }
                _ => {}
            }
            self.i += 1;
        }
        self.at_command_start = false;
    }

    /// Jeśli od bieżącej pozycji stoi `((...))` arytmetyczne, przeskakuje
    /// całość i zwraca true. Zagnieżdżona podpowłoka `((cmd); ...)` daje false.
    fn try_skip_arith(&mut self) -> bool {
        if self.peek() != Some('(') || self.peek_at(1) != Some('(') {
            return false;
        }
        let mut depth = 1i32;
        let mut j = self.i + 2;
        while j < self.chars.len() {
            match self.chars[j] {
                '\'' | '"' => {
                    let quote = self.chars[j];
                    j += 1;
                    while j < self.chars.len() && self.chars[j] != quote {
                        if quote == '"' && self.chars[j] == '\\' {
                            j += 1;
                        }
                        j += 1;
                    }
                    j += 1;
                }
                '(' => {
                    depth += 1;
                    j += 1;
                }
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        if self.chars.get(j + 1) == Some(&')') {
                            self.i = j + 2;
                            self.at_command_start = false;
                            return true;
                        }
                        return false;
                    }
                    j += 1;
                }
                _ => j += 1,
            }
        }
        false
    }

    /// Rejestruje heredoc po `<<` (nie `<<<`): czyta delimiter.
    /// Zwraca true, gdy to był heredoc (pozycja za delimiterem).
    fn try_register_heredoc(&mut self) -> bool {
        if self.peek() != Some('<') || self.peek_at(1) != Some('<') {
            return false;
        }
        if self.peek_at(2) == Some('<') {
            return false; // here-string
        }
        // ((x<<2)) obsługuje try_skip_arith; tu jesteśmy poza arytmetyką.
        let mut j = self.i + 2;
        let strip_tabs = if self.chars.get(j) == Some(&'-') {
            j += 1;
            true
        } else {
            false
        };
        while matches!(self.chars.get(j), Some(' ') | Some('\t')) {
            j += 1;
        }
        let mut delim = String::new();
        while j < self.chars.len() {
            let c = self.chars[j];
            if matches!(
                c,
                ' ' | '\t' | '\r' | '\n' | ';' | '&' | '|' | '(' | ')' | '<' | '>'
            ) {
                break;
            }
            if c == '\'' || c == '"' {
                j += 1;
                while j < self.chars.len() && self.chars[j] != c {
                    delim.push(self.chars[j]);
                    j += 1;
                }
                j += 1;
            } else if c == '\\' && j + 1 < self.chars.len() {
                delim.push(self.chars[j + 1]);
                j += 2;
            } else {
                delim.push(c);
                j += 1;
            }
        }
        if delim.is_empty() {
            return false;
        }
        self.pending_heredocs.push((delim, strip_tabs));
        self.i = j;
        self.at_command_start = false;
        true
    }

    /// Po znaku nowej linii: konsumuje treści oczekujących heredoców.
    /// Pozycja ląduje za linią delimitera (włącznie z jej \n).
    fn consume_heredoc_bodies(&mut self) {
        for (delim, strip_tabs) in std::mem::take(&mut self.pending_heredocs) {
            loop {
                if self.i >= self.chars.len() {
                    break;
                }
                let start = self.i;
                while self.i < self.chars.len() && self.chars[self.i] != '\n' {
                    self.i += 1;
                }
                let mut line: String = self.chars[start..self.i].iter().collect();
                if self.i < self.chars.len() {
                    self.i += 1;
                }
                if strip_tabs {
                    line = line.trim_start_matches('\t').to_string();
                }
                if line == delim {
                    break;
                }
            }
        }
    }

    /// Czyta słowo [A-Za-z0-9_-]+ od bieżącej pozycji, aktualizuje stos
    /// konstrukcji. Zwraca słowo.
    fn read_word(&mut self) -> String {
        let start = self.i;
        while matches!(self.peek(), Some(c) if c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            self.i += 1;
        }
        let word: String = self.chars[start..self.i].iter().collect();
        if self.expect_case_pattern && word == "esac" && self.constructs.last() == Some(&"case") {
            // esac po ;; kończy case, nie jest wzorcem.
            self.constructs.pop();
            self.expect_case_pattern = false;
            self.at_command_start = false;
            self.prev_word = word.clone();
            return word;
        }
        if self.cond_depth == 0 && self.at_command_start && !self.expect_case_pattern {
            match word.as_str() {
                "if" => self.constructs.push("if"),
                "for" => self.constructs.push("for"),
                "while" => self.constructs.push("while"),
                "until" => self.constructs.push("until"),
                "case" => self.constructs.push("case"),
                "select" => self.constructs.push("select"),
                "fi" => self.pop_construct(&["if"]),
                "done" => self.pop_construct(&["for", "while", "until", "select"]),
                "esac" => self.pop_construct(&["case"]),
                _ => {}
            }
            self.at_command_start = matches!(
                word.as_str(),
                "then" | "do" | "else" | "elif" | "!" | "time" | "coproc"
            );
            if word == "in" && self.constructs.last() == Some(&"case") {
                self.expect_case_pattern = true;
            }
        } else {
            if word == "in" && self.constructs.last() == Some(&"case") && self.prev_word != "case" {
                // `case $x in` — in nie jest na początku komendy.
                self.expect_case_pattern = true;
            }
            self.at_command_start = false;
        }
        self.prev_word = word.clone();
        word
    }

    fn pop_construct(&mut self, kinds: &[&str]) {
        if let Some(pos) = self
            .constructs
            .iter()
            .rposition(|kind| kinds.contains(kind))
        {
            self.constructs.truncate(pos);
        }
    }
}

#[allow(unused_assignments)]
fn split_segments(input: &str) -> Vec<Segment> {
    let mut scanner = Scanner::new(input);
    let mut segments: Vec<Segment> = Vec::new();
    let mut seg_start = 0usize;
    let mut seg_has_content = false;
    let mut next_connector = Connector::Seq;
    let mut next_stdin_null = false;
    // Indeks pierwszego segmentu bieżącego łańcucha &&/|| (do scalenia
    // przy końcowym & — cały łańcuch idzie w tło jak w bashu).
    let mut chain_start: Option<usize> = None;

    // Linia/kolumna początku segmentu w źródle (pozycje błędów).
    let segment_pos = |chars: &[char], start: usize| -> (usize, usize) {
        let mut line = 1usize;
        let mut col = 1usize;
        for c in &chars[..start] {
            if *c == '\n' {
                line += 1;
                col = 1;
            } else {
                col += 1;
            }
        }
        (line, col)
    };
    macro_rules! push_segment {
        ($end:expr, $background:expr) => {{
            let (line, col) = segment_pos(&scanner.chars, seg_start);
            segments.push(Segment {
                text: scanner.chars[seg_start..$end].iter().collect(),
                line,
                col,
                background: $background,
                connector: next_connector,
                stdin_null: next_stdin_null,
                chain_continues: false,
                syntax_error: None,
            });
            next_connector = Connector::Seq;
            next_stdin_null = false;
        }};
    }
    // Segment-błąd składni w miejscu operatora (pozycja = scanner.i):
    // wiszący &&/|| albo pusty segment przed `;`. Connector Seq, żeby
    // błąd nie został pominięty przez warunek &&/||.
    macro_rules! push_error_segment {
        ($message:expr) => {{
            let (line, col) = segment_pos(&scanner.chars, scanner.i);
            segments.push(Segment {
                text: String::new(),
                line,
                col,
                background: false,
                connector: Connector::Seq,
                stdin_null: false,
                chain_continues: false,
                syntax_error: Some($message.to_string()),
            });
            next_connector = Connector::Seq;
            next_stdin_null = false;
            chain_start = None;
        }};
    }

    while scanner.i < scanner.chars.len() {
        let c = scanner.chars[scanner.i];
        match c {
            '\'' | '"' | '`' => {
                seg_has_content = true;
                scanner.skip_quoted();
            }
            '\\' => {
                seg_has_content = true;
                scanner.i += 2;
                scanner.at_command_start = false;
            }
            '$' if scanner.peek_at(1) == Some('{') => {
                seg_has_content = true;
                scanner.skip_braced();
            }
            '$' if scanner.peek_at(1) == Some('(') && scanner.peek_at(2) == Some('(') => {
                // $((...)) przeskakujemy w całości, $(...) skanujemy normalnie
                // (separatory w środku chroni paren_depth).
                seg_has_content = true;
                scanner.i += 1; // na pierwszy (
                if !scanner.try_skip_arith() {
                    scanner.paren_depth += 1;
                    scanner.i += 1;
                    scanner.at_command_start = true;
                }
            }
            '#' if scanner.at_command_start
                || matches!(
                    scanner.chars.get(scanner.i.wrapping_sub(1)),
                    Some(' ') | Some('\t') | Some('\n') | Some(';') | Some('&') | Some('|')
                ) =>
            {
                // Komentarz do końca linii (nowa linia zostanie separatorem).
                while scanner.i < scanner.chars.len() && scanner.chars[scanner.i] != '\n' {
                    scanner.i += 1;
                }
            }
            '<' if scanner.cond_depth == 0 && scanner.try_register_heredoc() => {
                seg_has_content = true;
            }
            '(' => {
                seg_has_content = true;
                if scanner.cond_depth == 0 && scanner.try_skip_arith() {
                    continue;
                }
                scanner.paren_depth += 1;
                scanner.i += 1;
                scanner.at_command_start = true;
                if scanner.constructs.last() == Some(&"case") {
                    scanner.expect_case_pattern = true;
                }
            }
            ')' => {
                seg_has_content = true;
                scanner.paren_depth = scanner.paren_depth.saturating_sub(1);
                scanner.i += 1;
                scanner.at_command_start = true;
                scanner.expect_case_pattern = false;
            }
            '{' if is_scanner_delimiter(scanner.peek_at(1)) => {
                seg_has_content = true;
                scanner.brace_depth += 1;
                scanner.i += 1;
                scanner.at_command_start = true;
            }
            '}' if is_scanner_delimiter(scanner.peek_at(1)) => {
                seg_has_content = true;
                scanner.brace_depth = scanner.brace_depth.saturating_sub(1);
                scanner.i += 1;
                scanner.at_command_start = false;
            }
            '[' if scanner.peek_at(1) == Some('[')
                && is_scanner_delimiter(scanner.peek_at(2))
                && scanner.at_command_start =>
            {
                seg_has_content = true;
                scanner.cond_depth += 1;
                scanner.i += 2;
                scanner.at_command_start = false;
            }
            ']' if scanner.peek_at(1) == Some(']') && scanner.cond_depth > 0 => {
                seg_has_content = true;
                scanner.cond_depth -= 1;
                scanner.i += 2;
                scanner.at_command_start = false;
            }
            ';' if scanner.cond_depth == 0 => {
                if scanner.peek_at(1) == Some(';') {
                    // ;; w case: następna gałąź to wzorzec.
                    scanner.i += 2;
                    if scanner.peek() == Some('&') {
                        scanner.i += 1;
                    }
                    scanner.at_command_start = true;
                    if scanner.constructs.last() == Some(&"case") {
                        scanner.expect_case_pattern = true;
                    }
                    continue;
                }
                if scanner.depth() == 0 && seg_has_content && scanner.pending_heredocs.is_empty() {
                    push_segment!(scanner.i, false);
                    scanner.i += 1;
                    seg_start = scanner.i;
                    seg_has_content = false;
                    chain_start = None;
                } else if scanner.depth() == 0
                    && !seg_has_content
                    && scanner.pending_heredocs.is_empty()
                {
                    // Pusty segment przed `;` (`; echo`, `echo;;` to
                    // osobny token, `echo &;`, `echo && ; echo`):
                    // błąd składni jak w bashu, nie ciche pominięcie.
                    push_error_segment!("nieoczekiwany token: ;");
                    scanner.i += 1;
                    seg_start = scanner.i;
                    seg_has_content = false;
                } else {
                    scanner.i += 1;
                }
                scanner.at_command_start = true;
            }
            '\n' => {
                scanner.i += 1;
                if !scanner.pending_heredocs.is_empty() {
                    scanner.consume_heredoc_bodies();
                    // Po heredocu linia się skończyła: granica segmentu.
                    if scanner.depth() == 0 && seg_has_content {
                        push_segment!(scanner.i, false);
                        seg_start = scanner.i;
                        seg_has_content = false;
                        chain_start = None;
                    }
                } else if scanner.depth() == 0 && seg_has_content {
                    push_segment!(scanner.i - 1, false);
                    seg_start = scanner.i;
                    seg_has_content = false;
                    chain_start = None;
                }
                scanner.at_command_start = true;
            }
            '&' if scanner.cond_depth == 0 => {
                let prev = if scanner.i > 0 {
                    scanner.chars.get(scanner.i - 1).copied()
                } else {
                    None
                };
                if scanner.peek_at(1) == Some('&') {
                    // && na głębokości 0: granica segmentu, żeby alias
                    // zdefiniowany przed && działał po nim.
                    if scanner.depth() == 0
                        && seg_has_content
                        && scanner.pending_heredocs.is_empty()
                    {
                        if chain_start.is_none() {
                            chain_start = Some(segments.len());
                        }
                        push_segment!(scanner.i, false);
                        scanner.i += 2;
                        seg_start = scanner.i;
                        seg_has_content = false;
                        next_connector = Connector::And;
                    } else if scanner.depth() == 0
                        && !seg_has_content
                        && scanner.pending_heredocs.is_empty()
                        && matches!(next_connector, Connector::And | Connector::Or)
                    {
                        // `echo && && echo`: drugi operator bez komendy.
                        push_error_segment!("nieoczekiwany token: &&");
                        scanner.i += 2;
                        seg_start = scanner.i;
                        seg_has_content = false;
                    } else {
                        // Wiodące `&&` zostaje w tekście segmentu —
                        // parser zgłosi błąd z pozycją.
                        if scanner.depth() == 0 && !seg_has_content {
                            seg_has_content = true;
                        }
                        scanner.i += 2;
                    }
                    scanner.at_command_start = true;
                } else if scanner.peek_at(1) == Some('>')
                    || prev == Some('>')
                    || prev == Some('<')
                    || prev == Some('|')
                {
                    // &>file, 2>&1, <&0, |& — nie separator.
                    scanner.i += 1;
                    scanner.at_command_start = false;
                } else if scanner.depth() == 0
                    && seg_has_content
                    && scanner.pending_heredocs.is_empty()
                {
                    // Końcowe &: cały łańcuch &&/|| idzie w tło w
                    // całości (jak w bashu), więc segmenty łańcucha
                    // scalamy z powrotem w jeden segment tła.
                    if let Some(start) = chain_start.take() {
                        if start < segments.len() {
                            let current: String =
                                scanner.chars[seg_start..scanner.i].iter().collect();
                            let chain: Vec<Segment> = segments.drain(start..).collect();
                            let mut text = String::new();
                            let mut connector = Connector::Seq;
                            let (mut chain_line, mut chain_col) = (1usize, 1usize);
                            for (idx, seg) in chain.into_iter().enumerate() {
                                if idx == 0 {
                                    connector = seg.connector;
                                    chain_line = seg.line;
                                    chain_col = seg.col;
                                } else {
                                    text.push_str(match seg.connector {
                                        Connector::And => " && ",
                                        Connector::Or => " || ",
                                        _ => "; ",
                                    });
                                }
                                text.push_str(seg.text.trim());
                            }
                            text.push_str(match next_connector {
                                Connector::And => " && ",
                                Connector::Or => " || ",
                                _ => "; ",
                            });
                            text.push_str(current.trim());
                            segments.push(Segment {
                                text,
                                line: chain_line,
                                col: chain_col,
                                background: true,
                                connector,
                                stdin_null: false,
                                chain_continues: false,
                                syntax_error: None,
                            });
                            next_connector = Connector::Seq;
                            next_stdin_null = false;
                            scanner.i += 1;
                            seg_start = scanner.i;
                            seg_has_content = false;
                            scanner.at_command_start = true;
                            continue;
                        }
                    }
                    push_segment!(scanner.i, true);
                    scanner.i += 1;
                    seg_start = scanner.i;
                    seg_has_content = false;
                    scanner.at_command_start = true;
                } else {
                    scanner.i += 1;
                    scanner.at_command_start = true;
                }
            }
            '|' if scanner.cond_depth == 0 => {
                if scanner.peek_at(1) == Some('|') {
                    // || na głębokości 0: granica segmentu (jak &&).
                    if scanner.depth() == 0
                        && seg_has_content
                        && scanner.pending_heredocs.is_empty()
                    {
                        if chain_start.is_none() {
                            chain_start = Some(segments.len());
                        }
                        push_segment!(scanner.i, false);
                        scanner.i += 2;
                        seg_start = scanner.i;
                        seg_has_content = false;
                        next_connector = Connector::Or;
                    } else if scanner.depth() == 0
                        && !seg_has_content
                        && scanner.pending_heredocs.is_empty()
                        && matches!(next_connector, Connector::And | Connector::Or)
                    {
                        push_error_segment!("nieoczekiwany token: ||");
                        scanner.i += 2;
                        seg_start = scanner.i;
                        seg_has_content = false;
                    } else {
                        if scanner.depth() == 0 && !seg_has_content {
                            seg_has_content = true;
                        }
                        scanner.i += 2;
                    }
                } else if scanner.depth() == 0
                    && seg_has_content
                    && scanner.pending_heredocs.is_empty()
                    && is_alias_definition(
                        &scanner.chars[seg_start..scanner.i]
                            .iter()
                            .collect::<String>(),
                    )
                {
                    // `alias x='...' | x`: lewa strona to sama definicja
                    // aliasu (bez wyjścia), więc dzielimy segment i prawa
                    // strona dostaje pusty stdin jak z potoku.
                    push_segment!(scanner.i, false);
                    scanner.i += 1;
                    if scanner.peek() == Some('&') {
                        scanner.i += 1; // |&
                    }
                    seg_start = scanner.i;
                    seg_has_content = false;
                    next_connector = Connector::PipeAlias;
                    next_stdin_null = true;
                    chain_start = None;
                } else {
                    scanner.i += 1;
                }
                scanner.at_command_start = true;
            }
            ' ' | '\t' | '\r' => {
                scanner.i += 1;
            }
            c if c.is_ascii_alphabetic() || c == '_' => {
                seg_has_content = true;
                scanner.read_word();
            }
            _ => {
                seg_has_content = true;
                scanner.i += 1;
                if c == '!' && scanner.at_command_start {
                    // Negacja potoku: następne słowo to komenda.
                } else {
                    scanner.at_command_start = false;
                }
            }
        }
    }
    if !seg_has_content && matches!(next_connector, Connector::And | Connector::Or) {
        // Wiszący `&&`/`||` na końcu źródła (też po komentarzu albo
        // nowej linii): brak komendy to błąd składni, nie sukces.
        // Pozycja: koniec źródła.
        scanner.i = scanner.chars.len();
        push_error_segment!(if next_connector == Connector::And {
            "brak komendy po &&"
        } else {
            "brak komendy po ||"
        });
    } else if seg_start < scanner.chars.len() {
        let text: String = scanner.chars[seg_start..].iter().collect();
        if !text.trim().is_empty() {
            let (line, col) = segment_pos(&scanner.chars, seg_start);
            segments.push(Segment {
                text,
                line,
                col,
                background: false,
                connector: next_connector,
                stdin_null: next_stdin_null,
                chain_continues: false,
                syntax_error: None,
            });
        }
    }
    for idx in 0..segments.len().saturating_sub(1) {
        if matches!(segments[idx + 1].connector, Connector::And | Connector::Or) {
            segments[idx].chain_continues = true;
        }
    }
    segments
}

/// Czy segment to sama definicja aliasu (`alias x='...' [y='...']`),
/// ewentualnie z przekierowaniem. Używane przy dzieleniu po `|`.
fn is_alias_definition(text: &str) -> bool {
    let text = text.trim();
    let Some(rest) = text.strip_prefix("alias") else {
        return false;
    };
    if !rest.starts_with(|c: char| c.is_whitespace()) {
        return false;
    }
    rest.contains('=')
}

fn is_scanner_delimiter(c: Option<char>) -> bool {
    match c {
        None => true,
        Some(c) => matches!(
            c,
            ' ' | '\t' | '\r' | '\n' | ';' | '&' | '|' | '(' | ')' | '<' | '>'
        ),
    }
}

// ---------------------------------------------------------------------------
// Ekspansja aliasów
// ---------------------------------------------------------------------------

/// Rozwija aliasy na początku każdej komendy w segmencie (po ; && || | &
/// nowej linii, then/do/else/{/(). Alias wskazujący na inny alias rozwija
/// się rekurencyjnie, alias na samego siebie (`ls='ls -l'`) raz.
/// Nie rozwija wzorców case, treści heredoców ani [[ ]].
fn expand_aliases(shell: &Shell, line: &str) -> String {
    if shell.aliases.is_empty() {
        return line.to_string();
    }
    let mut scanner = Scanner::new(line);
    let mut out = String::new();
    let mut copied_until = 0usize;
    // Alias kończący się spacją: następne słowo też jest aliasem (bash).
    let mut expand_next_word = false;

    while scanner.i < scanner.chars.len() {
        let c = scanner.chars[scanner.i];
        match c {
            '\'' | '"' | '`' => scanner.skip_quoted(),
            '\\' => {
                scanner.i += 2;
                scanner.at_command_start = false;
            }
            '$' if scanner.peek_at(1) == Some('{') => scanner.skip_braced(),
            '<' if scanner.cond_depth == 0 && scanner.try_register_heredoc() => {}
            '\n' => {
                scanner.i += 1;
                if !scanner.pending_heredocs.is_empty() {
                    scanner.consume_heredoc_bodies();
                }
                scanner.at_command_start = true;
            }
            '(' => {
                if scanner.cond_depth == 0 && scanner.try_skip_arith() {
                    continue;
                }
                scanner.paren_depth += 1;
                scanner.i += 1;
                scanner.at_command_start = true;
                if scanner.constructs.last() == Some(&"case") {
                    scanner.expect_case_pattern = true;
                }
            }
            ')' => {
                scanner.paren_depth = scanner.paren_depth.saturating_sub(1);
                scanner.i += 1;
                scanner.at_command_start = true;
                scanner.expect_case_pattern = false;
            }
            '{' if is_scanner_delimiter(scanner.peek_at(1)) => {
                scanner.brace_depth += 1;
                scanner.i += 1;
                scanner.at_command_start = true;
            }
            '}' if is_scanner_delimiter(scanner.peek_at(1)) => {
                scanner.brace_depth = scanner.brace_depth.saturating_sub(1);
                scanner.i += 1;
                scanner.at_command_start = false;
            }
            '[' if scanner.peek_at(1) == Some('[')
                && is_scanner_delimiter(scanner.peek_at(2))
                && scanner.at_command_start =>
            {
                scanner.cond_depth += 1;
                scanner.i += 2;
                scanner.at_command_start = false;
            }
            ']' if scanner.peek_at(1) == Some(']') && scanner.cond_depth > 0 => {
                scanner.cond_depth -= 1;
                scanner.i += 2;
                scanner.at_command_start = false;
            }
            ';' | '&' | '|' if scanner.cond_depth == 0 => {
                // ;; kończy gałąź case.
                if c == ';' && scanner.peek_at(1) == Some(';') {
                    scanner.i += 2;
                    if scanner.peek() == Some('&') {
                        scanner.i += 1;
                    }
                    if scanner.constructs.last() == Some(&"case") {
                        scanner.expect_case_pattern = true;
                    }
                } else if (c == '&' || c == '|') && scanner.peek_at(1) == Some(c) {
                    scanner.i += 2;
                } else {
                    scanner.i += 1;
                }
                scanner.at_command_start = true;
            }
            ' ' | '\t' | '\r' => {
                scanner.i += 1;
            }
            c if c.is_ascii_alphabetic() || c == '_' => {
                let word_start = scanner.i;
                let was_command_start = scanner.at_command_start;
                let prev_word = scanner.prev_word.clone();
                let word = scanner.read_word();
                let expandable = scanner.cond_depth == 0
                    && !scanner.expect_case_pattern
                    && (was_command_start || expand_next_word)
                    && !matches!(
                        word.as_str(),
                        "if" | "then"
                            | "elif"
                            | "else"
                            | "fi"
                            | "for"
                            | "while"
                            | "until"
                            | "do"
                            | "done"
                            | "case"
                            | "esac"
                            | "in"
                            | "function"
                            | "select"
                            | "coproc"
                    )
                    && !matches!(prev_word.as_str(), "for" | "case" | "function" | "select")
                    && scanner.peek() != Some('=');
                expand_next_word = false;
                if expandable {
                    if let Some(replacement) = expand_alias_word(shell, &word) {
                        out.push_str(
                            &scanner.chars[copied_until..word_start]
                                .iter()
                                .collect::<String>(),
                        );
                        out.push_str(&replacement);
                        copied_until = scanner.i;
                        expand_next_word = replacement.ends_with(' ');
                        scanner.at_command_start = false;
                    }
                }
            }
            _ => {
                scanner.i += 1;
                if !(c == '!' && scanner.at_command_start) {
                    scanner.at_command_start = false;
                }
            }
        }
    }
    out.push_str(&scanner.chars[copied_until..].iter().collect::<String>());
    out
}

/// Rozwija alias i ewentualny alias na jego początku, z ochroną przed
/// cyklem (`ls='ls -l'` rozwija się raz). None = brak aliasu.
fn expand_alias_word(shell: &Shell, word: &str) -> Option<String> {
    let mut visited: Vec<String> = Vec::new();
    let mut current = word.to_string();
    let mut suffix = String::new();
    loop {
        let value = shell.aliases.get(&current)?;
        if visited.contains(&current) {
            return Some(format!("{current}{suffix}"));
        }
        visited.push(current.clone());
        let value = value.clone();
        // Pierwsze słowo wartości może być kolejnym aliasem.
        let first_end = value
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
            .unwrap_or(value.len());
        let first = &value[..first_end];
        if !first.is_empty()
            && shell.aliases.contains_key(first)
            && !visited.contains(&first.to_string())
        {
            suffix = format!("{}{}", &value[first_end..], suffix);
            current = first.to_string();
            continue;
        }
        return Some(format!("{value}{suffix}"));
    }
}

// ---------------------------------------------------------------------------
// Listy, &&/||, potoki
// ---------------------------------------------------------------------------

/// Strażnik bezpieczeństwa: true = wolno wykonać.
/// Interaktywnie pyta na terminalu, nieinteraktywnie ostrzega
/// (albo odmawia przy ZLOM_STRICT=1), ZLOM_UNSAFE=1 wyłącza.
pub fn check_guard(shell: &Shell, danger: &str) -> bool {
    let interactive_tty = shell.interactive && sys::isatty(0);
    match guard::guard_decision(true, interactive_tty, shell.unsafe_mode, shell.strict_mode) {
        GuardDecision::Allow => true,
        GuardDecision::Warn => {
            eprintln!("zlom: UWAGA (strażnik): {danger} — wykonuję (ZLOM_STRICT=1 odmawia, ZLOM_UNSAFE=1 wyłącza ostrzeżenia)");
            true
        }
        GuardDecision::Refuse => {
            eprintln!(
                "{}",
                crate::i18n::tr_shell(shell, "guard_refused", &[danger])
            );
            false
        }
        GuardDecision::Confirm => {
            eprint!(
                "{}",
                crate::i18n::tr_shell(shell, "guard_prompt", &[danger])
            );
            let _ = io::stderr().flush();
            // Czytamy odpowiedź bajt po bajcie (terminal w trybie
            // kanonicznym — edytor przywrócił termios po linii).
            let mut answer = String::new();
            while let Some(byte) = read_fd_byte(0) {
                if byte == b'\n' {
                    break;
                }
                // Limit: wklejony megabajt nie zalewa pamięci;
                // dłuższa odpowiedź i tak nie jest "tak".
                if answer.len() < 64 {
                    answer.push(byte as char);
                }
            }
            if guard::answer_is_yes(&answer) {
                true
            } else {
                eprintln!("zlom: strażnik: anulowano");
                false
            }
        }
    }
}

fn run_list(shell: &mut Shell, list: &CommandList) -> i32 {
    let mut status = shell.last_status;
    for item in &list.items {
        if shell.should_exit.is_some() || shell.flow != Flow::None {
            break;
        }
        status = run_and_or(shell, item);
        shell.last_status = status;
        check_traps(shell);
        status = shell.last_status;
    }
    status
}

fn run_and_or(shell: &mut Shell, item: &AndOr) -> i32 {
    // Łańcuch &&/|| z & na końcu działa w tle w całości (fork), jak w bashu.
    let background_chain = !item.rest.is_empty()
        && item
            .rest
            .last()
            .map(|(_, pipeline)| pipeline.background)
            .unwrap_or(false);
    if background_chain {
        let mut foreground = item.clone();
        if let Some((_, last)) = foreground.rest.last_mut() {
            last.background = false;
        }
        let description = describe_and_or(item);
        return fork_background(shell, description, move |shell| {
            run_and_or(shell, &foreground)
        });
    }

    let total = 1 + item.rest.len();
    let mut status = run_pipeline(shell, &item.first);
    shell.last_status = status;
    check_err_trap(shell, &item.first, status, total == 1);
    maybe_errexit(shell, &item.first, status, total == 1);
    for (index, (is_and, pipeline)) in item.rest.iter().enumerate() {
        if shell.should_exit.is_some() || shell.flow != Flow::None {
            break;
        }
        let should_run = if *is_and { status == 0 } else { status != 0 };
        if should_run {
            status = run_pipeline(shell, pipeline);
            shell.last_status = status;
            check_err_trap(shell, pipeline, status, index + 2 == total);
            maybe_errexit(shell, pipeline, status, index + 2 == total);
        }
    }
    status
}

/// `set -e`: wyjście przy błędzie potoku, który nie jest warunkiem,
/// negacją ani nieostatnim ogniwem łańcucha &&/||.
fn maybe_errexit(shell: &mut Shell, pipeline: &Pipeline, status: i32, is_last: bool) {
    if shell.errexit
        && status != 0
        && is_last
        && !pipeline.negate
        && !pipeline.background
        && shell.condition_depth == 0
        && shell.flow == Flow::None
        && shell.should_exit.is_none()
    {
        shell.should_exit = Some(status);
    }
}

fn describe_and_or(item: &AndOr) -> String {
    let mut parts = vec![describe_pipeline(&item.first)];
    for (is_and, pipeline) in &item.rest {
        parts.push(format!(
            "{} {}",
            if *is_and { "&&" } else { "||" },
            describe_pipeline(pipeline)
        ));
    }
    parts.join(" ")
}

fn describe_pipeline(pipeline: &Pipeline) -> String {
    pipeline
        .commands
        .iter()
        .map(|node| node.describe())
        .collect::<Vec<_>>()
        .join(" | ")
}

/// Wejście dla następnej komendy w potoku.
enum PipeInput {
    None,
    Bytes(Vec<u8>),
    Fd(i32),
}

struct ElementOutcome {
    /// Status, gdy element wykonał się w procesie; None dla dziecka
    /// zewnętrznego, na które czekamy na końcu potoku (waitpid).
    status: Option<i32>,
    child_pid: Option<u32>,
    next_input: PipeInput,
}

fn run_pipeline(shell: &mut Shell, pipeline: &Pipeline) -> i32 {
    if pipeline.background && pipeline_needs_fork(shell, pipeline) {
        let foreground = {
            let mut clone = pipeline.clone();
            clone.background = false;
            clone
        };
        let description = describe_pipeline(pipeline);
        let status = fork_background(shell, description, move |shell| {
            run_pipeline(shell, &foreground)
        });
        set_pipestatus(shell, &[status]);
        return status;
    }

    // Grupa procesów potoku: zagnieżdżone potoki (konstrukcja złożona
    // jako element) dołączają do grupy zewnętrznej; zadanie w tle
    // zawsze dostaje własną grupę.
    let saved_pgid = shell.pipeline_pgid;
    let saved_background = shell.pipeline_background;
    if shell.pipeline_depth == 0 || pipeline.background {
        shell.pipeline_pgid = 0;
    }
    shell.pipeline_background = pipeline.background;
    shell.pipeline_depth += 1;

    let total = pipeline.commands.len();
    let mut input = PipeInput::None;
    let mut children: Vec<(usize, u32)> = Vec::new();
    let mut statuses: Vec<Option<i32>> = vec![None; total];

    for (idx, node) in pipeline.commands.iter().enumerate() {
        let is_last = idx + 1 == total;
        let pipe_both = pipeline.pipe_both.get(idx).copied().unwrap_or(false);
        let outcome = run_element(shell, node, input, !is_last, pipe_both, total > 1);
        close_procsub_fds(shell);
        statuses[idx] = outcome.status;
        if let Some(pid) = outcome.child_pid {
            children.push((idx, pid));
        }
        input = outcome.next_input;
        if shell.flow != Flow::None && total == 1 {
            break;
        }
    }
    // Zamknij ewentualne wejście, którego nikt nie odebrał.
    if let PipeInput::Fd(fd) = input {
        sys_close(fd);
    }
    let pgid = shell.pipeline_pgid;
    shell.pipeline_depth -= 1;
    shell.pipeline_background = saved_background;
    if shell.pipeline_depth == 0 || pipeline.background {
        shell.pipeline_pgid = if shell.pipeline_depth == 0 {
            0
        } else {
            saved_pgid
        };
    }

    if pipeline.background {
        // Zewnętrzny potok w tle: wszystkie dzieci to jedno zadanie
        // we własnej grupie procesów; poll_jobs zbiera ich zakończenia.
        if !children.is_empty() {
            let pids: Vec<u32> = children.iter().map(|(_, pid)| *pid).collect();
            let leader = pids[0];
            let id = shell.add_job(pids, pgid, describe_pipeline(pipeline));
            if shell.interactive {
                println!("[{id}] {leader}");
            }
        }
        set_pipestatus(shell, &[0]);
        return 0;
    }

    // Pierwszy plan: terminal już oddany grupie przy spawnie
    // (spawn_external), tu czekamy z WUNTRACED na zatrzymanie.
    let pids: Vec<u32> = children.iter().map(|(_, pid)| *pid).collect();
    let mut stopped: Option<(i32, Vec<u32>)> = None;
    for (idx, pid) in &children {
        loop {
            match sys::waitpid_event(*pid, sys::WUNTRACED) {
                Some(WaitEvent::Exited(code)) => {
                    statuses[*idx] = Some(code);
                    break;
                }
                Some(WaitEvent::Stopped(sig)) => {
                    statuses[*idx] = Some(128 + sig);
                    match &mut stopped {
                        Some((_, remaining)) => remaining.push(*pid),
                        None => stopped = Some((sig, vec![*pid])),
                    }
                    break;
                }
                Some(WaitEvent::Continued) => continue,
                // Sygnał z trapem podczas potoku pierwszoplanowego:
                // bash czeka na koniec potoku, trap wykonuje się potem
                // (check_traps niżej).
                Some(WaitEvent::Interrupted(_)) => continue,
                None => {
                    statuses[*idx] = Some(127);
                    break;
                }
            }
        }
    }
    if shell.job_control && pgid > 0 {
        // Terminal wraca do powłoki.
        sys::tcsetpgrp(0, shell.shell_pgid);
    }
    check_traps(shell);
    if let Some((sig, remaining)) = stopped {
        // Ctrl-Z / SIGSTOP: zadanie wraca na listę jako Stopped,
        // powłoka odzyskuje terminal i prompt.
        let description = describe_pipeline(pipeline);
        let id = shell.add_stopped_job(pids, remaining, pgid, description.clone(), sig);
        println!("[{id}] Stopped (sygnał {sig}) {description}");
        let status = 128 + sig;
        set_pipestatus(
            shell,
            &statuses.iter().map(|s| s.unwrap_or(0)).collect::<Vec<_>>(),
        );
        shell.last_status = status;
        return status;
    }
    let mut status = if shell.pipefail {
        statuses
            .iter()
            .rev()
            .find_map(|s| match s {
                Some(code) if *code != 0 => Some(*code),
                _ => None,
            })
            .unwrap_or(0)
    } else {
        statuses.last().copied().flatten().unwrap_or(0)
    };
    if pipeline.negate {
        status = if status == 0 { 1 } else { 0 };
    }
    set_pipestatus(
        shell,
        &statuses.iter().map(|s| s.unwrap_or(0)).collect::<Vec<_>>(),
    );
    shell.last_status = status;
    status
}

/// `PIPESTATUS` — statusy elementów ostatniego potoku pierwszoplanowego
/// (też pojedynczej komendy), jak w bashu.
fn set_pipestatus(shell: &mut Shell, statuses: &[i32]) {
    shell.set_array(
        "PIPESTATUS",
        statuses.iter().map(|s| s.to_string()).collect(),
    );
}

/// Kod wyjścia dziecka: kod albo 128+sygnał.
pub fn exit_status_code(status: &std::process::ExitStatus) -> i32 {
    status.code().unwrap_or_else(|| signal_status(status))
}

#[cfg(unix)]
fn signal_status(status: &std::process::ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    status.signal().map(|sig| 128 + sig).unwrap_or(1)
}
#[cfg(not(unix))]
fn signal_status(_status: &std::process::ExitStatus) -> i32 {
    1
}

/// Czy potok w tle wymaga forka (element w procesie: builtin, funkcja,
/// konstrukcja złożona), czy wystarczą same procesy zewnętrzne.
fn pipeline_needs_fork(shell: &Shell, pipeline: &Pipeline) -> bool {
    pipeline.commands.iter().any(|node| match &node.kind {
        CommandKind::Simple(cmd) => match cmd.words.first().and_then(|w| w.as_literal()) {
            Some(name) => {
                builtins::is_builtin(&name)
                    || shell.functions.contains_key(&name)
                    || matches!(
                        name.as_str(),
                        "local"
                            | "declare"
                            | "typeset"
                            | "readonly"
                            | "command"
                            | "builtin"
                            | "exec"
                    )
            }
            None => true, // same przypisania/przekierowania
        },
        _ => true,
    })
}

/// fork(2): dziecko wykonuje `f` i kończy się jej statusem,
/// rodzic dostaje zadanie w tle i status 0.
fn fork_background<F>(shell: &mut Shell, description: String, f: F) -> i32
where
    F: FnOnce(&mut Shell) -> i32,
{
    flush_stdio();
    #[cfg(unix)]
    {
        let pid = unsafe { ffi::fork() };
        if pid == 0 {
            // Dziecko: własna grupa procesów, domyślne sygnały,
            // własny przepływ, bez job control terminala rodzica.
            shell.apply_child_signal_dispositions();
            sys::setpgid(0, 0);
            shell.job_control = false;
            shell.pipeline_pgid = 0;
            shell.pipeline_depth = 0;
            shell.pipeline_background = false;
            shell.should_exit = None;
            shell.flow = Flow::None;
            // Zadanie w tle to podpowłoka: trapy rodzica zresetowane,
            // ignorowane zostają. Handlerów nie zdejmujemy — dziecko
            // jest osobnym procesem, check_traps emuluje domyślne
            // zachowanie i kończy tylko dziecko.
            shell.begin_subshell();
            let status = f(shell);
            let status = shell.should_exit.unwrap_or(status);
            shell.last_status = status;
            // Trap EXIT ustawiony wewnątrz zadania wykonuje się;
            // odziedziczony (Inherited) nie.
            run_exit_trap(shell);
            let status = shell.should_exit.unwrap_or(status);
            flush_stdio();
            unsafe { ffi::_exit(status) }
        } else if pid > 0 {
            sys::setpgid(pid, pid);
            let id = shell.add_job(vec![pid as u32], pid, description);
            if shell.interactive {
                println!("[{id}] {pid}");
            }
            return 0;
        }
    }
    // Brak forka: wykonaj synchronicznie (uczciwy fallback).
    let _ = description;
    f(shell)
}

// ---------------------------------------------------------------------------
// Element potoku: prosta komenda albo konstrukcja złożona
// ---------------------------------------------------------------------------

fn run_element(
    shell: &mut Shell,
    node: &CommandNode,
    input: PipeInput,
    to_pipe: bool,
    pipe_both: bool,
    in_pipeline: bool,
) -> ElementOutcome {
    match &node.kind {
        CommandKind::Simple(cmd) => {
            let expanded = expand_simple(shell, cmd);
            if let Some(status) = check_expand_error(shell) {
                return ElementOutcome {
                    status: Some(status),
                    child_pid: None,
                    next_input: if to_pipe {
                        PipeInput::Bytes(Vec::new())
                    } else {
                        PipeInput::None
                    },
                };
            }
            run_simple_expanded(
                shell,
                expanded,
                input,
                to_pipe,
                pipe_both,
                in_pipeline,
                Lookup::Normal,
            )
        }
        _ => {
            // Konstrukcja złożona w procesie; w potoku na migawce stanu.
            let snapshot = if in_pipeline {
                let snapshot = shell.snapshot();
                shell.begin_subshell();
                Some(snapshot)
            } else {
                None
            };
            let (status, captured) =
                run_with_io(shell, input, &node.redirects, to_pipe, pipe_both, |shell| {
                    run_compound(shell, node)
                });
            if let Some(snapshot) = snapshot {
                let flow = shell.flow;
                shell.restore(snapshot);
                if !in_pipeline {
                    shell.flow = flow;
                }
            }
            ElementOutcome {
                status: Some(status),
                child_pid: None,
                next_input: if to_pipe {
                    PipeInput::Bytes(captured)
                } else {
                    PipeInput::None
                },
            }
        }
    }
}

/// Pojedyncza komenda poza potokiem (ciało funkcji).
fn run_command_node(shell: &mut Shell, node: &CommandNode) -> i32 {
    let outcome = run_element(shell, node, PipeInput::None, false, false, false);
    match (outcome.status, outcome.child_pid) {
        (Some(status), _) => status,
        (None, Some(pid)) => waitpid_block(pid),
        (None, None) => 0,
    }
}

fn check_expand_error(shell: &mut Shell) -> Option<i32> {
    let msg = shell.expand_error.take()?;
    eprintln!("zlom: {msg}");
    shell.last_status = 1;
    if !shell.interactive {
        // Jak bash w skrypcie: błąd ekspansji kończy powłokę.
        shell.should_exit = Some(1);
    }
    Some(1)
}

// ---------------------------------------------------------------------------
// Przekierowania i wejście/wyjście elementu (dup2 + przywracanie)
// ---------------------------------------------------------------------------

struct FdGuard {
    saved: Vec<(i32, i32)>, // (fd, zapisana kopia albo -1)
}

impl FdGuard {
    fn new() -> Self {
        FdGuard { saved: Vec::new() }
    }

    fn save(&mut self, fd: i32) {
        if !self.saved.iter().any(|(saved_fd, _)| *saved_fd == fd) {
            let copy = sys_dup(fd);
            self.saved.push((fd, copy));
        }
    }

    /// dup2(src, dst) z zapisem dst do przywrócenia.
    fn redirect(&mut self, src: i32, dst: i32) {
        self.save(dst);
        if src != dst {
            sys_dup2(src, dst);
        }
    }

    fn close_fd(&mut self, fd: i32) {
        self.save(fd);
        sys_close(fd);
    }
}

impl Drop for FdGuard {
    fn drop(&mut self) {
        flush_stdio();
        for (fd, copy) in self.saved.drain(..).rev() {
            if copy >= 0 {
                sys_dup2(copy, fd);
                sys_close(copy);
            } else {
                sys_close(fd);
            }
        }
    }
}

#[derive(Clone)]
struct ExpandedRedirect {
    fd: i32,
    /// `{nazwa}>...`: fd przydziela apply_redirect i zapisuje do zmiennej.
    fd_var: Option<String>,
    kind: RedirKind,
    target: Option<String>,
}

fn fd_is_open(fd: i32) -> bool {
    sys::fd_is_open(fd)
}

/// Najniższy wolny fd >= 10 (przydział `{nazwa}>plik` jak w bashu).
fn alloc_free_fd() -> i32 {
    let mut fd = 10;
    while fd_is_open(fd) {
        fd += 1;
    }
    fd
}

fn expand_redirects(shell: &mut Shell, redirects: &[Redirect]) -> Vec<ExpandedRedirect> {
    redirects
        .iter()
        .map(|redirect| {
            let target = match (&redirect.kind, &redirect.target) {
                (RedirKind::Heredoc { body, expand }, _) => {
                    if *expand {
                        match crate::lexer::lex_heredoc_body(body) {
                            Ok(word) => Some(expand_word_single(shell, &word)),
                            Err(_) => Some(body.clone()),
                        }
                    } else {
                        Some(body.clone())
                    }
                }
                (_, Some(word)) => Some(expand_word_single(shell, word)),
                (_, None) => None,
            };
            ExpandedRedirect {
                fd: redirect.fd,
                fd_var: redirect.fd_var.clone(),
                kind: redirect.kind.clone(),
                target,
            }
        })
        .collect()
}

/// Stosuje wejście potoku, przechwycenie wyjścia do potoku i przekierowania
/// (w tej kolejności, przekierowania wygrywają i widzą potok przy 2>&1).
/// Zwraca strażnika fd i wątek czytający przechwycone wyjście.
type IoResult = Result<(FdGuard, Option<std::thread::JoinHandle<Vec<u8>>>), String>;

fn apply_io(
    shell: &mut Shell,
    input: PipeInput,
    redirects: &[ExpandedRedirect],
    to_pipe: bool,
    pipe_both: bool,
) -> IoResult {
    flush_stdio();
    let mut guard = FdGuard::new();

    match input {
        PipeInput::None => {}
        PipeInput::Fd(fd) => {
            guard.redirect(fd, 0);
            sys_close(fd);
        }
        PipeInput::Bytes(bytes) => {
            if let Some((read_fd, write_fd)) = sys_pipe() {
                spawn_pipe_writer(write_fd, bytes);
                guard.redirect(read_fd, 0);
                sys_close(read_fd);
            }
        }
    }

    let mut reader = None;
    if to_pipe {
        if let Some((read_fd, write_fd)) = sys_pipe() {
            reader = Some(spawn_pipe_reader(read_fd, 64 * 1024 * 1024));
            guard.redirect(write_fd, 1);
            if pipe_both {
                guard.redirect(write_fd, 2);
            }
            sys_close(write_fd);
        }
    }

    for redirect in redirects {
        apply_redirect(shell, &mut guard, redirect)?;
    }
    Ok((guard, reader))
}

fn apply_redirect(
    shell: &mut Shell,
    guard: &mut FdGuard,
    redirect: &ExpandedRedirect,
) -> Result<(), String> {
    // {nazwa}>...: przydziel wolny fd >= 10 i zapisz numer do zmiennej.
    // {nazwa}>&- zamyka fd spod zmiennej (brak/zła wartość = błąd,
    // jak bash "ambiguous redirect").
    let fd = match &redirect.fd_var {
        Some(name) if matches!(redirect.kind, RedirKind::Dup(None)) => {
            match shell
                .get_var(name)
                .and_then(|value| value.trim().parse::<i32>().ok())
            {
                Some(fd) if fd >= 0 => fd,
                _ => return Err(format!("{name}: niejednoznaczne przekierowanie")),
            }
        }
        Some(name) => {
            let fd = alloc_free_fd();
            shell.set_var(name, &fd.to_string(), false);
            fd
        }
        None => redirect.fd,
    };
    match &redirect.kind {
        RedirKind::Dup(target) => match target {
            Some(src) => {
                if !fd_is_open(*src) {
                    return Err(format!("{src}: nieprawidłowy fd"));
                }
                guard.redirect(*src, fd);
            }
            None => guard.close_fd(fd),
        },
        RedirKind::DupWord => {
            // >&${COPROC[1]} / <&$fd: numer fd po ekspansji celu.
            let target = redirect.target.as_deref().unwrap_or("").trim();
            if target == "-" {
                guard.close_fd(fd);
            } else {
                match target.parse::<i32>() {
                    Ok(src) if src >= 0 && fd_is_open(src) => guard.redirect(src, fd),
                    _ => return Err(format!("{target}: nieprawidłowy fd")),
                }
            }
        }
        RedirKind::Herestring | RedirKind::Heredoc { .. } => {
            let mut text = redirect.target.clone().unwrap_or_default();
            if matches!(redirect.kind, RedirKind::Herestring) {
                text.push('\n');
            }
            if let Some((read_fd, write_fd)) = sys_pipe() {
                spawn_pipe_writer(write_fd, text.into_bytes());
                redirect_raw_onto(guard, read_fd, fd);
            }
        }
        RedirKind::WriteBoth | RedirKind::AppendBoth => {
            let target = redirect.target.as_deref().unwrap_or("");
            let file = open_redirect_file(matches!(redirect.kind, RedirKind::AppendBoth), target)?;
            let raw = file_raw_fd(&file);
            // Gdy 1 albo 2 były zamknięte, otwarty plik mógł wylądować
            // właśnie na nich; dup na >= 10 chroni przed zamknięciem
            // przy dropie pliku.
            let keep = if raw <= 2 { sys_dup(raw) } else { raw };
            std::mem::forget(file);
            if keep != raw {
                sys_close(raw);
            }
            guard.redirect(keep, 1);
            guard.redirect(keep, 2);
            sys_close(keep);
        }
        RedirKind::Read | RedirKind::Write | RedirKind::Append | RedirKind::ReadWrite => {
            let target = redirect.target.as_deref().unwrap_or("");
            let file = match redirect.kind {
                RedirKind::Read => {
                    std::fs::File::open(target).map_err(|e| format!("{target}: {e}"))?
                }
                RedirKind::ReadWrite => std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(target)
                    .map_err(|e| format!("{target}: {e}"))?,
                RedirKind::Append => open_redirect_file(true, target)?,
                _ => open_redirect_file(false, target)?,
            };
            let raw = file_raw_fd(&file);
            // Deskryptor przejmuje redirect_raw_onto (zamyka raw).
            std::mem::forget(file);
            redirect_raw_onto(guard, raw, fd);
        }
    }
    Ok(())
}

/// dup2(raw, fd) z zapisem fd do przywrócenia; przejmuje własność
/// raw i zawsze go zamyka. Gdy otwarty plik wylądował dokładnie na
/// docelowym fd (np. `exec 3<plik`, gdy 3 było wolne), najpierw
/// kopiujemy go na fd >= 10 i zamykamy raw, a dopiero potem dup2 —
/// inaczej zamknięcie pliku zabiłoby docelowy deskryptor, a strażnik
/// zapisałby kopię pliku jako "oryginał" do przywrócenia.
fn redirect_raw_onto(guard: &mut FdGuard, raw: i32, fd: i32) {
    if raw == fd {
        let keep = sys_dup(raw);
        sys_close(raw);
        guard.redirect(keep, fd);
        sys_close(keep);
    } else {
        guard.redirect(raw, fd);
        sys_close(raw);
    }
}

fn open_redirect_file(append: bool, target: &str) -> Result<std::fs::File, String> {
    let mut options = std::fs::OpenOptions::new();
    options.create(true).write(true);
    if append {
        options.append(true);
    } else {
        options.truncate(true);
    }
    options.open(target).map_err(|e| format!("{target}: {e}"))
}

#[cfg(unix)]
fn file_raw_fd(file: &std::fs::File) -> i32 {
    use std::os::unix::io::AsRawFd;
    file.as_raw_fd()
}
#[cfg(not(unix))]
fn file_raw_fd(_file: &std::fs::File) -> i32 {
    -1
}

/// Wykonuje `f` w procesie z zastosowanym IO elementu; zwraca status
/// i przechwycone wyjście (gdy element idzie do potoku).
fn run_with_io<F>(
    shell: &mut Shell,
    input: PipeInput,
    redirects: &[Redirect],
    to_pipe: bool,
    pipe_both: bool,
    f: F,
) -> (i32, Vec<u8>)
where
    F: FnOnce(&mut Shell) -> i32,
{
    let expanded = expand_redirects(shell, redirects);
    if let Some(status) = check_expand_error(shell) {
        return (status, Vec::new());
    }
    run_with_expanded_io(shell, input, &expanded, to_pipe, pipe_both, f)
}

fn run_with_expanded_io<F>(
    shell: &mut Shell,
    input: PipeInput,
    redirects: &[ExpandedRedirect],
    to_pipe: bool,
    pipe_both: bool,
    f: F,
) -> (i32, Vec<u8>)
where
    F: FnOnce(&mut Shell) -> i32,
{
    match apply_io(shell, input, redirects, to_pipe, pipe_both) {
        Ok((guard, reader)) => {
            let status = f(shell);
            flush_stdio();
            drop(guard);
            let captured = reader
                .map(|r| r.join().unwrap_or_default())
                .unwrap_or_default();
            (status, captured)
        }
        Err(msg) => {
            eprintln!("zlom: {msg}");
            (1, Vec::new())
        }
    }
}

// ---------------------------------------------------------------------------
// Przypisania
// ---------------------------------------------------------------------------

#[derive(Clone)]
enum ExpandedIndex {
    /// Indeks tablicy indeksowanej (wyrażenie arytmetyczne).
    Arith(i64),
    /// Klucz tablicy asocjacyjnej (tekst po ekspansji).
    Key(String),
}

#[derive(Clone)]
enum ExpandedAssignValue {
    Scalar(String),
    /// Elementy tablicy: (indeks/klucz, wartość) — None = kolejny.
    Array(Vec<(Option<ExpandedIndex>, String)>),
}

#[derive(Clone)]
struct ExpandedAssignment {
    name: String,
    index: Option<ExpandedIndex>,
    append: bool,
    value: ExpandedAssignValue,
}

fn expand_assignment(shell: &mut Shell, assignment: &Assignment) -> ExpandedAssignment {
    expand_assignment_ctx(shell, assignment, false)
}

/// `force_assoc` = `declare -A nazwa=...` w tej samej komendzie:
/// indeksy/klucze są tekstowe, nawet gdy mapa jeszcze nie istnieje.
fn expand_assignment_ctx(
    shell: &mut Shell,
    assignment: &Assignment,
    force_assoc: bool,
) -> ExpandedAssignment {
    let assoc_context = force_assoc || shell.is_assoc(&assignment.name);
    let expand_key = |shell: &mut Shell, text: &str| -> String {
        match crate::lexer::lex_fragment(text) {
            Ok(word) => expand_word_single(shell, &word),
            Err(_) => text.to_string(),
        }
    };
    let index = assignment.index.as_ref().map(|text| {
        if assoc_context {
            ExpandedIndex::Key(expand_key(shell, text))
        } else {
            ExpandedIndex::Arith(crate::arith::eval(shell, text).unwrap_or_else(|msg| {
                if shell.expand_error.is_none() {
                    shell.expand_error = Some(msg);
                }
                0
            }))
        }
    });
    let value = match &assignment.value {
        AssignValue::Scalar(word) => ExpandedAssignValue::Scalar(expand_word_single(shell, word)),
        AssignValue::Array(elems) => {
            let mut entries = Vec::new();
            for elem in elems {
                if let Some((index_text, value_word)) = split_array_element(elem) {
                    let idx = if assoc_context {
                        ExpandedIndex::Key(expand_key(shell, &index_text))
                    } else {
                        ExpandedIndex::Arith(crate::arith::eval(shell, &index_text).unwrap_or_else(
                            |msg| {
                                if shell.expand_error.is_none() {
                                    shell.expand_error = Some(msg);
                                }
                                0
                            },
                        ))
                    };
                    entries.push((Some(idx), expand_word_single(shell, &value_word)));
                } else {
                    // Element rozwija się jak argument: dzielenie i glob.
                    for value in expand_word(shell, elem) {
                        entries.push((None, value));
                    }
                }
            }
            ExpandedAssignValue::Array(entries)
        }
    };
    ExpandedAssignment {
        name: assignment.name.clone(),
        index,
        append: assignment.append,
        value,
    }
}

/// Element tablicy w formie `[indeks]=wartość` / `[klucz]=wartość`,
/// też z $zmienną/cytowaniem w indeksie: `([$k]=v ["a b"]=w)`.
fn split_array_element(word: &Word) -> Option<(String, Word)> {
    let first = word.parts.first()?;
    let text = match first {
        crate::lexer::Part::Lit {
            text,
            quoted: false,
        } => text,
        _ => return None,
    };
    let rest = text.strip_prefix('[')?;
    if let Some(close) = rest.find("]=") {
        let index = rest[..close].to_string();
        let value_rest = &rest[close + 2..];
        let mut parts = Vec::new();
        if !value_rest.is_empty() {
            parts.push(crate::lexer::Part::Lit {
                text: value_rest.to_string(),
                quoted: false,
            });
        }
        parts.extend(word.parts[1..].iter().cloned());
        return Some((index, Word { parts }));
    }
    // Indeks w kolejnych częściach słowa.
    let mut index = rest.to_string();
    for (idx, part) in word.parts.iter().enumerate().skip(1) {
        if let crate::lexer::Part::Lit {
            text,
            quoted: false,
        } = part
        {
            if let Some(close) = text.find("]=") {
                index.push_str(&text[..close]);
                let mut parts = Vec::new();
                let value_rest = &text[close + 2..];
                if !value_rest.is_empty() {
                    parts.push(crate::lexer::Part::Lit {
                        text: value_rest.to_string(),
                        quoted: false,
                    });
                }
                parts.extend(word.parts[idx + 1..].iter().cloned());
                return Some((index, Word { parts }));
            }
            index.push_str(text);
        } else {
            index.push_str(&match part {
                crate::lexer::Part::Lit { text, quoted: true } => format!("\"{text}\""),
                crate::lexer::Part::Var { name, .. } => format!("${name}"),
                crate::lexer::Part::Param { raw, .. } => format!("${{{raw}}}"),
                crate::lexer::Part::Special { kind, .. } => format!("${kind}"),
                _ => String::new(),
            });
        }
    }
    None
}

fn apply_assignment(shell: &mut Shell, assignment: &ExpandedAssignment) -> Result<(), String> {
    let resolved = shell.resolve_name(&assignment.name);
    if shell.readonly.contains(&assignment.name) || shell.readonly.contains(&resolved) {
        return Err(format!("{}: zmienna tylko do odczytu", assignment.name));
    }
    match &assignment.value {
        ExpandedAssignValue::Scalar(value) => {
            let value = if assignment.append {
                let current = match &assignment.index {
                    Some(ExpandedIndex::Key(key)) => shell
                        .assoc
                        .get(&resolved)
                        .and_then(|m| m.get(key).cloned())
                        .unwrap_or_default(),
                    Some(ExpandedIndex::Arith(idx)) => {
                        crate::arith::resolve_index(shell, &resolved, *idx)
                            .and_then(|i| {
                                shell.arrays.get(&resolved).and_then(|a| a.get(&i).cloned())
                            })
                            .unwrap_or_default()
                    }
                    None => shell.get_var(&assignment.name).unwrap_or("").to_string(),
                };
                format!("{current}{value}")
            } else {
                value.clone()
            };
            match &assignment.index {
                Some(ExpandedIndex::Key(key)) => {
                    shell.set_assoc_elem(&assignment.name, key, &value);
                }
                Some(ExpandedIndex::Arith(idx)) => {
                    if shell.is_assoc(&assignment.name) {
                        // Indeks liczbowy do mapy: klucz tekstowy liczby.
                        shell.set_assoc_elem(&assignment.name, &idx.to_string(), &value);
                    } else if let Some(resolved_idx) =
                        crate::arith::resolve_index(shell, &resolved, *idx)
                    {
                        shell.set_array_elem(&assignment.name, resolved_idx, &value);
                    } else {
                        return Err(format!("{}: indeks poza zakresem", assignment.name));
                    }
                }
                None => {
                    let export = shell.exported.contains(&assignment.name);
                    shell.set_var(&assignment.name, &value, export);
                }
            }
        }
        ExpandedAssignValue::Array(entries) => {
            let to_assoc = shell.is_assoc(&assignment.name)
                || entries
                    .iter()
                    .any(|(index, _)| matches!(index, Some(ExpandedIndex::Key(_))));
            if to_assoc {
                if !assignment.append {
                    // map=([k]=v ...): mapa od nowa.
                    shell.vars.remove(&resolved);
                    shell.arrays.remove(&resolved);
                    shell.assoc.insert(resolved.clone(), Default::default());
                } else if !shell.assoc.contains_key(&resolved) {
                    shell.assoc.insert(resolved.clone(), Default::default());
                }
                let mut next: i64 = shell
                    .assoc
                    .get(&resolved)
                    .map(|m| {
                        m.keys()
                            .filter_map(|k| k.parse::<i64>().ok())
                            .max()
                            .map(|max| max + 1)
                            .unwrap_or(0)
                    })
                    .unwrap_or(0);
                for (index, value) in entries {
                    let key = match index {
                        Some(ExpandedIndex::Key(key)) => key.clone(),
                        Some(ExpandedIndex::Arith(idx)) => idx.to_string(),
                        None => {
                            let key = next.to_string();
                            next += 1;
                            key
                        }
                    };
                    shell.set_assoc_elem(&resolved, &key, value);
                }
            } else if assignment.append {
                let mut next = shell
                    .arrays
                    .get(&resolved)
                    .and_then(|a| a.keys().max().copied())
                    .map(|max| max + 1)
                    .unwrap_or(0);
                for (index, value) in entries {
                    let idx = match index {
                        Some(ExpandedIndex::Arith(idx)) => {
                            crate::arith::resolve_index(shell, &resolved, *idx).unwrap_or(next)
                        }
                        _ => next,
                    };
                    shell.set_array_elem(&assignment.name, idx, value);
                    next = idx + 1;
                }
            } else {
                let mut array = crate::shell::Array::new();
                let mut next = 0usize;
                for (index, value) in entries {
                    let idx = match index {
                        Some(ExpandedIndex::Arith(idx)) if *idx >= 0 => *idx as usize,
                        _ => next,
                    };
                    array.insert(idx, value.clone());
                    next = idx + 1;
                }
                shell.vars.remove(&resolved);
                shell.assoc.remove(&resolved);
                shell.arrays.insert(resolved.clone(), array);
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Prosta komenda
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Lookup {
    Normal,
    /// `command`: bez funkcji i aliasów.
    NoFunction,
    /// `builtin`: tylko builtin.
    OnlyBuiltin,
}

struct ExpandedSimple {
    assignments: Vec<ExpandedAssignment>,
    words: Vec<String>,
    redirects: Vec<ExpandedRedirect>,
    /// Surowe słowa komendy (do local/export/declare z przypisaniami).
    raw_words: Vec<Word>,
}

fn expand_simple(shell: &mut Shell, cmd: &SimpleCommand) -> ExpandedSimple {
    shell.last_cmdsub_status = None;
    let assignments = cmd
        .assignments
        .iter()
        .map(|a| expand_assignment(shell, a))
        .collect();
    let mut words = Vec::new();
    for word in &cmd.words {
        words.extend(expand_word(shell, word));
    }
    let redirects = expand_redirects(shell, &cmd.redirects);
    ExpandedSimple {
        assignments,
        words,
        redirects,
        raw_words: cmd.words.clone(),
    }
}

fn run_simple_expanded(
    shell: &mut Shell,
    expanded: ExpandedSimple,
    input: PipeInput,
    to_pipe: bool,
    pipe_both: bool,
    in_pipeline: bool,
    lookup: Lookup,
) -> ElementOutcome {
    let empty_next = if to_pipe {
        PipeInput::Bytes(Vec::new())
    } else {
        PipeInput::None
    };

    // Strażnik bezpieczeństwa: prosta komenda po ekspansji.
    // ZLOM_UNSAFE=1 przed komendą wyłącza go dla tej jednej komendy.
    {
        let unsafe_here = expanded.assignments.iter().any(|a| {
            a.name == "ZLOM_UNSAFE"
                && matches!(&a.value, ExpandedAssignValue::Scalar(v) if v == "1")
        });
        if !unsafe_here && !shell.unsafe_mode {
            let redirect_targets: Vec<String> = expanded
                .redirects
                .iter()
                .filter(|r| {
                    matches!(
                        r.kind,
                        RedirKind::Write
                            | RedirKind::Append
                            | RedirKind::WriteBoth
                            | RedirKind::AppendBoth
                            | RedirKind::ReadWrite
                    )
                })
                .filter_map(|r| r.target.clone())
                .collect();
            let home = shell.get_var("HOME").map(|s| s.to_string());
            let cwd = std::env::current_dir()
                .map(|p| p.to_string_lossy().to_string())
                .ok();
            if let Some(danger) = guard::dangerous_pattern(
                &expanded.words,
                &redirect_targets,
                home.as_deref(),
                cwd.as_deref(),
            ) {
                if !check_guard(shell, &danger) {
                    return ElementOutcome {
                        status: Some(1),
                        child_pid: None,
                        next_input: empty_next,
                    };
                }
            }
        }
    }

    // Same przypisania/przekierowania bez komendy.
    if expanded.words.is_empty() {
        let mut status = shell.last_cmdsub_status.take().unwrap_or(0);
        for assignment in &expanded.assignments {
            if let Err(msg) = apply_assignment(shell, assignment) {
                eprintln!("zlom: {msg}");
                status = 1;
            }
        }
        if shell.xtrace {
            eprintln!(
                "+ {}",
                expanded
                    .assignments
                    .iter()
                    .map(|a| a.name.clone())
                    .collect::<Vec<_>>()
                    .join(" ")
            );
        }
        // Przekierowania bez komendy tworzą/sprawdzają pliki, jak w sh.
        let (redirect_status, _) =
            run_with_expanded_io(shell, input, &expanded.redirects, false, false, |_| 0);
        if redirect_status != 0 {
            status = redirect_status;
        }
        return ElementOutcome {
            status: Some(status),
            child_pid: None,
            next_input: empty_next,
        };
    }

    let name = expanded.words[0].clone();
    let args: Vec<String> = expanded.words[1..].to_vec();

    if shell.xtrace {
        eprintln!("+ {}", expanded.words.join(" "));
    }

    // Konstrukcje przechwytywane przez wykonawcę (potrzebują surowych słów
    // albo zmieniają sposób wyszukiwania komendy).
    match name.as_str() {
        "local" | "declare" | "typeset" | "export" | "readonly" => {
            let snapshot = if in_pipeline {
                let snapshot = shell.snapshot();
                shell.begin_subshell();
                Some(snapshot)
            } else {
                None
            };
            let raw_args: Vec<Word> = expanded.raw_words.iter().skip(1).cloned().collect();
            let (status, captured) = run_with_expanded_io(
                shell,
                input,
                &expanded.redirects,
                to_pipe,
                pipe_both,
                |shell| run_declare_like(shell, &name, &raw_args),
            );
            if let Some(snapshot) = snapshot {
                shell.restore(snapshot);
            }
            return ElementOutcome {
                status: Some(status),
                child_pid: None,
                next_input: if to_pipe {
                    PipeInput::Bytes(captured)
                } else {
                    PipeInput::None
                },
            };
        }
        "command" if lookup == Lookup::Normal => {
            if matches!(args.first().map(|s| s.as_str()), Some("-v") | Some("-V")) {
                let (status, captured) = run_with_expanded_io(
                    shell,
                    input,
                    &expanded.redirects,
                    to_pipe,
                    pipe_both,
                    |shell| {
                        let stdout = io::stdout();
                        let mut out = stdout.lock();
                        let stderr = io::stderr();
                        let mut err = stderr.lock();
                        builtins::run(shell, "type", &args[1..], &mut out, &mut err).unwrap_or(1)
                    },
                );
                return ElementOutcome {
                    status: Some(status),
                    child_pid: None,
                    next_input: if to_pipe {
                        PipeInput::Bytes(captured)
                    } else {
                        PipeInput::None
                    },
                };
            }
            let mut shifted = expanded;
            shifted.words.remove(0);
            if shifted.words.is_empty() {
                return ElementOutcome {
                    status: Some(0),
                    child_pid: None,
                    next_input: empty_next,
                };
            }
            return run_simple_expanded(
                shell,
                shifted,
                input,
                to_pipe,
                pipe_both,
                in_pipeline,
                Lookup::NoFunction,
            );
        }
        "builtin" if lookup == Lookup::Normal => {
            let mut shifted = expanded;
            shifted.words.remove(0);
            if shifted.words.is_empty() {
                eprintln!("zlom: builtin: brak komendy");
                return ElementOutcome {
                    status: Some(2),
                    child_pid: None,
                    next_input: empty_next,
                };
            }
            return run_simple_expanded(
                shell,
                shifted,
                input,
                to_pipe,
                pipe_both,
                in_pipeline,
                Lookup::OnlyBuiltin,
            );
        }
        "time" if lookup == Lookup::Normal => {
            let mut shifted = expanded;
            shifted.words.remove(0);
            if shifted.words.first().map(|s| s.as_str()) == Some("-p") {
                shifted.words.remove(0);
            }
            if shifted.words.is_empty() {
                return ElementOutcome {
                    status: Some(0),
                    child_pid: None,
                    next_input: empty_next,
                };
            }
            let started = std::time::Instant::now();
            let mut outcome = run_simple_expanded(
                shell,
                shifted,
                input,
                to_pipe,
                pipe_both,
                in_pipeline,
                Lookup::Normal,
            );
            if let Some(pid) = outcome.child_pid.take() {
                outcome.status = Some(waitpid_block(pid));
            }
            let elapsed = started.elapsed().as_secs_f64();
            eprintln!("\nreal\t{elapsed:.3}s");
            return outcome;
        }
        "exec" if lookup == Lookup::Normal => {
            let status = run_exec(shell, &expanded, &args);
            return ElementOutcome {
                status: Some(status),
                child_pid: None,
                next_input: empty_next,
            };
        }
        _ => {}
    }

    // Funkcja ma pierwszeństwo przed builtinem i plikiem (jak w bashu).
    if lookup == Lookup::Normal {
        if let Some(body) = shell.functions.get(&name).cloned() {
            let snapshot = if in_pipeline {
                let snapshot = shell.snapshot();
                shell.begin_subshell();
                Some(snapshot)
            } else {
                None
            };
            let saved = apply_temp_assignments(shell, &expanded.assignments);
            let (status, captured) = run_with_expanded_io(
                shell,
                input,
                &expanded.redirects,
                to_pipe,
                pipe_both,
                |shell| call_function(shell, &name, &body, &args),
            );
            restore_temp_assignments(shell, saved);
            if let Some(snapshot) = snapshot {
                let flow = shell.flow;
                shell.restore(snapshot);
                shell.flow = if in_pipeline { Flow::None } else { flow };
            }
            return ElementOutcome {
                status: Some(status),
                child_pid: None,
                next_input: if to_pipe {
                    PipeInput::Bytes(captured)
                } else {
                    PipeInput::None
                },
            };
        }
    }

    // Builtiny oraz dynamiczne komendy pluginów API 2.0.
    let is_plugin_command = !builtins::is_builtin(&name)
        && shell
            .get_var("HOME")
            .map(|home| crate::plugin_api::find_command(home, &name).is_some())
            .unwrap_or(false);
    if builtins::is_builtin(&name) || is_plugin_command {
        let snapshot = if in_pipeline {
            let snapshot = shell.snapshot();
            shell.begin_subshell();
            Some(snapshot)
        } else {
            None
        };
        let saved = apply_temp_assignments(shell, &expanded.assignments);
        let (status, captured) = run_with_expanded_io(
            shell,
            input,
            &expanded.redirects,
            to_pipe,
            pipe_both,
            |shell| {
                let stdout = io::stdout();
                let mut out = stdout.lock();
                let stderr = io::stderr();
                let mut err = stderr.lock();
                let status = builtins::run(shell, &name, &args, &mut out, &mut err).unwrap_or(127);
                let _ = out.flush();
                let _ = err.flush();
                status
            },
        );
        restore_temp_assignments(shell, saved);
        if let Some(snapshot) = snapshot {
            shell.restore(snapshot);
        }
        return ElementOutcome {
            status: Some(status),
            child_pid: None,
            next_input: if to_pipe {
                PipeInput::Bytes(captured)
            } else {
                PipeInput::None
            },
        };
    }

    // Dynamiczny alias: komenda nie jest funkcją/builtinem/plikiem,
    // ale jest aliasem zdefiniowanym wcześniej w tej samej linii /
    // konstrukcji (np. `{ alias a='echo x' && a; }`). Rozwijamy go
    // tu, z argumentami cytowanymi jak w ekspansji tekstowej.
    // Alias przesłaniający istniejącą komendę działa przez ekspansję
    // segmentową w run_source, nie tędy.
    if lookup == Lookup::Normal
        && !name.contains('/')
        && shell.alias_depth < 32
        && builtins::find_in_path(shell, &name).is_none()
    {
        if let Some(alias_value) = shell.aliases.get(&name).cloned() {
            let snapshot = if in_pipeline {
                let snapshot = shell.snapshot();
                shell.begin_subshell();
                Some(snapshot)
            } else {
                None
            };
            let saved = apply_temp_assignments(shell, &expanded.assignments);
            let mut text = alias_value;
            for arg in &args {
                text.push(' ');
                text.push_str(&crate::expand::quote_single(arg));
            }
            shell.alias_depth += 1;
            let (status, captured) = run_with_expanded_io(
                shell,
                input,
                &expanded.redirects,
                to_pipe,
                pipe_both,
                |shell| run_source(shell, &text),
            );
            shell.alias_depth -= 1;
            restore_temp_assignments(shell, saved);
            if let Some(snapshot) = snapshot {
                shell.restore(snapshot);
            }
            return ElementOutcome {
                status: Some(status),
                child_pid: None,
                next_input: if to_pipe {
                    PipeInput::Bytes(captured)
                } else {
                    PipeInput::None
                },
            };
        }
    }

    if lookup == Lookup::OnlyBuiltin {
        eprintln!("zlom: builtin: {name}: nie jest builtinem");
        return ElementOutcome {
            status: Some(1),
            child_pid: None,
            next_input: empty_next,
        };
    }

    // Komenda zewnętrzna: IO stosujemy w rodzicu, dziecko dziedziczy fd.
    spawn_external(shell, &expanded, &name, &args, input, to_pipe, pipe_both)
}

/// Przypisania przed builtinem/funkcją: działają tylko na czas komendy,
/// wyeksportowane na ten czas.
fn apply_temp_assignments(
    shell: &mut Shell,
    assignments: &[ExpandedAssignment],
) -> Vec<(String, crate::shell::SavedVar)> {
    let mut saved = Vec::new();
    for assignment in assignments {
        saved.push((assignment.name.clone(), shell.save_var(&assignment.name)));
        let _ = apply_assignment(shell, assignment);
        shell.exported.insert(assignment.name.clone());
    }
    saved
}

fn restore_temp_assignments(shell: &mut Shell, saved: Vec<(String, crate::shell::SavedVar)>) {
    for (name, value) in saved.into_iter().rev() {
        shell.restore_var(&name, value);
    }
}

/// Jak `apply_io`, ale przechwycone wyjście zwraca jako fd do następnego
/// elementu potoku (komenda zewnętrzna pisze prosto do potoku).
fn apply_io_external(
    shell: &mut Shell,
    input: PipeInput,
    redirects: &[ExpandedRedirect],
    to_pipe: bool,
    pipe_both: bool,
) -> Result<(FdGuard, Option<i32>), String> {
    flush_stdio();
    let mut guard = FdGuard::new();
    match input {
        PipeInput::None => {}
        PipeInput::Fd(fd) => {
            guard.redirect(fd, 0);
            sys_close(fd);
        }
        PipeInput::Bytes(bytes) => {
            if let Some((read_fd, write_fd)) = sys_pipe() {
                spawn_pipe_writer(write_fd, bytes);
                guard.redirect(read_fd, 0);
                sys_close(read_fd);
            }
        }
    }
    let mut next_read_fd = None;
    if to_pipe {
        if let Some((read_fd, write_fd)) = sys_pipe() {
            guard.redirect(write_fd, 1);
            if pipe_both {
                guard.redirect(write_fd, 2);
            }
            sys_close(write_fd);
            next_read_fd = Some(read_fd);
        }
    }
    for redirect in redirects {
        if let Err(msg) = apply_redirect(shell, &mut guard, redirect) {
            if let Some(fd) = next_read_fd {
                sys_close(fd);
            }
            return Err(msg);
        }
    }
    Ok((guard, next_read_fd))
}

fn spawn_external(
    shell: &mut Shell,
    expanded: &ExpandedSimple,
    name: &str,
    args: &[String],
    input: PipeInput,
    to_pipe: bool,
    pipe_both: bool,
) -> ElementOutcome {
    let empty_next = if to_pipe {
        PipeInput::Bytes(Vec::new())
    } else {
        PipeInput::None
    };
    let (guard, next_read_fd) =
        match apply_io_external(shell, input, &expanded.redirects, to_pipe, pipe_both) {
            Ok(pair) => pair,
            Err(msg) => {
                eprintln!("zlom: {msg}");
                return ElementOutcome {
                    status: Some(1),
                    child_pid: None,
                    next_input: empty_next,
                };
            }
        };
    // Konflikt języka: plik obcego języka (./skrypt.py, skrypt.py)
    // uruchamia się automatycznie przez X2rust --run, zamiast
    // kończyć błędem formatu/braku komendy. W tle nie auto-tłumaczymy
    // (kompilacja jest synchroniczna) — wtedy normalna ścieżka.
    if !shell.pipeline_background {
        let mut err = io::stderr();
        if let Some(status) =
            crate::translate_cmd::try_auto_run_command(shell, name, args, &mut err)
        {
            drop(guard);
            return ElementOutcome {
                status: Some(status),
                child_pid: None,
                next_input: match next_read_fd {
                    Some(fd) => PipeInput::Fd(fd),
                    None => empty_next,
                },
            };
        }
    }
    // Goła nazwa: rozwiązujemy sami tylko przez bezwzględne wpisy
    // efektywnego PATH. Command::new(name) oddałby wyszukiwanie
    // systemowi, a ten honoruje `.`/puste wpisy (cwd) — dokładnie
    // to, co which/find_in_path celowo pomijają.
    let effective_path = expanded
        .assignments
        .iter()
        .rev()
        .find(|a| a.name == "PATH" && a.index.is_none())
        .and_then(|a| match &a.value {
            ExpandedAssignValue::Scalar(value) => Some(value.as_str()),
            _ => None,
        })
        .unwrap_or_else(|| shell.get_var("PATH").unwrap_or(""));
    let resolved = if name.contains('/') {
        Some(std::path::PathBuf::from(name))
    } else {
        crate::secure_io::resolve_program(name, effective_path)
    };
    let program = match resolved {
        Some(program) => program,
        None => {
            drop(guard);
            if let Some(fd) = next_read_fd {
                sys_close(fd);
            }
            eprintln!(
                "{}",
                crate::i18n::tr_shell(shell, "command_not_found", &[name])
            );
            let mut known: Vec<&str> = crate::builtins::BUILTINS.iter().map(|(n, _)| *n).collect();
            known.extend([
                "git", "cargo", "rdza", "cola", "swapsrv", "zlom", "ls", "cp", "mv", "rm", "cat",
                "grep",
            ]);
            if let Some(fix) = crate::suggest::did_you_mean(name, &known) {
                eprintln!("zlom: czy chodziło o `{fix}`?");
            }
            if let Some(hint) = crate::translate_cmd::not_found_hint(shell, name) {
                eprintln!("{hint}");
            }
            return ElementOutcome {
                status: Some(127),
                child_pid: None,
                next_input: empty_next,
            };
        }
    };
    let mut command = Command::new(&program);
    command.args(args);
    command.env_clear();
    for (key, value) in shell.child_env() {
        command.env(key, value);
    }
    for assignment in &expanded.assignments {
        if let ExpandedAssignValue::Scalar(value) = &assignment.value {
            if assignment.index.is_none() {
                command.env(&assignment.name, value);
            }
        }
    }
    command.stdin(Stdio::inherit());
    command.stdout(Stdio::inherit());
    command.stderr(Stdio::inherit());
    // Job control: dziecko dostaje domyślne dyspozycje sygnałów
    // (ignorowane przeżywają exec) i własną grupę procesów —
    // pierwszoplanową tylko przy interaktywnym terminalu, w tle
    // zawsze. Bez tego Ctrl-C nie działałby na komendę, tylko
    // (gdyby powłoka nie ignorowała) na powłokę.
    let want_group = shell.job_control || shell.pipeline_background;
    let group = shell.pipeline_pgid;
    // Trapy powłoki nie przechodzą do dziecka: sygnały z trapem
    // wracają do domyślnych, ignorowane (`trap ''`) zostają ignorowane.
    let trapped: Vec<i32> = shell
        .traps
        .iter()
        .filter(|(sig, action)| **sig > 0 && !matches!(action, crate::shell::TrapAction::Ignore))
        .map(|(sig, _)| *sig)
        .collect();
    let ignored: Vec<i32> = shell
        .traps
        .iter()
        .filter(|(sig, action)| **sig > 0 && matches!(action, crate::shell::TrapAction::Ignore))
        .map(|(sig, _)| *sig)
        .collect();
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            command.pre_exec(move || {
                sys::reset_child_signals();
                for sig in &trapped {
                    sys::default_signal(*sig);
                }
                for sig in &ignored {
                    sys::ignore_signal(*sig);
                }
                if want_group {
                    // group=0: dziecko liderem własnej grupy.
                    sys::setpgid(0, group);
                }
                Ok(())
            });
        }
    }
    let result = command.spawn();
    drop(guard);
    match result {
        Ok(child) => {
            let pid = child.id();
            // Uchwyt Child: unix porzuca (czekamy waitpid-em
            // WUNTRACED, drop nie zabija ani nie czeka), Windows
            // trzyma w rejestrze sys (inaczej kod wyjścia ginie).
            sys::register_child(child);
            if want_group {
                if shell.pipeline_pgid == 0 {
                    shell.pipeline_pgid = pid as i32;
                }
                sys::setpgid(pid as i32, shell.pipeline_pgid);
                if shell.job_control && !shell.pipeline_background {
                    // Terminal do grupy pierwszoplanowej od razu,
                    // zanim dziecko spróbuje czytać z tty (SIGTTIN).
                    sys::tcsetpgrp(0, shell.pipeline_pgid);
                }
            }
            ElementOutcome {
                status: None,
                child_pid: Some(pid),
                next_input: match next_read_fd {
                    Some(fd) => PipeInput::Fd(fd),
                    None => empty_next,
                },
            }
        }
        Err(e) => {
            if let Some(fd) = next_read_fd {
                sys_close(fd);
            }
            let status = if e.kind() == io::ErrorKind::NotFound {
                eprintln!(
                    "{}",
                    crate::i18n::tr_shell(shell, "command_not_found", &[name])
                );
                // Rozpoznawanie literówek: najbliższa znana komenda.
                let mut known: Vec<&str> =
                    crate::builtins::BUILTINS.iter().map(|(n, _)| *n).collect();
                known.extend([
                    "git", "cargo", "rdza", "cola", "swapsrv", "zlom", "ls", "cp", "mv", "rm",
                    "cat", "grep",
                ]);
                if let Some(fix) = crate::suggest::did_you_mean(name, &known) {
                    eprintln!("zlom: czy chodziło o `{fix}`?");
                }
                if let Some(hint) = crate::translate_cmd::not_found_hint(shell, name) {
                    eprintln!("{hint}");
                }
                127
            } else if e.kind() == io::ErrorKind::PermissionDenied {
                eprintln!(
                    "{}",
                    crate::i18n::tr_shell(shell, "permission_denied", &[name])
                );
                126
            } else {
                eprintln!("zlom: {name}: {e}");
                126
            };
            ElementOutcome {
                status: Some(status),
                child_pid: None,
                next_input: empty_next,
            }
        }
    }
}

/// `exec [komenda]`: bez komendy przekierowania zostają na stałe,
/// z komendą zastępuje proces powłoki (execvp).
fn run_exec(shell: &mut Shell, expanded: &ExpandedSimple, args: &[String]) -> i32 {
    if args.is_empty() {
        // Trwałe przekierowania: strażnik celowo nie przywraca fd.
        let mut guard = FdGuard::new();
        for redirect in &expanded.redirects {
            if let Err(msg) = apply_redirect(shell, &mut guard, redirect) {
                eprintln!("zlom: {msg}");
                return 1;
            }
        }
        std::mem::forget(guard);
        return 0;
    }
    let (guard, _) =
        match apply_io_external(shell, PipeInput::None, &expanded.redirects, false, false) {
            Ok(pair) => pair,
            Err(msg) => {
                eprintln!("zlom: {msg}");
                return 1;
            }
        };
    for assignment in &expanded.assignments {
        let _ = apply_assignment(shell, assignment);
        shell.exported.insert(assignment.name.clone());
    }
    #[cfg(unix)]
    {
        use std::ffi::CString;
        let resolved = if args[0].contains('/') {
            Some(std::path::PathBuf::from(&args[0]))
        } else {
            crate::secure_io::resolve_program(&args[0], shell.get_var("PATH").unwrap_or(""))
        };
        let program = match resolved {
            Some(program) => program,
            None => {
                drop(guard);
                eprintln!("zlom: exec: {}: nie znaleziono komendy", args[0]);
                return 127;
            }
        };
        // Argument z bajtem NUL: jasny błąd zamiast execve("").
        let mut c_args: Vec<CString> = Vec::new();
        for arg in args {
            match CString::new(arg.as_str()) {
                Ok(value) => c_args.push(value),
                Err(_) => {
                    eprintln!("zlom: exec: argument zawiera bajt NUL");
                    drop(guard);
                    return 126;
                }
            }
        }
        let c_program = match CString::new(program.to_string_lossy().as_bytes()) {
            Ok(value) => value,
            Err(_) => {
                drop(guard);
                eprintln!("zlom: exec: ścieżka zawiera bajt NUL");
                return 126;
            }
        };
        let mut c_env: Vec<CString> = Vec::new();
        for (key, value) in shell.child_env() {
            if let Ok(entry) = CString::new(format!("{key}={value}")) {
                c_env.push(entry);
            }
        }
        let mut argv: Vec<*const std::os::raw::c_char> =
            c_args.iter().map(|a| a.as_ptr()).collect();
        argv.push(std::ptr::null());
        let mut envp: Vec<*const std::os::raw::c_char> = c_env.iter().map(|a| a.as_ptr()).collect();
        envp.push(std::ptr::null());
        flush_stdio();
        unsafe {
            ffi::execve(c_program.as_ptr(), argv.as_ptr(), envp.as_ptr());
        }
        let errno = ffi::errno();
        drop(guard);
        if errno == 2 {
            eprintln!("zlom: exec: {}: nie znaleziono komendy", args[0]);
            return 127;
        }
        eprintln!("zlom: exec: {}: błąd {errno}", args[0]);
        126
    }
    #[cfg(not(unix))]
    {
        drop(guard);
        eprintln!("zlom: exec: niedostępne na tej platformie");
        126
    }
}

// ---------------------------------------------------------------------------
// local / declare / typeset / export / readonly
// ---------------------------------------------------------------------------

enum DeclArg {
    Assign(ExpandedAssignment),
    Name(String),
}

/// Obsługuje `local`, `declare`, `typeset`, `export`, `readonly` z surowych
/// słów, żeby przypisania tablic (`local arr=(a b)`) nie zgubiły struktury.
fn run_declare_like(shell: &mut Shell, name: &str, raw_args: &[Word]) -> i32 {
    // Najpierw flagi i surowe pozycje, dopiero potem ekspansja:
    // `declare -A map=([k]=v)` musi wiedzieć o -A przed ekspansją
    // kluczy, a `declare -n ref=cel` nie ustawia zmiennej ref.
    let mut flags = String::new();
    let mut plus_flags = String::new();
    let mut print_mode = false;
    let mut function_mode = false;
    let mut global_mode = false;
    enum RawDecl {
        Assign(Assignment),
        NameWord(Word),
    }
    let mut raw_items: Vec<RawDecl> = Vec::new();

    for word in raw_args {
        if let Some(assignment) = split_assignment(word) {
            raw_items.push(RawDecl::Assign(assignment));
            continue;
        }
        if let Some(literal) = word.as_unquoted_literal() {
            if literal.len() > 1
                && (literal.starts_with('-') || literal.starts_with('+'))
                && literal[1..].chars().all(|c| c.is_ascii_alphabetic())
            {
                let plus = literal.starts_with('+');
                for flag in literal[1..].chars() {
                    match flag {
                        'p' if !plus => print_mode = true,
                        'f' if !plus => function_mode = true,
                        'g' if !plus => global_mode = true,
                        'a' | 'A' | 'i' | 'n' | 'r' | 'x' => {
                            if plus {
                                plus_flags.push(flag);
                            } else {
                                flags.push(flag);
                            }
                        }
                        _ => {
                            eprintln!("zlom: {name}: nieznana opcja -{flag}");
                            return 1;
                        }
                    }
                }
                continue;
            }
        }
        raw_items.push(RawDecl::NameWord(word.clone()));
    }

    let force_assoc = flags.contains('A');
    let mut items: Vec<DeclArg> = Vec::new();
    for item in raw_items {
        match item {
            RawDecl::Assign(assignment) => {
                items.push(DeclArg::Assign(expand_assignment_ctx(
                    shell,
                    &assignment,
                    force_assoc,
                )));
            }
            RawDecl::NameWord(word) => {
                for value in expand_word(shell, &word) {
                    items.push(DeclArg::Name(value));
                }
            }
        }
    }
    if let Some(status) = check_expand_error(shell) {
        return status;
    }

    if print_mode || (name == "declare" && items.is_empty()) {
        return print_declarations(shell, &items, function_mode, &flags);
    }
    if function_mode {
        // declare -f [nazwa...] — wypisz funkcje.
        let mut status = 0;
        let names: Vec<String> = items
            .iter()
            .filter_map(|item| match item {
                DeclArg::Name(n) => Some(n.clone()),
                _ => None,
            })
            .collect();
        if names.is_empty() {
            for fname in shell.functions.keys() {
                println!("{fname}() {{ ...; }}");
            }
        } else {
            for fname in names {
                if shell.functions.contains_key(&fname) {
                    println!("{fname}() {{ ...; }}");
                } else {
                    eprintln!("zlom: declare: {fname}: brak funkcji");
                    status = 1;
                }
            }
        }
        return status;
    }
    // declare -A / declare -n bez nazw: lista takich zmiennych.
    if name == "declare" && items.is_empty() && (flags.contains('A') || flags.contains('n')) {
        return print_declarations(shell, &items, false, &flags);
    }

    let in_function = shell.in_function();
    let make_local = match name {
        "local" => {
            if !in_function && !global_mode {
                eprintln!("zlom: local: można używać tylko w funkcji");
                return 1;
            }
            !global_mode
        }
        "declare" | "typeset" => in_function && !global_mode,
        _ => false,
    };

    let mut status = 0;
    for item in items {
        match item {
            DeclArg::Assign(mut assignment) => {
                if make_local {
                    register_local(shell, &assignment.name);
                }
                if plus_flags.contains('n') {
                    shell.namerefs.remove(&assignment.name);
                }
                if flags.contains('n') {
                    // declare -n ref=cel: ref staje się namerefem,
                    // wartość przypisania to nazwa celu (albo cel[indeks]).
                    let target = match &assignment.value {
                        ExpandedAssignValue::Scalar(value) => value.clone(),
                        _ => {
                            eprintln!(
                                "zlom: {name}: {}: nameref wymaga nazwy celu",
                                assignment.name
                            );
                            status = 1;
                            continue;
                        }
                    };
                    let (target_name, _) = crate::shell::parse_nameref_target(&target);
                    if assignment.index.is_some() || !crate::lexer::is_valid_name(&target_name) {
                        eprintln!("zlom: {name}: {target}: nieprawidłowy cel namerefa");
                        status = 1;
                        continue;
                    }
                    if target_name == assignment.name {
                        eprintln!(
                            "zlom: {name}: {}: nameref do samego siebie",
                            assignment.name
                        );
                        status = 1;
                        continue;
                    }
                    shell.vars.remove(&assignment.name);
                    shell.arrays.remove(&assignment.name);
                    shell.assoc.remove(&assignment.name);
                    shell.namerefs.insert(assignment.name.clone(), target);
                    continue;
                }
                if flags.contains('A') && !shell.assoc.contains_key(&assignment.name) {
                    // declare -A map=...: mapa istnieje przed przypisaniem
                    // (skalar trafi pod klucz "0", lista zastąpi mapę).
                    if shell
                        .arrays
                        .get(&assignment.name)
                        .map(|a| !a.is_empty())
                        .unwrap_or(false)
                    {
                        eprintln!(
                            "zlom: {name}: {}: nie można zamienić tablicy indeksowanej na asocjacyjną",
                            assignment.name
                        );
                        status = 1;
                        continue;
                    }
                    shell.vars.remove(&assignment.name);
                    shell.arrays.remove(&assignment.name);
                    shell.namerefs.remove(&assignment.name);
                    shell
                        .assoc
                        .insert(assignment.name.clone(), Default::default());
                }
                if flags.contains('a') && shell.assoc.contains_key(&assignment.name) {
                    eprintln!(
                        "zlom: {name}: {}: nie można zamienić tablicy asocjacyjnej na indeksowaną",
                        assignment.name
                    );
                    status = 1;
                    continue;
                }
                if flags.contains('i') {
                    if let ExpandedAssignValue::Scalar(value) = &assignment.value {
                        match crate::arith::eval(shell, value) {
                            Ok(number) => {
                                assignment.value = ExpandedAssignValue::Scalar(number.to_string());
                            }
                            Err(msg) => {
                                eprintln!("zlom: {name}: {msg}");
                                status = 1;
                                continue;
                            }
                        }
                    }
                }
                if flags.contains('a') && !flags.contains('A') {
                    if let ExpandedAssignValue::Scalar(value) = &assignment.value {
                        assignment.value = ExpandedAssignValue::Array(vec![(None, value.clone())]);
                    }
                }
                match apply_assignment(shell, &assignment) {
                    Ok(()) => {
                        if name == "export" || flags.contains('x') {
                            shell.exported.insert(assignment.name.clone());
                        }
                        if plus_flags.contains('x') {
                            shell.exported.remove(&assignment.name);
                        }
                        if name == "readonly" || flags.contains('r') {
                            shell.readonly.insert(assignment.name.clone());
                        }
                        if plus_flags.contains('r') {
                            shell.readonly.remove(&assignment.name);
                        }
                    }
                    Err(msg) => {
                        eprintln!("zlom: {msg}");
                        status = 1;
                    }
                }
            }
            DeclArg::Name(var_name) => {
                if !crate::lexer::is_valid_name(&var_name) {
                    eprintln!("zlom: {name}: {var_name}: nieprawidłowa nazwa");
                    status = 1;
                    continue;
                }
                let already_local = make_local
                    && shell
                        .frames
                        .iter()
                        .rev()
                        .find(|f| f.is_function)
                        .map(|f| f.locals.contains_key(&var_name))
                        .unwrap_or(false);
                if make_local {
                    register_local(shell, &var_name);
                }
                if plus_flags.contains('n') {
                    // declare +n ref: zdejmij atrybut namerefa.
                    shell.namerefs.remove(&var_name);
                    continue;
                }
                if plus_flags.contains('x') {
                    shell.exported.remove(&var_name);
                }
                if plus_flags.contains('r') {
                    shell.readonly.remove(&var_name);
                }
                if flags.contains('n') {
                    // declare -n ref: pokaż istniejący nameref, inaczej
                    // utwórz nameref bez celu (jak bash). local -n ref
                    // tworzy świeży lokalny nameref bez celu.
                    if make_local && !already_local {
                        shell.vars.remove(&var_name);
                        shell.arrays.remove(&var_name);
                        shell.assoc.remove(&var_name);
                        shell.namerefs.insert(var_name.clone(), String::new());
                        continue;
                    }
                    match shell.namerefs.get(&var_name).cloned() {
                        Some(target) if !target.is_empty() => {
                            println!(
                                "declare -n {var_name}={}",
                                crate::expand::quote_single(&target)
                            );
                        }
                        Some(_) => println!("declare -n {var_name}"),
                        None => {
                            shell.vars.remove(&var_name);
                            shell.arrays.remove(&var_name);
                            shell.assoc.remove(&var_name);
                            shell.namerefs.insert(var_name.clone(), String::new());
                        }
                    }
                    continue;
                }
                if flags.contains('A') {
                    if make_local && !already_local {
                        // local -A map: pusta lokalna mapa.
                        shell.vars.remove(&var_name);
                        shell.arrays.remove(&var_name);
                        shell.namerefs.remove(&var_name);
                        shell.assoc.insert(var_name.clone(), Default::default());
                        continue;
                    }
                    if !shell.assoc.contains_key(&var_name) {
                        if shell
                            .arrays
                            .get(&var_name)
                            .map(|a| !a.is_empty())
                            .unwrap_or(false)
                        {
                            eprintln!(
                                "zlom: {name}: {var_name}: nie można zamienić tablicy indeksowanej na asocjacyjną"
                            );
                            status = 1;
                            continue;
                        }
                        // Skalar przechodzi pod klucz "0".
                        let mut map = crate::shell::Assoc::new();
                        if let Some(value) = shell.vars.remove(&var_name) {
                            map.insert("0".to_string(), value);
                        }
                        shell.arrays.remove(&var_name);
                        shell.namerefs.remove(&var_name);
                        shell.assoc.insert(var_name.clone(), map);
                    }
                    continue;
                }
                if flags.contains('a') && shell.assoc.contains_key(&var_name) {
                    eprintln!(
                        "zlom: {name}: {var_name}: nie można zamienić tablicy asocjacyjnej na indeksowaną"
                    );
                    status = 1;
                    continue;
                }
                if make_local {
                    if !already_local {
                        // `local x` bez wartości: x jest lokalnie nieustawione.
                        shell.vars.remove(&var_name);
                        shell.arrays.remove(&var_name);
                        shell.assoc.remove(&var_name);
                        shell.namerefs.remove(&var_name);
                        if flags.contains('a') {
                            shell.arrays.insert(var_name.clone(), Default::default());
                        }
                    }
                } else if name == "export" || flags.contains('x') {
                    if !shell.is_set(&var_name) {
                        shell.set_var(&var_name, "", true);
                    } else {
                        shell.exported.insert(var_name.clone());
                    }
                } else if flags.contains('a') && !shell.is_set(&var_name) {
                    shell.arrays.insert(var_name.clone(), Default::default());
                }
                if name == "readonly" || flags.contains('r') {
                    if !shell.is_set(&var_name) {
                        shell.set_var(&var_name, "", false);
                    }
                    shell.readonly.insert(var_name.clone());
                }
            }
        }
    }
    status
}

/// Zapisuje bieżącą wartość zmiennej w ramce funkcji (raz), żeby
/// przywrócić ją po wyjściu z funkcji — zakres dynamiczny jak w bashu.
/// SavedVar obejmuje też assoc i nameref, więc `local -A`/`local -n`
/// przywracają poprzedni stan po wyjściu z funkcji.
fn register_local(shell: &mut Shell, name: &str) {
    let saved = shell.save_var(name);
    if let Some(frame) = shell.frames.iter_mut().rev().find(|f| f.is_function) {
        frame.locals.entry(name.to_string()).or_insert(saved);
    }
}

fn print_declarations(shell: &Shell, items: &[DeclArg], function_mode: bool, flags: &str) -> i32 {
    if function_mode {
        for fname in shell.functions.keys() {
            println!("declare -f {fname}");
        }
        return 0;
    }
    let names: Vec<String> = items
        .iter()
        .filter_map(|item| match item {
            DeclArg::Name(n) => Some(n.clone()),
            _ => None,
        })
        .collect();
    let mut status = 0;
    let print_one = |shell: &Shell, name: &str| -> bool {
        if let Some(target) = shell.namerefs.get(name) {
            if target.is_empty() {
                println!("declare -n {name}");
            } else {
                println!("declare -n {name}={}", crate::expand::quote_single(target));
            }
            true
        } else if let Some(map) = shell.assoc.get(name) {
            let elems: Vec<String> = map
                .iter()
                .map(|(key, value)| format!("[{key}]={}", crate::expand::quote_single(value)))
                .collect();
            println!("declare -A {name}=({})", elems.join(" "));
            true
        } else if let Some(array) = shell.arrays.get(name) {
            let elems: Vec<String> = array
                .iter()
                .map(|(idx, value)| format!("[{idx}]={}", crate::expand::quote_single(value)))
                .collect();
            println!("declare -a {name}=({})", elems.join(" "));
            true
        } else if let Some(value) = shell.vars.get(name) {
            let attrs = if shell.exported.contains(name) {
                "-x"
            } else {
                "--"
            };
            println!(
                "declare {attrs} {name}={}",
                crate::expand::quote_single(value)
            );
            true
        } else {
            false
        }
    };
    if names.is_empty() {
        let mut all: Vec<&String> = if flags.contains('A') {
            shell.assoc.keys().collect()
        } else if flags.contains('n') {
            shell.namerefs.keys().collect()
        } else {
            shell
                .vars
                .keys()
                .chain(shell.arrays.keys())
                .chain(shell.assoc.keys())
                .chain(shell.namerefs.keys())
                .collect()
        };
        all.sort();
        all.dedup();
        for name in all {
            print_one(shell, name);
        }
    } else {
        for name in &names {
            if !print_one(shell, name) {
                eprintln!("zlom: declare: {name}: nie znaleziono");
                status = 1;
            }
        }
    }
    status
}

// ---------------------------------------------------------------------------
// Funkcje i konstrukcje złożone
// ---------------------------------------------------------------------------

fn call_function(
    shell: &mut Shell,
    name: &str,
    body: &std::rc::Rc<CommandNode>,
    args: &[String],
) -> i32 {
    if shell.function_depth() >= 512 {
        eprintln!("zlom: {name}: za głęboka rekurencja funkcji");
        return 1;
    }
    if shell.xtrace {
        eprintln!("+ {name} {}", args.join(" "));
    }
    shell.frames.push(Frame {
        positional: args.to_vec(),
        locals: Default::default(),
        is_function: true,
        name: name.to_string(),
    });
    // break/continue w funkcji dotyczą tylko pętli wewnątrz funkcji.
    let saved_loop_depth = shell.loop_depth;
    shell.loop_depth = 0;
    let mut status = run_command_node(shell, body);
    shell.loop_depth = saved_loop_depth;
    let frame = shell.frames.pop().unwrap();
    for (var_name, saved) in frame.locals {
        shell.restore_var(&var_name, saved);
    }
    match shell.flow {
        Flow::Return(code) => {
            status = code;
            shell.flow = Flow::None;
        }
        Flow::Break(_) | Flow::Continue(_) => {
            shell.flow = Flow::None;
        }
        Flow::None => {}
    }
    shell.last_status = status;
    status
}

/// Wykonuje konstrukcję złożoną (IO elementu już zastosowane przez
/// wywołującego). Prosta komenda tu nie trafia poza ciałem funkcji.
fn run_compound(shell: &mut Shell, node: &CommandNode) -> i32 {
    match &node.kind {
        CommandKind::Simple(_) => run_command_node(shell, node),
        CommandKind::FunctionDef { name, body } => {
            shell
                .functions
                .insert(name.clone(), std::rc::Rc::new((**body).clone()));
            shell.last_status = 0;
            0
        }
        CommandKind::Group { list, subshell } => {
            if *subshell {
                let snapshot = shell.snapshot();
                shell.begin_subshell();
                let status = run_list(shell, list);
                // `exit`/sygnał kończy tylko podpowłokę, nie rodzica.
                let status = shell.should_exit.unwrap_or(status);
                shell.restore(snapshot);
                shell.last_status = status;
                status
            } else {
                run_list(shell, list)
            }
        }
        CommandKind::If {
            cond,
            then,
            elifs,
            else_,
        } => {
            if run_condition(shell, cond) == 0 {
                return run_list(shell, then);
            }
            for (elif_cond, elif_body) in elifs {
                if shell.flow != Flow::None || shell.should_exit.is_some() {
                    return shell.last_status;
                }
                if run_condition(shell, elif_cond) == 0 {
                    return run_list(shell, elif_body);
                }
            }
            match else_ {
                Some(body) => run_list(shell, body),
                None => {
                    shell.last_status = 0;
                    0
                }
            }
        }
        CommandKind::For { name, words, body } => {
            let values = match words {
                Some(words) => {
                    let mut values = Vec::new();
                    for word in words {
                        values.extend(expand_word(shell, word));
                    }
                    values
                }
                None => shell.positional().to_vec(),
            };
            if let Some(status) = check_expand_error(shell) {
                return status;
            }
            run_for_values(shell, name, values, body)
        }
        CommandKind::Select { name, words, body } => {
            let values = match words {
                Some(words) => {
                    let mut values = Vec::new();
                    for word in words {
                        values.extend(expand_word(shell, word));
                    }
                    values
                }
                None => shell.positional().to_vec(),
            };
            if let Some(status) = check_expand_error(shell) {
                return status;
            }
            run_select(shell, name, values, body)
        }
        CommandKind::ArithFor {
            init,
            cond,
            step,
            body,
        } => {
            if !init.trim().is_empty() {
                if let Err(msg) = crate::arith::eval(shell, init) {
                    eprintln!("zlom: {msg}");
                    shell.last_status = 1;
                    return 1;
                }
            }
            let mut status = 0;
            shell.loop_depth += 1;
            loop {
                if shell.should_exit.is_some() {
                    break;
                }
                if !cond.trim().is_empty() {
                    match crate::arith::eval(shell, cond) {
                        Ok(0) => break,
                        Ok(_) => {}
                        Err(msg) => {
                            eprintln!("zlom: {msg}");
                            status = 1;
                            break;
                        }
                    }
                }
                status = run_list(shell, body);
                match shell.flow {
                    Flow::Break(levels) => {
                        shell.flow = if levels > 1 {
                            Flow::Break(levels - 1)
                        } else {
                            Flow::None
                        };
                        break;
                    }
                    Flow::Continue(levels) => {
                        if levels > 1 {
                            shell.flow = Flow::Continue(levels - 1);
                            break;
                        }
                        shell.flow = Flow::None;
                    }
                    Flow::Return(_) => break,
                    Flow::None => {}
                }
                if !step.trim().is_empty() {
                    if let Err(msg) = crate::arith::eval(shell, step) {
                        eprintln!("zlom: {msg}");
                        status = 1;
                        break;
                    }
                }
            }
            shell.loop_depth -= 1;
            shell.last_status = status;
            status
        }
        CommandKind::While { cond, body, until } => {
            let mut status = 0;
            shell.loop_depth += 1;
            loop {
                if shell.should_exit.is_some() {
                    break;
                }
                let cond_status = run_condition(shell, cond);
                if shell.flow != Flow::None {
                    break;
                }
                let enter = if *until {
                    cond_status != 0
                } else {
                    cond_status == 0
                };
                if !enter {
                    break;
                }
                status = run_list(shell, body);
                match shell.flow {
                    Flow::Break(levels) => {
                        shell.flow = if levels > 1 {
                            Flow::Break(levels - 1)
                        } else {
                            Flow::None
                        };
                        break;
                    }
                    Flow::Continue(levels) => {
                        if levels > 1 {
                            shell.flow = Flow::Continue(levels - 1);
                            break;
                        }
                        shell.flow = Flow::None;
                    }
                    Flow::Return(_) => break,
                    Flow::None => {}
                }
            }
            shell.loop_depth -= 1;
            shell.last_status = status;
            status
        }
        CommandKind::Case { word, arms } => {
            let value = expand_word_single(shell, word);
            if let Some(status) = check_expand_error(shell) {
                return status;
            }
            let mut status = 0;
            let mut fall_through = false;
            for arm in arms {
                if shell.flow != Flow::None || shell.should_exit.is_some() {
                    break;
                }
                let matched = fall_through
                    || arm.patterns.iter().any(|pattern| {
                        let expanded = expand_pattern(shell, pattern);
                        pattern_match(&expanded, &value)
                    });
                if !matched {
                    continue;
                }
                fall_through = false;
                if !arm.body.items.is_empty() {
                    status = run_list(shell, &arm.body);
                }
                match arm.term {
                    CaseTerm::Break => break,
                    CaseTerm::FallThrough => fall_through = true,
                    CaseTerm::Resume => {}
                }
            }
            shell.last_status = status;
            status
        }
        CommandKind::ArithCmd { expr } => match crate::arith::eval(shell, expr) {
            Ok(value) => {
                let status = if value != 0 { 0 } else { 1 };
                shell.last_status = status;
                status
            }
            Err(msg) => {
                eprintln!("zlom: {msg}");
                shell.last_status = 1;
                1
            }
        },
        CommandKind::Cond { parts } => {
            let status = eval_cond(shell, parts);
            shell.last_status = status;
            status
        }
        CommandKind::Coproc { name, body } => run_coproc(shell, name, body),
    }
}

/// `coproc [NAZWA] komenda` / `coproc [NAZWA] { ...; }`: proces
/// potomny z potokami na stdin/stdout. Ustawia tablicę NAZWA
/// ([0]=fd do czytania, [1]=fd do pisania) i NAZWA_PID, więc działa
/// `echo hi >&${COPROC[1]}` i `read x <&${COPROC[0]}` (też
/// `read -u ${COPROC[0]} x`). Coproc jest też zadaniem (jobs/wait/kill
/// %id). Zakres: jeden coproc o danej nazwie (nowy zamyka fd starego),
/// fd zamykają się przy redefinicji i po podpowłoce, która go
/// utworzyła; `exec {fd}>&-` nie jest obsługiwane — kończ coproca
/// przez zamknięcie wejścia (EOF) albo `kill $COPROC_PID`.
fn run_coproc(shell: &mut Shell, name: &str, body: &CommandNode) -> i32 {
    flush_stdio();
    let (child_read, parent_write) = match sys_pipe() {
        Some(pair) => pair,
        None => {
            eprintln!("zlom: coproc: nie udało się utworzyć potoku");
            shell.last_status = 1;
            return 1;
        }
    };
    let (parent_read, child_write) = match sys_pipe() {
        Some(pair) => pair,
        None => {
            sys_close(child_read);
            sys_close(parent_write);
            eprintln!("zlom: coproc: nie udało się utworzyć potoku");
            shell.last_status = 1;
            return 1;
        }
    };
    #[cfg(unix)]
    {
        let pid = unsafe { ffi::fork() };
        if pid == 0 {
            shell.apply_child_signal_dispositions();
            shell.begin_subshell();
            let bashpid = sys::getpid().to_string();
            shell.set_var("BASHPID", &bashpid, false);
            shell.job_control = false;
            shell.pipeline_pgid = 0;
            shell.pipeline_depth = 0;
            shell.pipeline_background = false;
            shell.should_exit = None;
            shell.flow = Flow::None;
            // Zamknij fd innych coproców i podstawień procesów, żeby
            // nie trzymały potoków otwartych (EOF).
            for (_, (_, read_fd, write_fd)) in std::mem::take(&mut shell.coprocs) {
                sys_close(read_fd);
                sys_close(write_fd);
            }
            for fd in std::mem::take(&mut shell.procsub_fds) {
                sys_close(fd);
            }
            sys_dup2(child_read, 0);
            sys_dup2(child_write, 1);
            sys_close(child_read);
            sys_close(child_write);
            sys_close(parent_read);
            sys_close(parent_write);
            let status = run_command_node(shell, body);
            let status = shell.should_exit.unwrap_or(status);
            shell.last_status = status;
            run_exit_trap(shell);
            let status = shell.should_exit.unwrap_or(status);
            flush_stdio();
            unsafe { ffi::_exit(status) }
        } else if pid > 0 {
            sys_close(child_read);
            sys_close(child_write);
            if let Some((_, old_read, old_write)) = shell.coprocs.remove(name) {
                sys_close(old_read);
                sys_close(old_write);
            }
            shell
                .coprocs
                .insert(name.to_string(), (pid as u32, parent_read, parent_write));
            shell.set_array(
                name,
                vec![parent_read.to_string(), parent_write.to_string()],
            );
            shell.set_var(&format!("{name}_PID"), &pid.to_string(), false);
            shell.add_job(
                vec![pid as u32],
                sys::getpgrp(),
                format!("coproc {name} {}", body.describe()),
            );
            shell.last_status = 0;
            return 0;
        }
    }
    sys_close(child_read);
    sys_close(parent_write);
    sys_close(parent_read);
    sys_close(child_write);
    eprintln!("zlom: coproc: fork niedostępny");
    shell.last_status = 1;
    1
}

fn run_condition(shell: &mut Shell, cond: &CommandList) -> i32 {
    shell.condition_depth += 1;
    let status = run_list(shell, cond);
    shell.condition_depth -= 1;
    status
}

fn run_for_values(shell: &mut Shell, name: &str, values: Vec<String>, body: &CommandList) -> i32 {
    let mut status = 0;
    shell.loop_depth += 1;
    for value in values {
        if shell.should_exit.is_some() {
            break;
        }
        if shell.readonly.contains(name) {
            eprintln!("zlom: {name}: zmienna tylko do odczytu");
            status = 1;
            break;
        }
        let export = shell.exported.contains(name);
        shell.set_var(name, &value, export);
        status = run_list(shell, body);
        match shell.flow {
            Flow::Break(levels) => {
                shell.flow = if levels > 1 {
                    Flow::Break(levels - 1)
                } else {
                    Flow::None
                };
                break;
            }
            Flow::Continue(levels) => {
                if levels > 1 {
                    shell.flow = Flow::Continue(levels - 1);
                    break;
                }
                shell.flow = Flow::None;
            }
            Flow::Return(_) => break,
            Flow::None => {}
        }
    }
    shell.loop_depth -= 1;
    shell.last_status = status;
    status
}

fn run_select(shell: &mut Shell, name: &str, values: Vec<String>, body: &CommandList) -> i32 {
    let mut status = 0;
    shell.loop_depth += 1;
    let mut show_menu = true;
    loop {
        if shell.should_exit.is_some() {
            break;
        }
        if show_menu {
            for (idx, value) in values.iter().enumerate() {
                eprintln!("{}) {}", idx + 1, value);
            }
        }
        let prompt = shell
            .get_var("PS3")
            .map(|s| s.to_string())
            .unwrap_or_else(|| "#? ".to_string());
        eprint!("{prompt}");
        let _ = io::stderr().flush();
        let line = match read_stdin_line() {
            Some(line) => line,
            None => {
                status = 1;
                break;
            }
        };
        if line.trim().is_empty() {
            show_menu = true;
            continue;
        }
        show_menu = false;
        shell.set_var("REPLY", &line, false);
        let chosen = line
            .trim()
            .parse::<usize>()
            .ok()
            .and_then(|n| values.get(n.wrapping_sub(1)).cloned())
            .unwrap_or_default();
        let export = shell.exported.contains(name);
        shell.set_var(name, &chosen, export);
        status = run_list(shell, body);
        match shell.flow {
            Flow::Break(levels) => {
                shell.flow = if levels > 1 {
                    Flow::Break(levels - 1)
                } else {
                    Flow::None
                };
                break;
            }
            Flow::Continue(levels) => {
                if levels > 1 {
                    shell.flow = Flow::Continue(levels - 1);
                    break;
                }
                shell.flow = Flow::None;
            }
            Flow::Return(_) => break,
            Flow::None => {}
        }
    }
    shell.loop_depth -= 1;
    shell.last_status = status;
    status
}

// ---------------------------------------------------------------------------
// [[ ... ]]
// ---------------------------------------------------------------------------

struct CondEval<'a> {
    shell: &'a mut Shell,
    parts: &'a [CondPart],
    pos: usize,
}

fn eval_cond(shell: &mut Shell, parts: &[CondPart]) -> i32 {
    let mut eval = CondEval {
        shell,
        parts,
        pos: 0,
    };
    match eval.parse_or() {
        Ok(value) => {
            if eval.pos != parts.len() {
                eprintln!("zlom: błąd składni w [[ ]]");
                2
            } else if value {
                0
            } else {
                1
            }
        }
        Err(msg) => {
            eprintln!("zlom: [[ ]]: {msg}");
            2
        }
    }
}

impl<'a> CondEval<'a> {
    fn peek(&self) -> Option<&CondPart> {
        self.parts.get(self.pos)
    }

    fn parse_or(&mut self) -> Result<bool, String> {
        let mut value = self.parse_and()?;
        while matches!(self.peek(), Some(CondPart::Or)) {
            self.pos += 1;
            let rhs = self.parse_and()?;
            value = value || rhs;
        }
        Ok(value)
    }

    fn parse_and(&mut self) -> Result<bool, String> {
        let mut value = self.parse_unary()?;
        while matches!(self.peek(), Some(CondPart::And)) {
            self.pos += 1;
            let rhs = self.parse_unary()?;
            value = value && rhs;
        }
        Ok(value)
    }

    fn parse_unary(&mut self) -> Result<bool, String> {
        if let Some(CondPart::Word(word)) = self.peek() {
            if word.as_unquoted_literal().as_deref() == Some("!") {
                self.pos += 1;
                return Ok(!self.parse_unary()?);
            }
        }
        if matches!(self.peek(), Some(CondPart::LParen)) {
            self.pos += 1;
            let value = self.parse_or()?;
            if matches!(self.peek(), Some(CondPart::RParen)) {
                self.pos += 1;
                Ok(value)
            } else {
                Err("brak )".to_string())
            }
        } else {
            self.parse_primary()
        }
    }

    fn next_word(&mut self) -> Option<Word> {
        match self.parts.get(self.pos) {
            Some(CondPart::Word(word)) => {
                self.pos += 1;
                Some(word.clone())
            }
            _ => None,
        }
    }

    fn parse_primary(&mut self) -> Result<bool, String> {
        let left_word = self
            .next_word()
            .ok_or_else(|| "brak wyrażenia".to_string())?;
        let left_literal = left_word.as_unquoted_literal();

        // Operator jednoargumentowy: -e plik, -z tekst, -v nazwa, -o opcja.
        if let Some(op) = left_literal.as_deref() {
            if is_unary_test_op(op) {
                if let Some(operand_word) = self.next_word() {
                    let operand = expand_word_single(self.shell, &operand_word);
                    return match op {
                        "-v" => Ok(is_set_operand(self.shell, &operand)),
                        "-o" => Ok(match operand.as_str() {
                            "errexit" => self.shell.errexit,
                            "nounset" => self.shell.nounset,
                            "xtrace" => self.shell.xtrace,
                            "pipefail" => self.shell.pipefail,
                            _ => false,
                        }),
                        _ => builtins::eval_test(&[op.to_string(), operand]),
                    };
                }
            }
        }

        let left = expand_word_single(self.shell, &left_word);

        // Operator dwuargumentowy.
        let op: Option<String> = match self.peek() {
            Some(CondPart::Lt) => {
                self.pos += 1;
                Some("<".to_string())
            }
            Some(CondPart::Gt) => {
                self.pos += 1;
                Some(">".to_string())
            }
            Some(CondPart::Word(word)) => match word.as_unquoted_literal() {
                Some(op) if is_binary_test_op(&op) => {
                    self.pos += 1;
                    Some(op)
                }
                _ => None,
            },
            _ => None,
        };
        let op = match op {
            Some(op) => op,
            None => return Ok(!left.is_empty()),
        };
        let right_word = self
            .next_word()
            .ok_or_else(|| format!("brak operandu po {op}"))?;
        match op.as_str() {
            "==" | "=" => {
                let pattern = expand_pattern(self.shell, &right_word);
                Ok(pattern_match(&pattern, &left))
            }
            "!=" => {
                let pattern = expand_pattern(self.shell, &right_word);
                Ok(!pattern_match(&pattern, &left))
            }
            "=~" => {
                let regex = expand_word_single(self.shell, &right_word);
                match crate::regex::regex_search(&regex, &left) {
                    Ok(Some(groups)) => {
                        // BASH_REMATCH[0]=całość, [1..]=grupy.
                        self.shell.set_array("BASH_REMATCH", groups);
                        Ok(true)
                    }
                    Ok(None) => {
                        self.shell.set_array("BASH_REMATCH", Vec::new());
                        Ok(false)
                    }
                    Err(msg) => Err(msg),
                }
            }
            "<" => Ok(left < expand_word_single(self.shell, &right_word)),
            ">" => Ok(left > expand_word_single(self.shell, &right_word)),
            _ => {
                let right = expand_word_single(self.shell, &right_word);
                builtins::eval_test(&[left, op, right])
            }
        }
    }
}

fn is_set_operand(shell: &mut Shell, operand: &str) -> bool {
    if let Some(open) = operand.find('[') {
        if operand.ends_with(']') {
            let name = &operand[..open];
            let index_text = &operand[open + 1..operand.len() - 1];
            if index_text == "@" || index_text == "*" {
                let resolved = shell.resolve_name(name);
                if let Some(map) = shell.assoc.get(&resolved) {
                    return !map.is_empty();
                }
                return shell
                    .arrays
                    .get(&resolved)
                    .map(|a| !a.is_empty())
                    .unwrap_or(false);
            }
            if shell.is_assoc(name) {
                let resolved = shell.resolve_name(name);
                let key = match crate::lexer::lex_fragment(index_text) {
                    Ok(word) => expand_word_single(shell, &word),
                    Err(_) => index_text.to_string(),
                };
                return shell
                    .assoc
                    .get(&resolved)
                    .map(|m| m.contains_key(&key))
                    .unwrap_or(false);
            }
            if let Ok(index) = crate::arith::eval(shell, index_text) {
                if let Some(resolved) = crate::arith::resolve_index(shell, name, index) {
                    return shell
                        .arrays
                        .get(name)
                        .map(|a| a.contains_key(&resolved))
                        .unwrap_or(false);
                }
            }
            return false;
        }
    }
    shell.is_set(operand)
}

fn is_unary_test_op(op: &str) -> bool {
    matches!(
        op,
        "-e" | "-f"
            | "-d"
            | "-z"
            | "-n"
            | "-r"
            | "-w"
            | "-x"
            | "-s"
            | "-L"
            | "-h"
            | "-b"
            | "-c"
            | "-p"
            | "-S"
            | "-g"
            | "-u"
            | "-k"
            | "-O"
            | "-G"
            | "-N"
            | "-v"
            | "-o"
            | "-a"
            | "-t"
    )
}

fn is_binary_test_op(op: &str) -> bool {
    matches!(
        op,
        "==" | "="
            | "!="
            | "=~"
            | "-eq"
            | "-ne"
            | "-lt"
            | "-le"
            | "-gt"
            | "-ge"
            | "-nt"
            | "-ot"
            | "-ef"
    )
}

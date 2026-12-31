//! Warstwa abstrakcji systemu operacyjnego (cross-platform).
//!
//! ZLOM działa i jest testowany na Linux x86_64 oraz Termux
//! aarch64 (Moto G54). Windows x86_64 i macOS aarch64/x86_64 są
//! przygotowane: kod kompiluje się na te targety (cargo check),
//! a funkcje wymagające POSIX-a (job control, sygnały, PTY mux,
//! sandbox full/limits) degradują się do jasnego błędu zamiast
//! cichego udawania, że działają. Ten moduł jest jedynym miejscem,
//! które odpowiada na pytania „gdzie jest dom/config, jaki jest
//! separator ścieżek, sufiks exe, co umie ten system".
//!
//! Zero zależności: tylko std i cfg. Czyste funkcje biorą getter
//! środowiska / rodzinę systemu jako argument, żeby dało się je
//! testować na Linuksie dla reguł Windows/macOS.

// API warstwy abstrakcji: część funkcji czeka na kolejnych
// konsumentów (doctor, pluginy native, config), testy je kryją.
#![allow(dead_code)]

use std::path::PathBuf;

/// Rodzina systemu operacyjnego z punktu widzenia powłoki.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OsFamily {
    /// Linux, Android/Termux, macOS: POSIX, sygnały, grupy procesów.
    Unix,
    /// Windows: brak POSIX job control/sygnałów/PTY w tym wydaniu.
    Windows,
}

/// Rodzina systemu, na który zbudowano tę binarkę.
pub const FAMILY: OsFamily = if cfg!(windows) {
    OsFamily::Windows
} else {
    OsFamily::Unix
};

pub fn is_windows() -> bool {
    FAMILY == OsFamily::Windows
}

pub fn is_unix() -> bool {
    FAMILY == OsFamily::Unix
}

/// Separator komponentów ścieżki (`/` unix, `\` Windows; Windows
/// przyjmuje też `/`, więc ścieżki budowane przez PathBuf są ok).
pub const PATH_SEP: char = std::path::MAIN_SEPARATOR;

/// Separator wpisów listy PATH (`:` unix, `;` Windows — bo `C:`).
pub const PATH_LIST_SEP: char = if cfg!(windows) { ';' } else { ':' };

/// Sufiks pliku wykonywalnego (`.exe` Windows, pusty unix).
pub const EXE_SUFFIX: &str = std::env::consts::EXE_SUFFIX;

/// Sufiks biblioteki dynamicznej (`.so` Linux/Android, `.dylib`
/// macOS, `.dll` Windows) — pluginy native.
pub const DLL_SUFFIX: &str = std::env::consts::DLL_SUFFIX;

/// Czy działamy w Termuxie (Android): TERMUX_VERSION albo PREFIX
/// z com.termux. W Termuxie HOME/PREFIX są ustawione przez aplikację.
pub fn is_termux() -> bool {
    std::env::var_os("TERMUX_VERSION").is_some()
        || std::env::var("PREFIX")
            .map(|p| p.contains("com.termux"))
            .unwrap_or(false)
}

/// Katalog domowy użytkownika.
/// Unix/macOS/Termux: `$HOME`. Windows: `%USERPROFILE%`, awaryjnie
/// `%HOMEDRIVE%%HOMEPATH%`, potem `$HOME` (Git Bash/MSYS ustawia).
pub fn home_dir() -> Option<PathBuf> {
    home_dir_from(FAMILY, &|name| std::env::var(name).ok())
}

/// Czysta wersja [`home_dir`] (testowalna dla każdej rodziny).
pub fn home_dir_from(family: OsFamily, get: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let non_empty = |name: &str| get(name).filter(|v| !v.trim().is_empty());
    match family {
        OsFamily::Unix => non_empty("HOME").map(PathBuf::from),
        OsFamily::Windows => {
            if let Some(profile) = non_empty("USERPROFILE") {
                return Some(PathBuf::from(profile));
            }
            if let (Some(drive), Some(path)) = (non_empty("HOMEDRIVE"), non_empty("HOMEPATH")) {
                return Some(PathBuf::from(format!("{drive}{path}")));
            }
            non_empty("HOME").map(PathBuf::from)
        }
    }
}

/// Katalog danych/configu ZLOM-a (`~/.zlom` na unix/macOS/Termuxie —
/// celowo ten sam układ wszędzie, żeby config/pluginy/historia
/// przenosiły się 1:1; na Windowsie `%APPDATA%\zlom`, awaryjnie
/// `%USERPROFILE%\.zlom`). `ZLOM_HOME` nadpisuje wszędzie.
pub fn zlom_dir() -> Option<PathBuf> {
    zlom_dir_from(FAMILY, &|name| std::env::var(name).ok())
}

/// Czysta wersja [`zlom_dir`].
pub fn zlom_dir_from(family: OsFamily, get: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    if let Some(dir) = get("ZLOM_HOME").filter(|v| !v.trim().is_empty()) {
        return Some(PathBuf::from(dir));
    }
    match family {
        OsFamily::Unix => home_dir_from(family, get).map(|home| home.join(".zlom")),
        OsFamily::Windows => {
            if let Some(appdata) = get("APPDATA").filter(|v| !v.trim().is_empty()) {
                Some(PathBuf::from(appdata).join("zlom"))
            } else {
                home_dir_from(family, get).map(|home| home.join(".zlom"))
            }
        }
    }
}

/// Katalog configu = katalog ZLOM-a (config.rdza leży w środku).
pub fn config_dir() -> Option<PathBuf> {
    zlom_dir()
}

/// Katalog tymczasowy (`$TMPDIR` unix, `%TEMP%` Windows) przez std.
pub fn temp_dir() -> PathBuf {
    std::env::temp_dir()
}

/// Nazwa zmiennej z katalogiem domowym na tej platformie.
pub fn home_var() -> &'static str {
    if is_windows() {
        "USERPROFILE"
    } else {
        "HOME"
    }
}

/// Nazwa zmiennej z nazwą użytkownika (`USER` unix, `USERNAME` Windows).
pub fn user_var() -> &'static str {
    if is_windows() {
        "USERNAME"
    } else {
        "USER"
    }
}

/// Rozbija listę PATH na wpisy według separatora platformy.
pub fn split_path_list(path: &str) -> Vec<&str> {
    split_path_list_for(FAMILY, path)
}

/// Czysta wersja [`split_path_list`].
pub fn split_path_list_for(family: OsFamily, path: &str) -> Vec<&str> {
    let sep = match family {
        OsFamily::Unix => ':',
        OsFamily::Windows => ';',
    };
    path.split(sep).collect()
}

/// Czy wpis PATH jest bezwzględny (unix: `/...`; Windows: `C:\...`,
/// `C:/...` albo UNC `\\serwer\udział`). Wpisy względne i puste są
/// pomijane przy wyszukiwaniu komend (bezpieczeństwo cwd).
pub fn path_entry_is_absolute(entry: &str) -> bool {
    path_entry_is_absolute_for(FAMILY, entry)
}

/// Czysta wersja [`path_entry_is_absolute`].
pub fn path_entry_is_absolute_for(family: OsFamily, entry: &str) -> bool {
    match family {
        OsFamily::Unix => entry.starts_with('/'),
        OsFamily::Windows => {
            let bytes = entry.as_bytes();
            entry.starts_with("\\\\")
                || (bytes.len() >= 3
                    && bytes[0].is_ascii_alphabetic()
                    && bytes[1] == b':'
                    && (bytes[2] == b'\\' || bytes[2] == b'/'))
        }
    }
}

/// Nazwa pliku wykonywalnego z sufiksem platformy (`zlom` ->
/// `zlom.exe` na Windowsie; bez podwajania sufiksu).
pub fn exe_name(name: &str) -> String {
    exe_name_for(FAMILY, name)
}

/// Czysta wersja [`exe_name`].
pub fn exe_name_for(family: OsFamily, name: &str) -> String {
    match family {
        OsFamily::Unix => name.to_string(),
        OsFamily::Windows => {
            if name.to_ascii_lowercase().ends_with(".exe") {
                name.to_string()
            } else {
                format!("{name}.exe")
            }
        }
    }
}

/// Rozszerzenia wykonywalne Windows z PATHEXT (domyślnie
/// .EXE;.BAT;.CMD;.COM), małymi literami, z kropką.
pub fn pathext_list(pathext: Option<&str>) -> Vec<String> {
    let raw = pathext.unwrap_or(".EXE;.BAT;.CMD;.COM");
    raw.split(';')
        .map(|ext| ext.trim().to_ascii_lowercase())
        .filter(|ext| ext.starts_with('.') && ext.len() > 1)
        .collect()
}

/// Czy nazwa pliku wygląda na wykonywalną na Windowsie
/// (rozszerzenie z PATHEXT). Na unixie o tym decyduje bit x.
pub fn has_executable_extension(name: &str, pathext: Option<&str>) -> bool {
    let lower = name.to_ascii_lowercase();
    pathext_list(pathext)
        .iter()
        .any(|ext| lower.ends_with(ext.as_str()))
}

/// Kandydaci nazwy komendy do sprawdzenia w katalogu PATH:
/// unix: sama nazwa; Windows: nazwa + każde rozszerzenie PATHEXT
/// (chyba że nazwa już ma rozszerzenie wykonywalne).
pub fn exe_candidates(name: &str) -> Vec<String> {
    exe_candidates_for(FAMILY, name, std::env::var("PATHEXT").ok().as_deref())
}

/// Czysta wersja [`exe_candidates`].
pub fn exe_candidates_for(family: OsFamily, name: &str, pathext: Option<&str>) -> Vec<String> {
    match family {
        OsFamily::Unix => vec![name.to_string()],
        OsFamily::Windows => {
            if has_executable_extension(name, pathext) {
                vec![name.to_string()]
            } else {
                pathext_list(pathext)
                    .iter()
                    .map(|ext| format!("{name}{ext}"))
                    .collect()
            }
        }
    }
}

/// Co umie ta platforma. Flagi sterują degradacją: funkcja bez
/// wsparcia zgłasza jasny błąd (patrz [`unsupported_message`]),
/// zamiast po cichu nic nie robić.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    /// Grupy procesów + tcsetpgrp + Ctrl-Z (jobs/bg/fg).
    pub job_control: bool,
    /// Sygnały POSIX (kill/trap INT/TERM po numerach unixowych).
    pub posix_signals: bool,
    /// Tryb raw terminala przez termios (edytor linii, TUI).
    pub raw_terminal: bool,
    /// Multiplekser mux (PTY + socket unix + daemon).
    pub mux: bool,
    /// Pełnoekranowe TUI (raw terminal + ANSI).
    pub tui: bool,
    /// Sandbox `limits` (setrlimit + timeout do grupy procesów).
    pub sandbox_limits: bool,
    /// Sandbox `full` (namespaces/chroot/seccomp, tylko Linux).
    pub sandbox_full: bool,
    /// Bity uprawnień plików 0600/0700 (mode unixowy).
    pub file_modes: bool,
    /// Symlinki w sensie unixowym (Windows: wymaga uprawnień/dev mode).
    pub symlinks: bool,
}

/// Możliwości bieżącej binarki (cfg w czasie kompilacji).
pub fn capabilities() -> Capabilities {
    Capabilities {
        job_control: cfg!(unix),
        posix_signals: cfg!(unix),
        raw_terminal: cfg!(unix),
        // PTY przez /dev/ptmx + ioctle linuxowe: Linux/Android.
        // macOS ma PTY, ale inne ioctle (przygotowane, nie włączone),
        // Windows wymaga ConPTY — oba zgłaszają jasny błąd.
        mux: cfg!(any(target_os = "linux", target_os = "android")),
        tui: cfg!(unix),
        sandbox_limits: cfg!(unix),
        sandbox_full: cfg!(all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        )),
        file_modes: cfg!(unix),
        symlinks: cfg!(unix),
    }
}

/// Jednoliniowy opis możliwości do `zlom --platform` i doctor.
pub fn capabilities_summary() -> String {
    let caps = capabilities();
    let yn = |value: bool| if value { "tak" } else { "nie" };
    format!(
        "job-control={} sygnały={} raw-terminal={} mux={} tui={} \
         sandbox-limits={} sandbox-full={} sandbox-off=tak",
        yn(caps.job_control),
        yn(caps.posix_signals),
        yn(caps.raw_terminal),
        yn(caps.mux),
        yn(caps.tui),
        yn(caps.sandbox_limits),
        yn(caps.sandbox_full),
    )
}

/// Jasny komunikat o niedostępnej funkcji (degradacja bez udawania).
/// Na Windowsie nazywamy brakujący mechanizm i bezpieczną alternatywę,
/// zamiast sugerować, że funkcja działa słabiej.
pub fn unsupported_message(feature: &str) -> String {
    let detail = if cfg!(windows) {
        if feature.starts_with("mux") {
            " (Windows: brak implementacji ConPTY + named pipes;              użyj osobnych okien Windows Terminal albo WSL/Termux;              nie uruchamiam słabszego zamiennika)"
        } else if feature.starts_with("tui") {
            " (Windows: brak implementacji raw mode Console/VT;              użyj REPL albo WSL/Termux; nie udaję TUI na zwykłej linii)"
        } else if feature.contains("sandbox") {
            " (Windows: brak implementacji Job Objects/AppContainer;              limits/full nie są obniżane do off — jawne --sandbox=off              uruchamia bez piaskownicy)"
        } else {
            " (Windows przygotowany: kompilacja sprawdzana, funkcja jeszcze nie)"
        }
    } else if cfg!(target_os = "macos") {
        " (macOS przygotowany: kompilacja sprawdzana, funkcja jeszcze nie)"
    } else {
        ""
    };
    format!(
        "zlom: {feature}: niedostępne na tej platformie ({}-{}); \
         działa na Linux/Termux{}",
        std::env::consts::OS,
        std::env::consts::ARCH,
        detail
    )
}

/// Czy terminal prawdopodobnie rozumie ANSI/VT (kolory, edytor).
/// Unix: TERM ustawione i nie "dumb". Windows: Windows Terminal
/// (WT_SESSION), ANSICON albo TERM (Git Bash). NO_COLOR wyłącza
/// kolory osobno — tu chodzi o samą zdolność terminala.
pub fn ansi_terminal() -> bool {
    ansi_terminal_from(FAMILY, &|name| std::env::var(name).ok())
}

/// Czysta wersja [`ansi_terminal`].
pub fn ansi_terminal_from(family: OsFamily, get: &dyn Fn(&str) -> Option<String>) -> bool {
    let term_ok = get("TERM")
        .map(|term| !term.is_empty() && term != "dumb")
        .unwrap_or(false);
    match family {
        OsFamily::Unix => term_ok,
        OsFamily::Windows => term_ok || get("WT_SESSION").is_some() || get("ANSICON").is_some(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn getter<'a>(map: HashMap<&'a str, &'a str>) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| map.get(name).map(|v| v.to_string())
    }

    #[test]
    fn home_dirs() {
        let unix = getter(HashMap::from([("HOME", "/home/armani")]));
        assert_eq!(
            home_dir_from(OsFamily::Unix, &unix),
            Some(PathBuf::from("/home/armani"))
        );
        let win = getter(HashMap::from([
            ("USERPROFILE", "C:\\Users\\armani"),
            ("HOME", "C:\\msys\\home\\armani"),
        ]));
        assert_eq!(
            home_dir_from(OsFamily::Windows, &win),
            Some(PathBuf::from("C:\\Users\\armani"))
        );
        let win_drive = getter(HashMap::from([
            ("HOMEDRIVE", "D:"),
            ("HOMEPATH", "\\Users\\armani"),
        ]));
        assert_eq!(
            home_dir_from(OsFamily::Windows, &win_drive),
            Some(PathBuf::from("D:\\Users\\armani"))
        );
        let empty = getter(HashMap::new());
        assert_eq!(home_dir_from(OsFamily::Unix, &empty), None);
        assert_eq!(home_dir_from(OsFamily::Windows, &empty), None);
    }

    #[test]
    fn zlom_dirs() {
        let unix = getter(HashMap::from([("HOME", "/home/armani")]));
        assert_eq!(
            zlom_dir_from(OsFamily::Unix, &unix),
            Some(PathBuf::from("/home/armani/.zlom"))
        );
        let win = getter(HashMap::from([
            ("USERPROFILE", "C:\\Users\\armani"),
            ("APPDATA", "C:\\Users\\armani\\AppData\\Roaming"),
        ]));
        assert_eq!(
            zlom_dir_from(OsFamily::Windows, &win),
            Some(PathBuf::from("C:\\Users\\armani\\AppData\\Roaming").join("zlom"))
        );
        let override_dir = getter(HashMap::from([
            ("HOME", "/home/armani"),
            ("ZLOM_HOME", "/tmp/zlom-test"),
        ]));
        assert_eq!(
            zlom_dir_from(OsFamily::Unix, &override_dir),
            Some(PathBuf::from("/tmp/zlom-test"))
        );
    }

    #[test]
    fn path_lists_and_absolute() {
        assert_eq!(
            split_path_list_for(OsFamily::Unix, "/usr/bin:/bin"),
            vec!["/usr/bin", "/bin"]
        );
        assert_eq!(
            split_path_list_for(OsFamily::Windows, "C:\\Windows;C:\\bin"),
            vec!["C:\\Windows", "C:\\bin"]
        );
        assert!(path_entry_is_absolute_for(OsFamily::Unix, "/usr/bin"));
        assert!(!path_entry_is_absolute_for(OsFamily::Unix, "bin"));
        assert!(!path_entry_is_absolute_for(OsFamily::Unix, ""));
        assert!(path_entry_is_absolute_for(OsFamily::Windows, "C:\\Windows"));
        assert!(path_entry_is_absolute_for(OsFamily::Windows, "c:/bin"));
        assert!(path_entry_is_absolute_for(
            OsFamily::Windows,
            "\\\\serwer\\udzial"
        ));
        assert!(!path_entry_is_absolute_for(OsFamily::Windows, "bin"));
        assert!(!path_entry_is_absolute_for(OsFamily::Windows, "C:bin"));
    }

    #[test]
    fn exe_names_and_pathext() {
        assert_eq!(exe_name_for(OsFamily::Unix, "zlom"), "zlom");
        assert_eq!(exe_name_for(OsFamily::Windows, "zlom"), "zlom.exe");
        assert_eq!(exe_name_for(OsFamily::Windows, "zlom.EXE"), "zlom.EXE");
        assert_eq!(
            exe_candidates_for(OsFamily::Unix, "git", None),
            vec!["git".to_string()]
        );
        let win = exe_candidates_for(OsFamily::Windows, "git", Some(".EXE;.CMD"));
        assert_eq!(win, vec!["git.exe".to_string(), "git.cmd".to_string()]);
        assert_eq!(
            exe_candidates_for(OsFamily::Windows, "git.exe", Some(".EXE;.CMD")),
            vec!["git.exe".to_string()]
        );
        assert!(has_executable_extension("setup.BAT", None));
        assert!(!has_executable_extension("notatka.txt", None));
    }

    #[test]
    fn ansi_and_capabilities() {
        let unix = getter(HashMap::from([("TERM", "xterm-256color")]));
        assert!(ansi_terminal_from(OsFamily::Unix, &unix));
        let dumb = getter(HashMap::from([("TERM", "dumb")]));
        assert!(!ansi_terminal_from(OsFamily::Unix, &dumb));
        let wt = getter(HashMap::from([("WT_SESSION", "1")]));
        assert!(ansi_terminal_from(OsFamily::Windows, &wt));
        let caps = capabilities();
        // Na hoście testowym (Linux) wszystko poza ewentualnym
        // sandbox-full ma być dostępne; na Windowsie odwrotnie.
        if cfg!(unix) {
            assert!(caps.job_control && caps.posix_signals && caps.raw_terminal);
            assert!(caps.sandbox_limits && caps.file_modes);
        }
        if cfg!(windows) {
            assert!(!caps.job_control && !caps.mux && !caps.tui && !caps.sandbox_limits);
            assert!(!caps.sandbox_full);
        }
        assert!(unsupported_message("mux").contains("mux"));
    }
}

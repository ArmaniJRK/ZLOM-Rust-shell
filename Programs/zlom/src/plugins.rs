//! Wtyczki startowe: `~/.zlom/plugins/*.zlom`.
//!
//! Przy interaktywnym starcie (po `~/.zlomrc`) wczytujemy — w kolejności
//! alfabetycznej nazw plików — każdy plik `*.zlom` z katalogu
//! `~/.zlom/plugins/`, wykonując go w bieżącej powłoce jak `source`.
//! Wtyczka może więc definiować aliasy, funkcje i zmienne.
//!
//! Zasady bezpieczeństwa (te same co dla `~/.zlomrc`):
//! - plik wykonujemy tylko, gdy należy do bieżącego użytkownika
//!   i nie jest zapisywalny dla grupy/innych (patrz [`trusted_file`]);
//!   niezaufany plik pomijamy z ostrzeżeniem na stderr,
//! - `ZLOM_NO_PLUGINS=1` wyłącza wtyczki całkowicie,
//! - błąd wtyczki (status != 0, a nawet `exit`) nie kończy powłoki:
//!   po każdej wtyczce czyścimy `should_exit` i przepływ sterowania.
//!
//! Nie ma osobnego builtina `plugin` — zarządzanie to pliki na dysku:
//! dodaj/usuń plik w `~/.zlom/plugins/`, a zmiana zadziała przy
//! następnym starcie. Wtyczki działają z pełnymi prawami użytkownika,
//! jak każdy kod z `.zlomrc` — instaluj tylko zaufane.

use crate::shell::{Flow, Shell};
use std::path::{Path, PathBuf};

/// Czy plik startowy wolno wykonać: właściciel = bieżący uid
/// i brak zapisu dla grupy/innych. Wspólne dla ~/.zlomrc i wtyczek.
pub fn trusted_file(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match std::fs::metadata(path) {
            Ok(meta) => crate::guard::rc_trusted(meta.uid(), meta.mode(), crate::sys::getuid()),
            Err(_) => false,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        true
    }
}

/// Czy wtyczki są włączone (ZLOM_NO_PLUGINS=1 wyłącza).
pub fn plugins_enabled(value: Option<&str>) -> bool {
    value != Some("1")
}

/// Katalog wtyczek dla danego HOME.
pub fn plugins_dir(home: &str) -> PathBuf {
    Path::new(home).join(".zlom").join("plugins")
}

/// Pliki `*.zlom` z katalogu wtyczek, posortowane po nazwie.
/// Brak katalogu = pusta lista (nie błąd).
pub fn plugin_files(home: &str) -> Vec<PathBuf> {
    let dir = plugins_dir(home);
    let mut files: Vec<PathBuf> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.filter_map(|e| e.ok()) {
            let path = entry.path();
            let is_plugin = path
                .file_name()
                .map(|name| name.to_string_lossy().ends_with(".zlom"))
                .unwrap_or(false);
            if is_plugin && path.is_file() {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

/// Wczytuje wtyczki do powłoki; zwraca liczbę wykonanych plików.
/// Ostrzeżenia o pominiętych plikach idą na stderr.
pub fn load_plugins(shell: &mut Shell, home: &str) -> usize {
    if !plugins_enabled(shell.get_var("ZLOM_NO_PLUGINS")) {
        return 0;
    }
    let mut loaded = 0;
    for path in plugin_files(home) {
        if !trusted_file(&path) {
            eprintln!(
                "zlom: UWAGA: pomijam wtyczkę {}: właściciel inny niż Ty albo \
                 zapis dla grupy/innych (chmod 600 {})",
                path.display(),
                path.display()
            );
            continue;
        }
        match std::fs::read_to_string(&path) {
            Ok(content) => {
                crate::exec::run_script(shell, &content);
                // Błąd ani `exit` we wtyczce nie kończy powłoki.
                shell.should_exit = None;
                shell.flow = Flow::None;
                loaded += 1;
            }
            Err(e) => {
                eprintln!("zlom: UWAGA: nie mogę wczytać wtyczki {}: {e}", path.display());
            }
        }
    }
    loaded
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Zapisuje wtyczkę z uprawnieniami 0600 (umask środowiska testowego
    /// może dawać zapis dla grupy, a taki plik słusznie jest niezaufany).
    fn write_plugin(path: &std::path::Path, content: &str) {
        std::fs::write(path, content).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
    }

    fn temp_home(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("zlom-plugins-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".zlom/plugins")).unwrap();
        dir
    }

    #[test]
    fn enabled_flag() {
        assert!(plugins_enabled(None));
        assert!(plugins_enabled(Some("0")));
        assert!(!plugins_enabled(Some("1")));
    }

    #[test]
    fn loads_sorted_and_survives_errors() {
        let home = temp_home("sorted");
        let dir = home.join(".zlom/plugins");
        // Kolejność alfabetyczna: a ustawia, b nadpisuje i wychodzi z błędem.
        write_plugin(&dir.join("b-druga.zlom"), "PLUGIN_X=druga\nfalse\n");
        write_plugin(&dir.join("a-pierwsza.zlom"), "PLUGIN_X=pierwsza\n");
        std::fs::write(dir.join("ignorowana.txt"), "PLUGIN_X=txt\n").unwrap();
        let mut shell = Shell::new(false);
        let loaded = load_plugins(&mut shell, home.to_str().unwrap());
        assert_eq!(loaded, 2);
        assert_eq!(shell.get_var("PLUGIN_X"), Some("druga"));
        assert!(shell.should_exit.is_none());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn exit_in_plugin_does_not_kill_shell() {
        let home = temp_home("exit");
        write_plugin(
            &home.join(".zlom/plugins/wyjdz.zlom"),
            "PLUGIN_Y=tak\nexit 7\n",
        );
        let mut shell = Shell::new(false);
        assert_eq!(load_plugins(&mut shell, home.to_str().unwrap()), 1);
        assert_eq!(shell.get_var("PLUGIN_Y"), Some("tak"));
        assert!(shell.should_exit.is_none(), "exit we wtyczce nie kończy powłoki");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn disabled_and_untrusted_skipped() {
        let home = temp_home("off");
        let plugin = home.join(".zlom/plugins/x.zlom");
        write_plugin(&plugin, "PLUGIN_Z=zaladowana\n");

        let mut shell = Shell::new(false);
        shell.set_var("ZLOM_NO_PLUGINS", "1", false);
        assert_eq!(load_plugins(&mut shell, home.to_str().unwrap()), 0);
        assert_eq!(shell.get_var("PLUGIN_Z"), None);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&plugin, std::fs::Permissions::from_mode(0o666)).unwrap();
            let mut shell = Shell::new(false);
            assert_eq!(load_plugins(&mut shell, home.to_str().unwrap()), 0);
            assert_eq!(shell.get_var("PLUGIN_Z"), None);
            // Po chmod 600 znów działa.
            std::fs::set_permissions(&plugin, std::fs::Permissions::from_mode(0o600)).unwrap();
            let mut shell = Shell::new(false);
            assert_eq!(load_plugins(&mut shell, home.to_str().unwrap()), 1);
            assert_eq!(shell.get_var("PLUGIN_Z"), Some("zaladowana"));
        }
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn missing_dir_is_empty() {
        assert!(plugin_files("/nie-ma-takiego-katalogu-zlom").is_empty());
    }
}

//! `suggest`: podpowiedzi następnych komend z kontekstu (np. błąd)
//! i z markerów bieżącego katalogu. Tylko odczyt lokalnego katalogu,
//! nic nie jest wykonywane ani wysyłane.

use crate::config::Lang;
use crate::knowledge::normalize;
use std::path::Path;

pub fn suggest(context: &str, cwd: Option<&Path>, lang: Lang) -> Vec<String> {
    let pl = lang == Lang::Pl;
    let ctx = normalize(context);
    let mut out: Vec<String> = Vec::new();
    macro_rules! push {
        ($s:expr) => {{
            let s: String = $s;
            if !out.contains(&s) && out.len() < 8 {
                out.push(s);
            }
        }};
    }

    // Kontekst błędu / zadania.
    if ctx.contains("permission denied") || ctx.contains("brak uprawnien") {
        push!("ls -l PLIK   # kto jest właścicielem i jakie prawa".into());
        push!("chmod +x PLIK   # jeśli to program do uruchomienia".into());
    }
    if ctx.contains("clover") || ctx.contains("slot") || ctx.contains("automat") {
        push!(if pl {
            "zlom-clover   # gra demo 5x3, wirtualne kredyty".into()
        } else {
            "zlom-clover   # demo slot 5x3, virtual credits".into()
        });
        push!("zlom-clover sim --spins 10000   # symulacja RTP offline".into());
    }
    if ctx.contains("command not found") || ctx.contains("nie znaleziono komendy") {
        push!("command -v NAZWA   # czy program jest w PATH".into());
        push!("echo $PATH".into());
        push!(if pl {
            "pkg install NAZWA   # Termux: doinstaluj pakiet".into()
        } else {
            "pkg install NAME   # Termux: install the package".into()
        });
    }
    if ctx.contains("no such file") || ctx.contains("nie ma takiego pliku") {
        push!("pwd && ls -la   # gdzie jesteś i co tu jest".into());
    }
    if ctx.contains("cargo")
        || ctx.contains("rustc")
        || ctx.contains("compile")
        || ctx.contains("kompil")
        || ctx.contains("error[")
        || ctx.contains("cannot assign")
        || ctx.contains("unused")
    {
        push!(if pl {
            "zlom-ai test .   # testy offline bieżącego projektu".into()
        } else {
            "zlom-ai test .   # offline tests of the current project".into()
        });
        push!(if pl {
            "zlom-ai fix .   # plan poprawek (dry-run, nic nie pisze)".into()
        } else {
            "zlom-ai fix .   # fix plan (dry-run, writes nothing)".into()
        });
        push!(if pl {
            "zlom-ai test fix . --apply   # pętla test->poprawka->retest z backupem".into()
        } else {
            "zlom-ai test fix . --apply   # test->fix->retest loop with backup".into()
        });
        push!("cargo test --offline".into());
    }
    if ctx.contains("test")
        && (ctx.contains("failed") || ctx.contains("padl") || ctx.contains("czerwon"))
    {
        push!("zlom-ai test report   # ostatni raport testów".into());
        push!("zlom-ai learn stats   # nauczona skuteczność reguł poprawek".into());
    }
    if ctx.contains("clamav")
        || ctx.contains("wirus")
        || ctx.contains("virus")
        || ctx.contains("infected")
        || ctx.contains("eicar")
    {
        push!("zlom-ai test clamav .   # skan ClamAV offline, tylko raport".into());
        push!(
            "zlom-ai test clamav . --quarantine ~/.zlom-ai/quarantine   # kwarantanna świadomie"
                .into()
        );
    }
    if ctx.contains("audyt")
        || ctx.contains("audit all")
        || ctx.contains("harmonogram")
        || ctx.contains("schedule")
        || ctx.contains("co jakis czas")
    {
        push!("zlom-ai audit all   # łączny audyt programów + bezpieczeństwa".into());
        push!(
            "zlom-ai audit schedule --every daily   # harmonogram (dry-run; --apply włącza)".into()
        );
        push!("zlom-ai audit report   # ostatni audyt i trend".into());
    }
    if ctx.contains("swapsrv") || ctx.contains("index programow") || ctx.contains("autostart") {
        push!("swapsrv index   # index programów/modułów do współdzielenia".into());
        push!("swapsrv autostart status   # autostart serwera przy programach".into());
        push!("zlom wrapper discover   # discovery przez index SWAPSRV".into());
    }
    if ctx.contains("auditd")
        || ctx.contains("enabled 0")
        || ctx.contains("failed login")
        || ctx.contains("nieudane logowanie")
    {
        push!("zlom-ai test auditd   # status/reguły/zdarzenia, tylko odczyt".into());
        push!("zlom-ai test auditd rules   # proponowane reguły ZLOM (dry-run)".into());
    }
    if ctx.contains("wazuh")
        || ctx.contains("siem")
        || ctx.contains("ossec")
        || ctx.contains("alert")
        || ctx.contains("fim")
    {
        push!("zlom-ai test wazuh   # lokalne alerty/status offline, bez API".into());
        push!("zlom-ai test wazuh rules   # proponowane reguły XML (dry-run)".into());
    }
    if ctx.contains("opendkim")
        || ctx.contains("dkim")
        || ctx.contains("mode v")
        || ctx.contains("klucz prywatny")
        || ctx.contains("private key")
    {
        push!("zlom-ai test opendkim   # config/prawa kluczy/nagłówek offline".into());
        push!("zlom-ai test opendkim config   # proponowana konfiguracja (dry-run)".into());
    }
    if ctx.contains("meth")
        || ctx.contains("symtab")
        || ctx.contains("entropia")
        || ctx.contains("metadata binarek")
        || ctx.contains("binary metadata")
        || ctx.contains("hardening")
    {
        push!("zlom-ai test meth   # metadata binarek ekosystemu offline".into());
        push!("zlom-ai test meth PLIK   # jedna binarka ELF/PE/APK".into());
    }
    if ctx.contains("git")
        || ctx.contains("commit")
        || ctx.contains("merge")
        || ctx.contains("konflikt")
    {
        push!("git status -sb".into());
        push!("git diff   # co dokładnie się zmieniło".into());
        push!("git log --oneline -5".into());
    }
    if ctx.contains("rdza") || ctx.contains("pakiet") || ctx.contains("package") {
        push!("rdza update   # odśwież indeks pakietów".into());
        push!("rdza search NAZWA".into());
        push!("cola build   # zbuduj pakiet .rdza (COLA, nie RDZA)".into());
    }
    if ctx.contains("mould") {
        push!("zlom-ai mould check plik.mould".into());
        push!("mouldc plik.mould   # kompilacja MOULD".into());
    }
    if ctx.contains("ollama") || ctx.contains("model") {
        push!("zlom-ai doctor --probe   # sprawdź ollamę na localhost".into());
        push!("zlom-ai --ollama http://127.0.0.1:11434 --ollama-model NAZWA ask \"...\"".into());
    }
    if ctx.contains("blad") || ctx.contains("error") || ctx.contains("failed") {
        push!(if pl {
            "zlom-ai explain command KOMENDA   # rozbij komendę, która padła".into()
        } else {
            "zlom-ai explain command COMMAND   # break down the failing command".into()
        });
        push!("zlom-ai doctor".into());
    }

    // Markery bieżącego katalogu (odczyt lokalny, limit wpisów).
    if let Some(dir) = cwd {
        let has = |name: &str| dir.join(name).exists();
        if has("Cargo.toml") {
            push!("zlom-ai test .   # testy offline projektu".into());
            push!("zlom-ai fix .   # plan poprawek dry-run".into());
            push!("cargo test --offline".into());
        }
        if has("Cargo.rdza") {
            push!(if pl {
                "cola build   # manifest Cargo.rdza jest w katalogu".into()
            } else {
                "cola build   # Cargo.rdza manifest is in this directory".into()
            });
        }
        if has(".git") {
            push!("git status -sb".into());
        }
        if let Ok(read) = std::fs::read_dir(dir) {
            let mut mould_file: Option<String> = None;
            for entry in read.take(200).flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.ends_with(".mould") {
                    mould_file = Some(name);
                    break;
                }
            }
            if let Some(f) = mould_file {
                push!(format!("zlom-ai mould check {f}"));
            }
        }
        if has("README.md") && out.is_empty() {
            push!("cat README.md".into());
        }
    }

    if out.is_empty() {
        push!("zlom-ai ask \"czym jest RDZA?\"".into());
        push!("zlom-ai explain command ls -la".into());
        push!("zlom-ai doctor".into());
        push!("zlom-ai suggest \"permission denied\"".into());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggest_from_error_context() {
        let s = suggest("bash: foo: command not found", None, Lang::Pl);
        assert!(s.iter().any(|x| x.contains("command -v")), "{s:?}");
        let s = suggest("", None, Lang::En);
        assert!(!s.is_empty());
    }

    #[test]
    fn suggest_from_cwd_markers() {
        let dir = std::env::temp_dir().join(format!("zlom-ai-suggest-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Cargo.toml"), "[package]\n").unwrap();
        std::fs::write(dir.join("app.mould"), "fn main[] {}\n").unwrap();
        let s = suggest("", Some(&dir), Lang::Pl);
        assert!(s.iter().any(|x| x.contains("cargo test")), "{s:?}");
        assert!(
            s.iter().any(|x| x.contains("mould check app.mould")),
            "{s:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

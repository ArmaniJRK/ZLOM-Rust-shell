//! Lokalna baza wiedzy i reguły odpowiedzi (PL/EN). Bez sieci, bez
//! modelu: dopasowanie fraz kluczowych po normalizacji (małe litery,
//! polskie znaki składane do ASCII). Użytkownik może dołożyć własny
//! lokalny plik wiedzy (`--knowledge-file`, linie `fraza => odpowiedź`).

use crate::config::Lang;
use std::io::Read;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    LocalKnowledge,
    KnowledgeFile,
    Ollama,
    Fallback,
}

impl Source {
    pub fn code(self) -> &'static str {
        match self {
            Source::LocalKnowledge => "local-knowledge",
            Source::KnowledgeFile => "knowledge-file",
            Source::Ollama => "ollama-localhost",
            Source::Fallback => "fallback",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub text: String,
    pub topic: Option<String>,
    pub score: usize,
    pub source: Source,
}

pub struct Entry {
    pub keys: &'static [&'static str],
    pub topic_pl: &'static str,
    pub topic_en: &'static str,
    pub answer_pl: &'static str,
    pub answer_en: &'static str,
}

const ENTRIES: &[Entry] = &[
    Entry {
        keys: &["czesc", "hej", "witaj", "hello", "hi there", "dzien dobry"],
        topic_pl: "powitanie", topic_en: "greeting",
        answer_pl: "Cześć. Jestem zlom-ai, lokalny asystent ZLOM. Działam offline: zapytaj o ZLOM, RDZA, COLA, MOULD, SWAPSRV, albo każ mi wyjaśnić komendę: zlom-ai explain command ls -la",
        answer_en: "Hello. I am zlom-ai, the local ZLOM assistant. I work offline: ask about ZLOM, RDZA, COLA, MOULD, SWAPSRV, or have me explain a command: zlom-ai explain command ls -la",
    },
    Entry {
        keys: &["kim jestes", "co umiesz", "co potrafisz", "who are you", "what can you do", "twoje mozliwosci"],
        topic_pl: "o zlom-ai", topic_en: "about zlom-ai",
        answer_pl: "zlom-ai to offline'owy asystent z lokalną bazą wiedzy i regułami (nie model językowy). Komendy: ask, chat, doctor, explain command, suggest, history, mould. Sieci nie używam, chyba że sam skonfigurujesz ollamę na localhost.",
        answer_en: "zlom-ai is an offline assistant with a local knowledge base and rules (not a language model). Commands: ask, chat, doctor, explain command, suggest, history, mould. I use no network unless you configure ollama on localhost yourself.",
    },
    Entry {
        keys: &["prywatnosc", "privacy", "telemetria", "telemetry", "czy wysylasz", "do you send", "sledzisz", "tracking"],
        topic_pl: "prywatność", topic_en: "privacy",
        answer_pl: "Prywatność: domyślnie zero sieci i zero telemetrii. Historia leży tylko lokalnie (~/.zlom-ai/history.rdza, prawa 0600, katalog 0700); wyłączysz ją opcją --no-history, a wyczyścisz komendą history clear. Jedyny możliwy ruch sieciowy to ollama na loopback, gdy jawnie ją skonfigurujesz (--ollama).",
        answer_en: "Privacy: no network and no telemetry by default. History lives only locally (~/.zlom-ai/history.rdza, mode 0600, directory 0700); disable it with --no-history, clear it with history clear. The only possible network traffic is ollama on loopback when you explicitly configure it (--ollama).",
    },
    Entry {
        keys: &["offline", "bez internetu", "bez sieci", "no network", "internet"],
        topic_pl: "offline", topic_en: "offline",
        answer_pl: "Tak, zlom-ai działa w pełni offline: odpowiedzi pochodzą z lokalnej bazy wiedzy i reguł. Opcjonalnie, tylko po Twojej konfiguracji, może pytać ollamę na localhost (127.0.0.1/localhost/::1); inne adresy są odrzucane przed połączeniem.",
        answer_en: "Yes, zlom-ai works fully offline: answers come from the local knowledge base and rules. Optionally, only after your configuration, it can ask ollama on localhost (127.0.0.1/localhost/::1); other addresses are rejected before connecting.",
    },
    Entry {
        keys: &["ollama", "lokalny model", "local model", "plik modelu", "model file", "gguf", "llm"],
        topic_pl: "ollama i model lokalny", topic_en: "ollama and local model",
        answer_pl: "Opcjonalna ollama: zlom-ai --ollama http://127.0.0.1:11434 --ollama-model NAZWA ask \"...\" (albo zmienne ZLOM_AI_OLLAMA i ZLOM_AI_OLLAMA_MODEL). Dozwolony tylko loopback. Sam plik modelu (--model-file model.gguf) program waliduje i raportuje w doctor, ale nie ma wbudowanego silnika inferencji — plik obsługuje Twoja lokalna ollama. Bez konfiguracji: czyste reguły lokalne.",
        answer_en: "Optional ollama: zlom-ai --ollama http://127.0.0.1:11434 --ollama-model NAME ask \"...\" (or ZLOM_AI_OLLAMA and ZLOM_AI_OLLAMA_MODEL). Loopback only. A model file itself (--model-file model.gguf) is validated and reported by doctor, but there is no built-in inference engine — your local ollama serves the file. Without configuration: pure local rules.",
    },
    Entry {
        keys: &["zlom shell", "powloka zlom", "czym jest zlom", "what is zlom", "zlom to", "o zlom"],
        topic_pl: "ZLOM", topic_en: "ZLOM",
        answer_pl: "ZLOM to powłoka (shell) w Ruście i cały ekosystem programów: Translations, RDZA (menedżer pakietów), COLA (builder), SWAPSRV (serwer modułów), MOULD (własny język) oraz programy zlom-* (db, edit, proc, dev, ai). Każdy program ma rdzeń Rust i rdzeń MOULD obok, -h i stronę man, dokumentację PL+EN.",
        answer_en: "ZLOM is a Rust shell and a whole ecosystem of programs: Translations, RDZA (package manager), COLA (builder), SWAPSRV (module server), MOULD (its own language) and the zlom-* programs (db, edit, proc, dev, ai). Every program has a Rust core with a MOULD core beside it, -h and a man page, PL+EN docs.",
    },
    Entry {
        keys: &["rdza", "menedzer pakietow", "package manager", "instalowac pakiet", "install package"],
        topic_pl: "RDZA", topic_en: "RDZA",
        answer_pl: "RDZA to menedżer pakietów ekosystemu ZLOM (osobny program od COLA). Pakiety mają format .rdza, indeks repozytorium pobiera rdza update, instalację robi rdza install NAZWA. COLA buduje pakiety, RDZA je instaluje — nie myl ich: cola to nie rdza cola.",
        answer_en: "RDZA is the ZLOM ecosystem package manager (a separate program from COLA). Packages use the .rdza format, rdza update fetches the repository index, rdza install NAME installs. COLA builds packages, RDZA installs them — do not confuse them: cola is not rdza cola.",
    },
    Entry {
        keys: &["cola", "builder", "budowac pakiet", "build package", "bez cargo", "without cargo"],
        topic_pl: "COLA", topic_en: "COLA",
        answer_pl: "COLA to builder ekosystemu ZLOM, osobny program wywoływany jako cola <akcja> (nigdy rdza cola). Buduje projekty Rust/MOULD bez zależności od cargo i TOML: manifestem jest Cargo.rdza, a wynikiem pakiet .rdza dla RDZA.",
        answer_en: "COLA is the ZLOM ecosystem builder, a separate program invoked as cola <action> (never rdza cola). It builds Rust/MOULD projects without depending on cargo and TOML: the manifest is Cargo.rdza and the output is a .rdza package for RDZA.",
    },
    Entry {
        keys: &["mould", "jezyk mould", "mouldc", "mould language"],
        topic_pl: "MOULD", topic_en: "MOULD",
        answer_pl: "MOULD to własny język programowania ekosystemu ZLOM (pliki .mould, kompilator mouldc). Każdy program ZLOM ma rdzeń MOULD obok rdzenia Rust; sprawdzisz go np. komendą: zlom-ai mould check plik.mould (też info/emit/run). Capability w MOULD deklaruje się w manifeście źródła.",
        answer_en: "MOULD is the ZLOM ecosystem's own programming language (.mould files, the mouldc compiler). Every ZLOM program has a MOULD core beside its Rust core; try: zlom-ai mould check file.mould (also info/emit/run). MOULD capabilities are declared in the source manifest.",
    },
    Entry {
        keys: &["swapsrv", "serwer modulow", "module server"],
        topic_pl: "SWAPSRV", topic_en: "SWAPSRV",
        answer_pl: "SWAPSRV to serwer modułów/artefaktów ekosystemu ZLOM (rdzeń Rust + rdzeń MOULD, zero zależności). Serwuje pakiety dla RDZA; transport HTTPS/Tor, tokeny i podpisy po stronie serwera. Szczegóły: swapsrv -h.",
        answer_en: "SWAPSRV is the ZLOM ecosystem module/artifact server (Rust core + MOULD core, zero dependencies). It serves packages for RDZA; HTTPS/Tor transport, tokens and signatures on the server side. Details: swapsrv -h.",
    },
    Entry {
        keys: &["translations", "translate", "tlumacz kod", "translate code", "translacje"],
        topic_pl: "Translations", topic_en: "Translations",
        answer_pl: "Translations tłumaczy kod między językami (Rust, Python, Kotlin, JavaScript, C, C++, Ruby i MOULD) przez wspólny IR: komenda translate oraz programy par, np. rust2py, py2mould. To też frontend rdzenia MOULD w programach ZLOM.",
        answer_en: "Translations translates code between languages (Rust, Python, Kotlin, JavaScript, C, C++, Ruby and MOULD) through a shared IR: the translate command and pair programs such as rust2py, py2mould. It is also the MOULD core frontend in ZLOM programs.",
    },
    Entry {
        keys: &["zlom-db", "baza danych", "database", "key-value"],
        topic_pl: "zlom-db", topic_en: "zlom-db",
        answer_pl: "zlom-db to lokalna baza danych ZLOM: key-value i tabele w przestrzeniach nazw aplikacji, config, rejestr usług, historia operacji. Jeden plik ~/.zlom-db/db.rdza (0600), transakcje z rollbackiem, eksport/import JSON. Np. zlom-db set kolor zielony; zlom-db get kolor.",
        answer_en: "zlom-db is the local ZLOM database: key-value and tables in application namespaces, config, service registry, operation history. One file ~/.zlom-db/db.rdza (0600), transactions with rollback, JSON export/import. E.g. zlom-db set color green; zlom-db get color.",
    },
    Entry {
        keys: &["zlom-edit", "edytor", "editor"],
        topic_pl: "zlom-edit", topic_en: "zlom-edit",
        answer_pl: "zlom-edit to terminalowy edytor ekosystemu ZLOM (rdzeń Rust + MOULD). Szczegóły składni i skrótów: zlom-edit -h oraz man zlom-edit.",
        answer_en: "zlom-edit is the ZLOM ecosystem terminal editor (Rust + MOULD cores). Syntax and shortcuts: zlom-edit -h and man zlom-edit.",
    },
    Entry {
        keys: &["zlom-proc", "procesy", "processes", "procfs"],
        topic_pl: "zlom-proc", topic_en: "zlom-proc",
        answer_pl: "zlom-proc pokazuje procesy i informacje systemowe (procfs) w ekosystemie ZLOM. Szczegóły: zlom-proc -h oraz man zlom-proc.",
        answer_en: "zlom-proc shows processes and system information (procfs) in the ZLOM ecosystem. Details: zlom-proc -h and man zlom-proc.",
    },
    Entry {
        keys: &["zlom-dev", "narzedzia deweloperskie", "dev tools"],
        topic_pl: "zlom-dev", topic_en: "zlom-dev",
        answer_pl: "zlom-dev to narzędzia deweloperskie ekosystemu ZLOM: projekty i uruchamianie zadań (runner). Szczegóły: zlom-dev -h oraz man zlom-dev.",
        answer_en: "zlom-dev is the ZLOM ecosystem developer tooling: projects and a task runner. Details: zlom-dev -h and man zlom-dev.",
    },
    Entry {
        keys: &["cx80", "czym jest cx80", "what is cx80", "jezyk x8", "x8 language", "pakiet cx80", "wszystkie jezyki", "all languages", "straznik cx80", "guard cx80"],
        topic_pl: "CX80", topic_en: "CX80",
        answer_pl: "CX80 to język x8: kuma wszystko, pisze wszystko. Jeden program ze składnią wymieszaną między 8 językami (rust, mould, python, kotlin, node, c, cpp, ruby) i jedną przestrzenią nazw: zmienna z Pythona działa w linii Rusta/MOULD/Ruby, funkcja z jednej składni wywoływana inną. Pakiet Cx80.rdza albo plik .cx80, komendy cx80 init/check/run/emit/syntax/pack. Ja, zlom-ai, jestem jego strażnikiem: cx80 check audytuje capability i konsultuje ze mną znaleziska, a --require-ai blokuje pakiet, gdy mnie nie ma. Skrypty język2język Translations zostają bez zmian.",
        answer_en: "CX80 is the x8 language: gets everything, writes everything. One program with syntax mixed between 8 languages (rust, mould, python, kotlin, node, c, cpp, ruby) and one namespace: a Python variable works in a Rust/MOULD/Ruby line, a function from one syntax is callable from another. Cx80.rdza package or .cx80 file, commands cx80 init/check/run/emit/syntax/pack. I, zlom-ai, am its guardian: cx80 check audits capabilities and consults findings with me, and --require-ai blocks the package when I am absent. The Translations language2language scripts stay unchanged.",
    },
    Entry {
        keys: &["doctor", "diagnostyka", "diagnoza", "nie dziala", "not working", "sprawdz konfiguracje"],
        topic_pl: "doctor", topic_en: "doctor",
        answer_pl: "zlom-ai doctor sprawdza lokalnie: brak sieci domyślnie, konfigurację ollamy (tylko loopback), plik modelu, plik wiedzy, prawa historii (0600) i rdzeń MOULD. Z opcją --probe dodatkowo pyta skonfigurowaną ollamę na localhost o /api/tags. Nic nie wysyła na zewnątrz.",
        answer_en: "zlom-ai doctor checks locally: no network by default, ollama configuration (loopback only), model file, knowledge file, history permissions (0600) and the MOULD core. With --probe it also asks the configured localhost ollama for /api/tags. It sends nothing outside.",
    },
    Entry {
        keys: &["wyjasnij komende", "explain command", "co robi komenda", "what does this command"],
        topic_pl: "explain command", topic_en: "explain command",
        answer_pl: "Użyj: zlom-ai explain command KOMENDA... — rozbiję ją na program, flagi, argumenty, potoki i przekierowania oraz ostrzegę przed groźnymi wzorcami (rm -rf, curl | sh, dd, mkfs, chmod 777, git push --force).",
        answer_en: "Use: zlom-ai explain command COMMAND... — I will break it into program, flags, arguments, pipes and redirections and warn about dangerous patterns (rm -rf, curl | sh, dd, mkfs, chmod 777, git push --force).",
    },
    Entry {
        keys: &["suggest", "podpowiedz", "co dalej", "what next", "nastepny krok", "next step"],
        topic_pl: "suggest", topic_en: "suggest",
        answer_pl: "zlom-ai suggest [kontekst...] podpowiada następne komendy: z kontekstu (np. komunikat błędu) i z markerów bieżącego katalogu (Cargo.toml, Cargo.rdza, .git, pliki .mould). Np. zlom-ai suggest \"permission denied\".",
        answer_en: "zlom-ai suggest [context...] suggests next commands: from the context (e.g. an error message) and from current-directory markers (Cargo.toml, Cargo.rdza, .git, .mould files). E.g. zlom-ai suggest \"permission denied\".",
    },
    Entry {
        keys: &["historia", "history", "wyczysc historie", "clear history"],
        topic_pl: "historia", topic_en: "history",
        answer_pl: "Historia pytań leży lokalnie w ~/.zlom-ai/history.rdza (0600, katalog 0700, ostatnie 1000 wpisów). zlom-ai history [ile] pokazuje, history clear kasuje, --no-history wyłącza zapisywanie. Nic nie wychodzi z urządzenia.",
        answer_en: "Question history lives locally in ~/.zlom-ai/history.rdza (0600, directory 0700, last 1000 entries). zlom-ai history [count] shows it, history clear deletes it, --no-history disables recording. Nothing leaves the device.",
    },
    Entry {
        keys: &["cargo test", "testy rust", "run tests", "uruchomic testy"],
        topic_pl: "cargo test", topic_en: "cargo test",
        answer_pl: "W katalogu programu: cargo test (testy jednostkowe i integracyjne), cargo build --release buduje binarkę. W ekosystemie ZLOM docelowo buduje COLA z manifestu Cargo.rdza, a cargo służy do weryfikacji.",
        answer_en: "In the program directory: cargo test (unit and integration tests), cargo build --release builds the binary. In the ZLOM ecosystem COLA ultimately builds from the Cargo.rdza manifest; cargo is used for verification.",
    },
    Entry {
        keys: &["git push", "git commit", "git status", "wypchnac", "commitowac"],
        topic_pl: "git", topic_en: "git",
        answer_pl: "Bezpieczna kolejność: git status -sb, git diff, git add PLIKI (jawna lista, bez zgadywania), git commit -m \"opis\", git push. Przed pushem sprawdź gałąź i remote: git remote -v. Unikaj git push --force na współdzielonych gałęziach.",
        answer_en: "Safe order: git status -sb, git diff, git add FILES (explicit list, no guessing), git commit -m \"description\", git push. Before pushing check branch and remote: git remote -v. Avoid git push --force on shared branches.",
    },
    Entry {
        keys: &["termux", "telefon", "phone", "android"],
        topic_pl: "Termux/Android", topic_en: "Termux/Android",
        answer_pl: "Programy ZLOM celują w Android/Termux i Linux (Windows/macOS tylko sprawdzane kompilacją). W Termux instaluj pakiety przez pkg, buduj cargo/cola jak na Linuksie, a binarki trzymaj w $PREFIX/bin albo ~/bin w PATH.",
        answer_en: "ZLOM programs target Android/Termux and Linux (Windows/macOS are compile-checked only). In Termux install packages with pkg, build with cargo/cola as on Linux, and keep binaries in $PREFIX/bin or ~/bin on PATH.",
    },
    Entry {
        keys: &["rm -rf", "usunac pliki", "delete files", "kasowanie"],
        topic_pl: "bezpieczne usuwanie", topic_en: "safe deletion",
        answer_pl: "Ostrożnie: rm -rf kasuje rekurencyjnie bez kosza i bez pytania. Najpierw ls celu, potem rm -ri albo przenieś do katalogu-kosza. Nigdy rm -rf / ani na zmiennej, która może być pusta (rm -rf \"$DIR\"/ przy pustym DIR kasuje korzeń).",
        answer_en: "Careful: rm -rf deletes recursively with no trash and no prompt. First ls the target, then rm -ri or move it to a trash directory. Never rm -rf / or on a variable that may be empty (rm -rf \"$DIR\"/ with empty DIR deletes the root).",
    },
    Entry {
        keys: &["permission denied", "brak uprawnien", "odmowa dostepu"],
        topic_pl: "permission denied", topic_en: "permission denied",
        answer_pl: "Permission denied: sprawdź właściciela i prawa (ls -l PLIK), czy plik jest wykonywalny (chmod +x PLIK), i czy katalog nadrzędny daje x. Nie lecz tego chmod 777 — nadaj tylko potrzebne prawo właściwemu użytkownikowi.",
        answer_en: "Permission denied: check owner and permissions (ls -l FILE), whether the file is executable (chmod +x FILE), and whether the parent directory grants x. Do not cure it with chmod 777 — grant only the needed permission to the right user.",
    },
    Entry {
        keys: &["command not found", "nie znaleziono komendy", "brak komendy"],
        topic_pl: "command not found", topic_en: "command not found",
        answer_pl: "Command not found: program nie jest zainstalowany albo nie ma go w PATH. Sprawdź: command -v NAZWA, echo $PATH, ls ~/bin. W Termux doinstaluj przez pkg install; własną binarkę skopiuj do katalogu z PATH i nadaj chmod +x.",
        answer_en: "Command not found: the program is not installed or not on PATH. Check: command -v NAME, echo $PATH, ls ~/bin. In Termux install with pkg install; copy your own binary into a PATH directory and chmod +x it.",
    },
    Entry {
        keys: &["dziekuje", "thanks", "thank you", "dzieki"],
        topic_pl: "podziękowanie", topic_en: "thanks",
        answer_pl: "Nie ma za co. Jak coś jeszcze z ekosystemu ZLOM — pytaj, wszystko zostaje na tym urządzeniu.",
        answer_en: "You are welcome. Anything else about the ZLOM ecosystem — ask away, everything stays on this device.",
    },
];

pub fn entries() -> &'static [Entry] {
    ENTRIES
}

/// Składa tekst do porównań: małe litery, polskie znaki -> ASCII,
/// interpunkcja -> spacje, zwinięte białe znaki.
pub fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let c = match c {
            'ą' | 'Ą' => 'a',
            'ć' | 'Ć' => 'c',
            'ę' | 'Ę' => 'e',
            'ł' | 'Ł' => 'l',
            'ń' | 'Ń' => 'n',
            'ó' | 'Ó' => 'o',
            'ś' | 'Ś' => 's',
            'ź' | 'Ź' | 'ż' | 'Ż' => 'z',
            c => c,
        };
        if c.is_alphanumeric() || c == '-' || c == '_' {
            out.extend(c.to_lowercase());
        } else {
            out.push(' ');
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn score_keys(question_norm: &str, keys: &[&str]) -> usize {
    let padded = format!(" {question_norm} ");
    let mut score = 0;
    for key in keys {
        let key_norm = normalize(key);
        if key_norm.is_empty() {
            continue;
        }
        if padded.contains(&format!(" {key_norm} ")) {
            // Dłuższa fraza = silniejszy sygnał.
            score += 2 + key_norm.split_whitespace().count();
        } else if key_norm.len() >= 4 && question_norm.contains(&key_norm) {
            score += 1;
        }
    }
    score
}

/// Wpis z lokalnego pliku wiedzy użytkownika.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtraEntry {
    pub key: String,
    pub answer: String,
}

const MAX_KNOWLEDGE_FILE: u64 = 1024 * 1024;
const MAX_EXTRA_ENTRIES: usize = 1000;

/// Format pliku wiedzy: linie `fraza => odpowiedź`, `#` = komentarz.
/// Limit 1 MiB i 1000 wpisów; zła linia = błąd z numerem linii.
pub fn load_knowledge_file(path: &Path) -> Result<Vec<ExtraEntry>, String> {
    let meta =
        std::fs::metadata(path).map_err(|e| format!("plik wiedzy {}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!(
            "plik wiedzy {}: nie jest zwykłym plikiem",
            path.display()
        ));
    }
    if meta.len() > MAX_KNOWLEDGE_FILE {
        return Err(format!(
            "plik wiedzy {}: za duży (limit 1 MiB)",
            path.display()
        ));
    }
    let mut text = String::new();
    std::fs::File::open(path)
        .map_err(|e| format!("plik wiedzy {}: {e}", path.display()))?
        .take(MAX_KNOWLEDGE_FILE + 1)
        .read_to_string(&mut text)
        .map_err(|e| format!("plik wiedzy {}: {e}", path.display()))?;
    parse_knowledge(&text)
}

pub fn parse_knowledge(text: &str) -> Result<Vec<ExtraEntry>, String> {
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, answer) = line
            .split_once("=>")
            .ok_or_else(|| format!("plik wiedzy, linia {}: brak '=>'", i + 1))?;
        let (key, answer) = (key.trim(), answer.trim());
        if key.is_empty() || answer.is_empty() {
            return Err(format!(
                "plik wiedzy, linia {}: pusta fraza albo odpowiedź",
                i + 1
            ));
        }
        out.push(ExtraEntry {
            key: key.to_string(),
            answer: answer.to_string(),
        });
        if out.len() > MAX_EXTRA_ENTRIES {
            return Err("plik wiedzy: za dużo wpisów (limit 1000)".into());
        }
    }
    Ok(out)
}

/// Odpowiada z lokalnej wiedzy. Wpisy użytkownika mają pierwszeństwo
/// przy remisie. Brak dopasowania = uczciwy fallback z podpowiedziami
/// tematów, bez udawania modelu językowego.
pub fn ask(question: &str, lang: Lang, extra: &[ExtraEntry]) -> Answer {
    let q = normalize(question);

    let mut best_extra: Option<(&ExtraEntry, usize)> = None;
    for e in extra {
        let s = score_keys(&q, &[e.key.as_str()]);
        if s > 0 && best_extra.map(|(_, bs)| s > bs).unwrap_or(true) {
            best_extra = Some((e, s));
        }
    }
    let mut best: Option<(&Entry, usize)> = None;
    for e in ENTRIES {
        let s = score_keys(&q, e.keys);
        if s > 0 && best.map(|(_, bs)| s > bs).unwrap_or(true) {
            best = Some((e, s));
        }
    }

    if let Some((e, s)) = best_extra {
        if best.map(|(_, bs)| s >= bs).unwrap_or(true) {
            return Answer {
                text: e.answer.clone(),
                topic: Some(e.key.clone()),
                score: s,
                source: Source::KnowledgeFile,
            };
        }
    }
    if let Some((e, s)) = best {
        return Answer {
            text: match lang {
                Lang::Pl => e.answer_pl.to_string(),
                Lang::En => e.answer_en.to_string(),
            },
            topic: Some(match lang {
                Lang::Pl => e.topic_pl.to_string(),
                Lang::En => e.topic_en.to_string(),
            }),
            score: s,
            source: Source::LocalKnowledge,
        };
    }

    let topics = similar_topics(&q, lang);
    let text = match lang {
        Lang::Pl => {
            let mut t = "Nie mam tego w lokalnej bazie wiedzy (działam na regułach, nie jestem modelem językowym i nie mam sieci).".to_string();
            if !topics.is_empty() {
                t.push_str(&format!(" Najbliższe tematy: {}.", topics.join(", ")));
            }
            t.push_str(" Spróbuj: zlom-ai suggest, zlom-ai explain command KOMENDA, albo dołóż własny wpis przez --knowledge-file. Pełniejsze odpowiedzi da opcjonalna ollama na localhost (--ollama).");
            t
        }
        Lang::En => {
            let mut t = "That is not in my local knowledge base (I run on rules, I am not a language model and I have no network).".to_string();
            if !topics.is_empty() {
                t.push_str(&format!(" Closest topics: {}.", topics.join(", ")));
            }
            t.push_str(" Try: zlom-ai suggest, zlom-ai explain command COMMAND, or add your own entry via --knowledge-file. Fuller answers come from the optional localhost ollama (--ollama).");
            t
        }
    };
    Answer {
        text,
        topic: None,
        score: 0,
        source: Source::Fallback,
    }
}

fn similar_topics(question_norm: &str, lang: Lang) -> Vec<String> {
    let q_tokens: Vec<&str> = question_norm
        .split_whitespace()
        .filter(|t| t.len() >= 3)
        .collect();
    let mut scored: Vec<(usize, String)> = ENTRIES
        .iter()
        .map(|e| {
            let mut s = 0;
            for key in e.keys {
                for tok in normalize(key).split_whitespace() {
                    if q_tokens
                        .iter()
                        .any(|q| *q == tok || q.starts_with(tok) || tok.starts_with(q))
                    {
                        s += 1;
                    }
                }
            }
            (
                s,
                match lang {
                    Lang::Pl => e.topic_pl.to_string(),
                    Lang::En => e.topic_en.to_string(),
                },
            )
        })
        .filter(|(s, _)| *s > 0)
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    scored.dedup_by(|a, b| a.1 == b.1);
    scored.into_iter().take(3).map(|(_, t)| t).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_folds_polish() {
        assert_eq!(normalize("Cześć, ŁÓDŹ!"), "czesc lodz");
        assert_eq!(normalize("  rm -rf /  "), "rm -rf");
    }

    #[test]
    fn ask_local_knowledge_pl_en() {
        let a = ask("czym jest RDZA?", Lang::Pl, &[]);
        assert_eq!(a.source, Source::LocalKnowledge);
        assert!(a.text.contains("menedżer pakietów"), "{}", a.text);
        let b = ask("what is COLA?", Lang::En, &[]);
        assert!(b.text.contains("builder"), "{}", b.text);
        assert!(!b.text.contains("nigdy"), "{}", b.text);
    }

    #[test]
    fn ask_cx80_topic() {
        let a = ask("czym jest CX80?", Lang::Pl, &[]);
        assert_eq!(a.topic.as_deref(), Some("CX80"), "{}", a.text);
        assert!(a.text.contains("język x8"), "{}", a.text);
        assert!(a.text.contains("strażnikiem"), "{}", a.text);
        let b = ask("what is CX80?", Lang::En, &[]);
        assert_eq!(b.topic.as_deref(), Some("CX80"), "{}", b.text);
        assert!(b.text.contains("x8 language"), "{}", b.text);
    }

    #[test]
    fn ask_fallback_is_honest() {
        let a = ask("jaka jest stolica Mongolii?", Lang::Pl, &[]);
        assert_eq!(a.source, Source::Fallback);
        assert!(a.text.contains("nie jestem modelem"), "{}", a.text);
    }

    #[test]
    fn extra_knowledge_wins_and_parses() {
        let extra = parse_knowledge("# komentarz\nulubiony kolor => zielony\n").unwrap();
        let a = ask("jaki jest ulubiony kolor?", Lang::Pl, &extra);
        assert_eq!(a.source, Source::KnowledgeFile);
        assert_eq!(a.text, "zielony");
        assert!(parse_knowledge("bez strzalki").is_err());
    }
}

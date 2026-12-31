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
    Learned,
    LocalIndex,
    Fallback,
}

impl Source {
    pub fn code(self) -> &'static str {
        match self {
            Source::LocalKnowledge => "local-knowledge",
            Source::KnowledgeFile => "knowledge-file",
            Source::Ollama => "ollama-localhost",
            Source::Learned => "learned",
            Source::LocalIndex => "local-index",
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
        answer_pl: "zlom-ai to offline'owy asystent z lokalną bazą wiedzy i regułami (nie model językowy). Komendy: ask, chat, doctor, explain command, suggest, history, mould, test, fix, learn. Sieci nie używam, chyba że sam skonfigurujesz ollamę na localhost.",
        answer_en: "zlom-ai is an offline assistant with a local knowledge base and rules (not a language model). Commands: ask, chat, doctor, explain command, suggest, history, mould, test, fix, learn. I use no network unless you configure ollama on localhost yourself.",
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
        keys: &["cx80", "czym jest cx80", "what is cx80", "jezyk x8", "x8 language", "jezyk x11", "x11 language", "cx80 go", "cx80 java", "cx80 php", "pakiet cx80", "wszystkie jezyki", "all languages", "straznik cx80", "guard cx80"],
        topic_pl: "CX80", topic_en: "CX80",
        answer_pl: "CX80 to język x11: kuma wszystko, pisze wszystko (nazwa CX80 zostaje, od 0.3.0 w środku 11 rdzeni). Jeden program ze składnią wymieszaną między 11 językami (rust, mould, python, kotlin, node, c, cpp, ruby, go, java, php) i jedną przestrzenią nazw: zmienna z Pythona działa w linii Rusta/MOULD/Ruby, funkcja z jednej składni wywoływana inną. Pakiet Cx80.rdza albo plik .cx80, komendy cx80 init/check/run/emit/syntax/pack. Ja, zlom-ai, jestem jego strażnikiem: cx80 check audytuje capability i konsultuje ze mną znaleziska, a --require-ai blokuje pakiet, gdy mnie nie ma. Skrypty język2język Translations zostają bez zmian.",
        answer_en: "CX80 is the x11 language: gets everything, writes everything (the CX80 name stays, 11 cores inside since 0.3.0). One program with syntax mixed between 11 languages (rust, mould, python, kotlin, node, c, cpp, ruby, go, java, php) and one namespace: a Python variable works in a Rust/MOULD/Ruby line, a function from one syntax is callable from another. Cx80.rdza package or .cx80 file, commands cx80 init/check/run/emit/syntax/pack. I, zlom-ai, am its guardian: cx80 check audits capabilities and consults findings with me, and --require-ai blocks the package when I am absent. The Translations language2language scripts stay unchanged.",
    },
    Entry {
        keys: &["zlom-clover", "clover", "gra slotowa", "slot game", "automat demo", "hold and win", "koniczynki gra"],
        topic_pl: "zlom-clover", topic_en: "zlom-clover",
        answer_pl: "zlom-clover to automat demo 5x3 w terminalu (25 linii, WILD/WILD x2, koniczynki +3 darmowe spiny, HOLD AND WIN z kulami i jackpotami demo). Wyłącznie wirtualne kredyty, zero prawdziwych pieniędzy. Gra: zlom-clover (alias clover), jeden spin: zlom-clover spin, symulacja RTP offline: zlom-clover sim --spins 10000, zasady: zlom-clover rules.",
        answer_en: "zlom-clover is a demo slot 5x3 in the terminal (25 lines, WILD/WILD x2, clovers +3 free spins, HOLD AND WIN with balls and demo jackpots). Virtual credits only, no real money. Play: zlom-clover (alias clover), one spin: zlom-clover spin, offline RTP simulation: zlom-clover sim --spins 10000, rules: zlom-clover rules.",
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
        keys: &["testy offline", "offline tests", "testowanie offline", "jak testowac", "how to test", "moduly testowe", "test modules", "aplikacje testowe", "test apps"],
        topic_pl: "testy offline", topic_en: "offline tests",
        answer_pl: "Testy offline: zlom-ai test modules listuje moduły ekosystemu, test run <modul> i test all uruchamiają je bez sieci (CARGO_NET_OFFLINE=true, --offline; cola test, gdy cola jest dostępna i projekt ma Cargo.rdza), test [sciezka] testuje dowolny projekt, a test apps/app NAZWA ćwiczy na aplikacjach testowych (buggy-rust, mould-ok, cx80-mix, clamav-smoke, audit-smoke, wazuh-smoke, opendkim-smoke, meth-smoke, translations-smoke) w kopii roboczej. Raport ląduje w ~/.zlom-ai/tests/, ostatni pokazuje test report. Offline znaczy bez sieci: zależności muszą już być w cache.",
        answer_en: "Offline tests: zlom-ai test modules lists ecosystem modules, test run <module> and test all run them with no network (CARGO_NET_OFFLINE=true, --offline; cola test when cola is available and the project has Cargo.rdza), test [path] tests any project, and test apps/app NAME practises on test apps (buggy-rust, mould-ok, cx80-mix, clamav-smoke, audit-smoke, wazuh-smoke, opendkim-smoke, meth-smoke, translations-smoke) in a work copy. Reports land in ~/.zlom-ai/tests/, test report shows the last one. Offline means no network: dependencies must already be in the cache.",
    },
    Entry {
        keys: &["poprawianie kodu", "popraw kod", "fix code", "code fixing", "zlom-ai fix", "napraw kod", "fixer"],
        topic_pl: "poprawianie kodu", topic_en: "code fixing",
        answer_pl: "Poprawianie kodu: zlom-ai fix [sciezka] domyślnie robi dry-run (plan i diff, nic nie pisze), zapis dopiero z --apply i zawsze z backupem do ~/.zlom-ai/fix-backups/. Reguły offline: diagnostyki rustc (brak mut/średnika, println bez !, = zamiast ==, literówka, nieużywane importy/zmienne), MOULD () -> [], cargo fmt, opcjonalnie clippy --fix przez --only clippy. Pętla test fix robi test->poprawka->retest. To reguły, nie model: logiki biznesowej nie wymyślę.",
        answer_en: "Code fixing: zlom-ai fix [path] is a dry-run by default (plan and diff, writes nothing); writing only with --apply and always with a backup in ~/.zlom-ai/fix-backups/. Offline rules: rustc diagnostics (missing mut/semicolon, println without !, = instead of ==, typos, unused imports/variables), MOULD () -> [], cargo fmt, optionally clippy --fix via --only clippy. The test fix loop does test->fix->retest. These are rules, not a model: I will not invent business logic.",
    },
    Entry {
        keys: &["samonauka", "self-learning", "self learning", "uczenie sie", "learn teach", "naucz sie", "indeks wiedzy", "knowledge index"],
        topic_pl: "samonauka", topic_en: "self-learning",
        answer_pl: "Samonauka offline: uczę się na lokalnych doświadczeniach, nie trenuję modelu językowego. Pamięć epizodów test/fix i feedbacku w ~/.zlom-ai/learning/ (0600, sekrety redagowane), wagi reguł ze skutecznością (sukces +, porażka -, wygładzanie Laplace'a), indeks BM25 z repo (learn index), wpisy od Ciebie (learn teach \"fraza => odpowiedź\", learn forget), kolejka niewiadomych (learn unknown) i statystyki (learn stats). Samonauka zmienia kolejność propozycji poprawek, ale nigdy nie omija zgody: zapis kodu dalej wymaga --apply.",
        answer_en: "Offline self-learning: I learn from local experience, I do not train a language model. Episode memory of test/fix and feedback in ~/.zlom-ai/learning/ (0600, secrets redacted), rule weights with effectiveness (success +, failure -, Laplace smoothing), a BM25 index of the repo (learn index), entries from you (learn teach \"phrase => answer\", learn forget), an unknown queue (learn unknown) and statistics (learn stats). Self-learning changes the order of fix proposals but never bypasses consent: writing code still requires --apply.",
    },
    Entry {
        keys: &["clamav", "antywirus", "antivirus", "wirus", "virus", "skan antywirusowy", "eicar", "kwarantanna", "quarantine", "freshclam"],
        topic_pl: "ClamAV", topic_en: "ClamAV",
        answer_pl: "ClamAV w zlom-ai: zlom-ai test clamav [sciezka] skanuje offline lokalną bazą sygnatur (alias antywirus), domyślnie tylko raport, kwarantanna dopiero świadomie przez --quarantine KATALOG. Bez clamscan werdykt SKIP z podpowiedzią instalacji (Termux: pkg install clamav; Debian: apt install clamav). Bazy zlom-ai NIE aktualizuje — freshclam robisz ręcznie raz online, potem skan działa offline. Kody: OK=0, INFECTED=1, ERROR=2, SKIP=3.",
        answer_en: "ClamAV in zlom-ai: zlom-ai test clamav [path] scans offline with the local signature database (alias antywirus), report-only by default, quarantine only explicitly via --quarantine DIR. Without clamscan the verdict is SKIP with an install hint (Termux: pkg install clamav; Debian: apt install clamav). zlom-ai never updates the database — you run freshclam manually once online, then scans work offline. Codes: OK=0, INFECTED=1, ERROR=2, SKIP=3.",
    },
    Entry {
        keys: &["auditd", "linux audit", "auditctl", "ausearch", "aureport"],
        topic_pl: "auditd", topic_en: "auditd",
        answer_pl: "auditd (Linux Audit) w zlom-ai: zlom-ai test auditd pokazuje status (enabled/pid/backlog/lost), reguły i podsumowanie zdarzeń z ausearch/aureport, tylko do odczytu, offline. Anomalie: nieudane logowania, exec z /tmp, zmiany /etc/passwd|shadow|sudoers, wyłączony audit (enabled 0) jako WARN. test auditd rules pokazuje proponowane reguły ZLOM jako tekst; zastosowanie tylko rules --apply z backupem. Brak narzędzi albo uprawnień (logi zwykle wymagają roota) to SKIP; na Termuxie bez roota auditd praktycznie niedostępny.",
        answer_en: "auditd (Linux Audit) in zlom-ai: zlom-ai test auditd shows status (enabled/pid/backlog/lost), rules and an event summary from ausearch/aureport, read-only, offline. Anomalies: failed logins, exec from /tmp, /etc/passwd|shadow|sudoers changes, disabled audit (enabled 0) as WARN. test auditd rules shows proposed ZLOM rules as text; applying only via rules --apply with a backup. Missing tools or permissions (logs usually need root) mean SKIP; on Termux without root auditd is practically unavailable.",
    },
    Entry {
        keys: &["wazuh", "siem", "xdr", "ossec", "alerty wazuh", "wazuh agent", "wazuh manager"],
        topic_pl: "Wazuh", topic_en: "Wazuh",
        answer_pl: "Wazuh (SIEM/XDR) w zlom-ai: zlom-ai test wazuh czyta tylko lokalne pliki/komendy agenta albo managera offline — status usług, etc/ossec.conf (sekcje, host managera), alerts.json (poziomy, grupy FIM/SCA/vulnerability/authentication, top reguły), bez Wazuh API, dashboardu i sieci. Kluczy etc/client.keys nigdy nie czyta. test wazuh rules pokazuje proponowane reguły XML dla ZLOM/CX80/ClamAV/auditd jako dry-run; --apply z backupem, restart usług nigdy automatycznie. Bez instalacji SKIP; na Termuxie Wazuh praktycznie niedostępny.",
        answer_en: "Wazuh (SIEM/XDR) in zlom-ai: zlom-ai test wazuh reads only local agent/manager files and commands offline — service status, etc/ossec.conf (sections, manager host), alerts.json (levels, FIM/SCA/vulnerability/authentication groups, top rules), no Wazuh API, dashboard or network. It never reads etc/client.keys. test wazuh rules shows proposed XML rules for ZLOM/CX80/ClamAV/auditd as a dry-run; --apply with a backup, service restart never automatic. Without an installation it is SKIP; on Termux Wazuh is practically unavailable.",
    },
    Entry {
        keys: &["opendkim", "opendkm", "dkim", "podpisywanie poczty", "mail signing", "selektor dkim", "dkim selector", "spf", "dmarc"],
        topic_pl: "OpenDKIM", topic_en: "OpenDKIM",
        answer_pl: "OpenDKIM podpisuje i weryfikuje pocztę DKIM jako milter przy MTA (założenie: „OpenDKM” = OpenDKIM). zlom-ai test opendkim sprawdza offline konfigurację /etc/opendkim.conf (Mode sv, Socket, KeyTable/SigningTable/TrustedHosts), prawa kluczy prywatnych tylko po metadanych (treści nigdy nie czyta) i format nagłówka DKIM-Signature z --message. Rekord DNS selektora (mail._domainkey.domena, TXT z kluczem publicznym) sprawdza dopiero jawne --dns przez opendkim-testkey. Obok DKIM ustaw SPF i DMARC. test opendkim config pokazuje proponowaną konfigurację dry-run; kluczy zlom-ai nie generuje.",
        answer_en: "OpenDKIM signs and verifies DKIM mail as a milter beside the MTA (assumption: \"OpenDKM\" = OpenDKIM). zlom-ai test opendkim checks /etc/opendkim.conf offline (Mode sv, Socket, KeyTable/SigningTable/TrustedHosts), private-key permissions by metadata only (contents never read) and the DKIM-Signature header format via --message. The selector DNS record (mail._domainkey.domain, TXT with the public key) is checked only with explicit --dns via opendkim-testkey. Set SPF and DMARC beside DKIM. test opendkim config shows a proposed configuration dry-run; zlom-ai never generates keys.",
    },
    Entry {
        keys: &["meth", "metadata binarek", "binary metadata", "entropia binarki", "symtab", "hardening elf", "pie nx relro", "rdza meth"],
        topic_pl: "meth", topic_en: "meth",
        answer_pl: "Meth w zlom-ai: zlom-ai test meth [sciezka] analizuje metadata binarek ELF/PE/APK offline (alias meth), bez ścieżki binarki ekosystemu z PATH/cache/indexu SWAPSRV. Preferuje rdza meth analyze --json, bez RDZY wbudowany parser; raport mówi, której drogi użyto. Ustalenia heurystyczne: entropia sekcji > 7,2 (możliwe pakowanie), .symtab/.strtab w binarce (strip), brak PIE/NX/RELRO, importy sieciowe/krypto niedeklarowane w capabilities indexu, rozszerzenie niezgodne z typem, zmiana SHA-256 od poprzedniego audytu. Meth jest 5. modułem bezpieczeństwa w audit security/all i harmonogramie. Tylko metadata i heurystyki, bez sygnatur payloadów — ustalenia to wskazówki, nie dowód. Kody: OK=0, WARN=1, ERROR=2, SKIP=3.",
        answer_en: "Meth in zlom-ai: zlom-ai test meth [path] analyzes ELF/PE/APK binary metadata offline (alias meth), without a path the ecosystem binaries from PATH/cache/the SWAPSRV index. It prefers rdza meth analyze --json, without RDZA a built-in parser; the report says which path was used. Heuristic findings: section entropy > 7.2 (possibly packed), .symtab/.strtab in the binary (strip), missing PIE/NX/RELRO, network/crypto imports not declared in index capabilities, extension not matching the type, SHA-256 change since the previous audit. Meth is the 5th security module in audit security/all and the schedule. Metadata and heuristics only, no payload signatures — findings are hints, not proof. Codes: OK=0, WARN=1, ERROR=2, SKIP=3.",
    },
    Entry {
        keys: &["audyt", "audit", "aplikacja audytujaca", "audit app", "zlom-ai audit", "trend audytu"],
        topic_pl: "audyt ekosystemu", topic_en: "ecosystem audit",
        answer_pl: "Aplikacja audytująca: zlom-ai audit all (alias audyt) robi jeden łączny audyt 12 programów ekosystemu i modułów bezpieczeństwa ClamAV/auditd/Wazuh/OpenDKIM/meth, z werdyktem łącznym, listą WARN/CRITICAL/INFECTED/SKIP i trendem względem poprzedniego audytu. audit security = tylko bezpieczeństwo, audit modules = tylko programy. SKIP (brak narzędzia, np. auditd na Termuxie) nie jest porażką, ale jest liczony. Historia w ~/.zlom-ai/audits/ (0600): audit report pokazuje ostatni, audit history listę. Lista programów pochodzi z indexu SWAPSRV, gdy serwer działa; bez serwera lista wbudowana. Kody: OK=0, WARN=1, FAIL=2, CRITICAL=3.",
        answer_en: "Auditing app: zlom-ai audit all (alias audyt) runs one combined audit of the 12 ecosystem programs plus the ClamAV/auditd/Wazuh/OpenDKIM/meth security modules, with a combined verdict, a WARN/CRITICAL/INFECTED/SKIP list and a trend vs the previous audit. audit security = security only, audit modules = programs only. SKIP (missing tool, e.g. auditd on Termux) is not a failure but is counted. History in ~/.zlom-ai/audits/ (0600): audit report shows the last one, audit history lists them. The program list comes from the SWAPSRV index when the server runs; otherwise the built-in list. Codes: OK=0, WARN=1, FAIL=2, CRITICAL=3.",
    },
    Entry {
        keys: &["harmonogram", "schedule", "audit schedule", "testowanie co jakis czas", "periodic testing", "audit daemon", "cron audytu"],
        topic_pl: "harmonogram audytu", topic_en: "audit schedule",
        answer_pl: "Testowanie co jakiś czas: harmonogram jest domyślnie WYŁĄCZONY i włączasz go świadomie: zlom-ai audit schedule --every 6h|12h|daily|weekly [--modules all|security|lista] [--notify] pokazuje dry-run, --apply instaluje wpis (najpierw ZLOM cron, inaczej systemd user timer, inaczej daemon). audit schedule status|off pokazuje i wyłącza. Bez cron/systemd działa zlom-ai audit daemon [--once] — pętla w tle z lockiem jednej instancji; pominięte biegi są wykrywane i raportowane, powiadomienia tylko opt-in --notify i tylko przy porażce albo zmianie werdyktu. Na Termuxie daemon działa tylko, gdy proces żyje (Android może go ubić).",
        answer_en: "Periodic testing: the schedule is OFF by default and you enable it explicitly: zlom-ai audit schedule --every 6h|12h|daily|weekly [--modules all|security|list] [--notify] shows a dry-run, --apply installs the entry (ZLOM cron first, otherwise a systemd user timer, otherwise the daemon). audit schedule status|off shows and disables it. Without cron/systemd, zlom-ai audit daemon [--once] is a background loop with a single-instance lock; missed runs are detected and reported, notifications are opt-in --notify and only on failure or a verdict change. On Termux the daemon works only while the process lives (Android may kill it).",
    },
    Entry {
        keys: &["swapsrv autostart", "autostart swapsrv", "index swapsrv", "swapsrv index", "index programow", "program index", "wspoldzielenie modulow"],
        topic_pl: "SWAPSRV autostart i index", topic_en: "SWAPSRV autostart and index",
        answer_pl: "SWAPSRV uruchamia się sam przy starcie któregokolwiek programu ekosystemu (zlom, cx80, rdza, cola, mouldc, translate, zlom-ai, zlom-edit/proc/db/dev/usb): health-check 127.0.0.1:7421, przy braku daemon w tle pod lockiem, pid/log w ~/.swapsrv/. Porażka to tylko ostrzeżenie. Wyłączenie: SWAPSRV_AUTOSTART=0 albo swapsrv autostart off; swapsrv ensure/status/stop zarządzają daemonem. Serwer wystawia index programów/modułów do współdzielenia: swapsrv index [--json] [--capability X] [--search TEKST], HTTP GET /index i /health na localhost; zlom wrapper discover i cx80 index korzystają z indexu, audyt zlom-ai bierze z niego listę programów. Bind domyślnie tylko localhost, index bez sekretów; publikacja dalej wymaga tokenu i zgody.",
        answer_en: "SWAPSRV starts itself when any ecosystem program starts (zlom, cx80, rdza, cola, mouldc, translate, zlom-ai, zlom-edit/proc/db/dev/usb): a 127.0.0.1:7421 health check, otherwise a background daemon under a lock, pid/log in ~/.swapsrv/. Failure is only a warning. Disable with SWAPSRV_AUTOSTART=0 or swapsrv autostart off; swapsrv ensure/status/stop manage the daemon. The server exposes an index of shareable programs/modules: swapsrv index [--json] [--capability X] [--search TEXT], HTTP GET /index and /health on localhost; zlom wrapper discover and cx80 index use the index, the zlom-ai audit takes its program list from it. Bind is localhost-only by default, the index holds no secrets; publishing still needs a token and consent.",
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
    scored.sort_by_key(|a| std::cmp::Reverse(a.0));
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
        assert!(a.text.contains("język x11"), "{}", a.text);
        assert!(a.text.contains("strażnikiem"), "{}", a.text);
        let b = ask("what is CX80?", Lang::En, &[]);
        assert_eq!(b.topic.as_deref(), Some("CX80"), "{}", b.text);
        assert!(b.text.contains("x11 language"), "{}", b.text);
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

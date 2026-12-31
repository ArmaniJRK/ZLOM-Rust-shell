//! zlom-edit — edytor tekstu/kodu środowiska ZLOM.
//! Rdzeń Rust + rdzeń MOULD obok (`zlom-edit mould ...`).

use std::io::{BufRead, IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use zlom_edit::{highlight_text, Buffer, Language, SaveOptions};

const VERSION: &str = env!("CARGO_PKG_VERSION");

const HELP: &str = "\
zlom-edit — edytor tekstu/kodu ZLOM (rdzeń Rust + rdzeń MOULD)

Użycie:
  zlom-edit [PLIK]                  edytor terminalowy TUI (nowy plik ok)
  zlom-edit cat [OPCJE] PLIK        wypisz z numerami linii i kolorami
  zlom-edit highlight PLIK          tylko podświetlona składnia (ANSI)
  zlom-edit info PLIK               język, linie, bajty
  zlom-edit insert PLIK LINIA TEKST...    wstaw linię przed LINIA (1-based)
  zlom-edit append PLIK TEKST...          dopisz linię na końcu
  zlom-edit replace-line PLIK LINIA TEKST...
  zlom-edit delete-line PLIK LINIA
  zlom-edit find PLIK WZORZEC       linia:kolumna: treść (kod 1 = brak)
  zlom-edit replace PLIK STARY NOWY       zamień wszystkie wystąpienia
  zlom-edit line PLIK               tryb liniowy ze stdin (undo/redo/save)
  zlom-edit languages               obsługiwane języki podświetlania
  zlom-edit mould check|info|emit|run PLIK.mould
                                    rdzeń MOULD: walidacja/kształty/
                                    emisja Rusta/uruchomienie

Opcje:
  -h, --help              ta pomoc
  -V, --version           wersja
  -n, --number            numery linii (cat: domyślnie włączone)
      --no-number         bez numerów linii
      --color=auto|always|never
                          kolory ANSI (domyślnie auto = tylko TTY)
      --lang JĘZYK        wymuś język podświetlania (np. rust, mould, py)
  -i, --ignore-case       find bez względu na wielkość liter
      --first             replace: tylko pierwsze wystąpienie
      --follow-symlinks   zapis przez symlink w jego cel
                          (domyślnie zapis przez symlink odrzucany)
      --force             zapisz mimo zmiany pliku na dysku

TUI: strzałki/Home/End/PgUp/PgDn, Ctrl-S zapisz, Ctrl-Q wyjście,
Ctrl-F szukaj, Ctrl-R zamień, Ctrl-Z/Ctrl-Y cofnij/ponów,
Ctrl-K kasuj linię, Ctrl-T sprawdź MOULD, Ctrl-L odśwież rozmiar.
Zapis jest atomowy (temp 0600 + rename), prawa pliku zachowane,
nowy plik dostaje 0600. Kody wyjścia: 0 ok, 1 błąd/brak trafień,
2 błąd użycia.
";

#[derive(Default)]
struct Opts {
    number: Option<bool>,
    color: Option<bool>, // None = auto
    lang: Option<Language>,
    ignore_case: bool,
    first: bool,
    save: SaveOptions,
    pos: Vec<String>,
}

fn parse_opts(args: &[String]) -> Result<Opts, String> {
    let mut opts = Opts::default();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        match a.as_str() {
            "-n" | "--number" => opts.number = Some(true),
            "--no-number" => opts.number = Some(false),
            "--color=always" => opts.color = Some(true),
            "--color=never" => opts.color = Some(false),
            "--color=auto" => opts.color = None,
            "-i" | "--ignore-case" => opts.ignore_case = true,
            "--first" => opts.first = true,
            "--follow-symlinks" => opts.save.follow_symlinks = true,
            "--force" => opts.save.force = true,
            "--lang" => {
                i += 1;
                let name = args.get(i).ok_or("--lang wymaga nazwy języka")?;
                opts.lang = Some(
                    Language::from_name(name)
                        .ok_or_else(|| format!("nieznany język {name} (zlom-edit languages)"))?,
                );
            }
            other if other.starts_with("--lang=") => {
                let name = &other["--lang=".len()..];
                opts.lang = Some(
                    Language::from_name(name)
                        .ok_or_else(|| format!("nieznany język {name} (zlom-edit languages)"))?,
                );
            }
            "--" => {
                opts.pos.extend_from_slice(&args[i + 1..]);
                break;
            }
            other if other.starts_with('-') && other.len() > 1 && opts.pos.is_empty() => {
                return Err(format!("nieznana opcja {other}, zobacz zlom-edit --help"));
            }
            _ => opts.pos.push(a.clone()),
        }
        i += 1;
    }
    Ok(opts)
}

fn color_on(opts: &Opts) -> bool {
    opts.color
        .unwrap_or_else(|| std::io::stdout().is_terminal())
}

fn need_pos<'a>(opts: &'a Opts, n: usize, usage: &str) -> Result<&'a [String], String> {
    if opts.pos.len() < n {
        return Err(format!("usage: {usage}"));
    }
    Ok(&opts.pos)
}

fn open_existing(file: &str) -> Result<Buffer, String> {
    Buffer::open(&PathBuf::from(file))
}

fn print_buffer(buf: &Buffer, opts: &Opts, default_number: bool, force_color: bool) {
    let lang = opts.lang.unwrap_or_else(|| buf.language());
    let number = opts.number.unwrap_or(default_number);
    let color = force_color || color_on(opts);
    let gutter = buf.line_count().to_string().len();
    let mut out = std::io::stdout().lock();
    for (i, line) in buf.lines().iter().enumerate() {
        if number {
            if color {
                let _ = write!(out, "\x1b[2;37m{:>gutter$}\x1b[0m ", i + 1);
            } else {
                let _ = write!(out, "{:>gutter$} ", i + 1);
            }
        }
        if color {
            let _ = writeln!(out, "{}", zlom_edit::highlight_line(line, lang));
        } else {
            let _ = writeln!(out, "{line}");
        }
    }
}

fn line_mode(file: &str, opts: &Opts) -> Result<String, String> {
    let mut buf = Buffer::open_or_new(&PathBuf::from(file))?;
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    let _ = writeln!(
        out,
        "zlom-edit line: {file} ({} linii) — komendy: print, insert N TEKST, \
         append TEKST, replace N TEKST, delete N, find WZORZEC, \
         replace STARY => NOWY, undo, redo, save, info, quit",
        buf.line_count()
    );
    for raw in stdin.lock().lines() {
        let raw = raw.map_err(|e| e.to_string())?;
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let (cmd, rest) = match line.split_once(char::is_whitespace) {
            Some((c, r)) => (c, r.trim_start()),
            None => (line, ""),
        };
        let result: Result<Option<String>, String> = (|| {
            Ok(match cmd {
                "quit" | "q" | "exit" => {
                    return Ok(Some(if buf.is_dirty() {
                        "wyjście bez zapisu (niezapisane zmiany)".into()
                    } else {
                        "do zobaczenia".into()
                    }))
                }
                "print" | "p" => {
                    for (i, l) in buf.lines().iter().enumerate() {
                        let _ = writeln!(out, "{:>4} {l}", i + 1);
                    }
                    None
                }
                "info" => Some(format!(
                    "{} linii, język {}, {}",
                    buf.line_count(),
                    buf.language().name(),
                    if buf.is_dirty() { "zmieniony" } else { "bez zmian" }
                )),
                "insert" => {
                    let (n, text) = split_number(rest)?;
                    buf.insert_line(n, text)?;
                    Some(format!("wstawiono linię {n}"))
                }
                "append" => {
                    buf.append_line(rest);
                    Some(format!("dopisano linię {}", buf.line_count()))
                }
                "replace" if rest.contains(" => ") => {
                    let (old, new) = rest.split_once(" => ").unwrap();
                    let n = buf.replace(old, new, true);
                    Some(format!("zamieniono {n} wystąpień"))
                }
                "replace" => {
                    let (n, text) = split_number(rest)?;
                    buf.replace_line(n, text)?;
                    Some(format!("zamieniono linię {n}"))
                }
                "delete" => {
                    let (n, _) = split_number(rest)?;
                    let removed = buf.delete_line(n)?;
                    Some(format!("usunięto linię {n}: {removed}"))
                }
                "find" => {
                    let hits = buf.find(rest, false);
                    for (l, c, text) in &hits {
                        let _ = writeln!(out, "{l}:{c}: {text}");
                    }
                    Some(format!("{} trafień", hits.len()))
                }
                "undo" => Some(if buf.undo() {
                    "cofnięto".into()
                } else {
                    "nie ma czego cofać".into()
                }),
                "redo" => Some(if buf.redo() {
                    "ponowiono".into()
                } else {
                    "nie ma czego ponawiać".into()
                }),
                "save" | "w" => {
                    let path = buf.save(opts.save)?;
                    Some(format!("zapisano {}", path.display()))
                }
                "help" => Some(
                    "print, insert N TEKST, append TEKST, replace N TEKST, \
                     replace STARY => NOWY, delete N, find WZORZEC, \
                     undo, redo, save, info, quit"
                        .into(),
                ),
                other => return Err(format!("nieznana komenda {other} (help)")),
            })
        })();
        match result {
            Ok(Some(msg)) => {
                if cmd == "quit" || cmd == "q" || cmd == "exit" {
                    return Ok(msg);
                }
                let _ = writeln!(out, "{msg}");
            }
            Ok(None) => {}
            Err(e) => {
                let _ = writeln!(out, "błąd: {e}");
            }
        }
        let _ = out.flush();
    }
    Ok(if buf.is_dirty() {
        "koniec wejścia, niezapisane zmiany porzucone".into()
    } else {
        "koniec wejścia".into()
    })
}

fn split_number(rest: &str) -> Result<(usize, &str), String> {
    let (n, text) = match rest.split_once(char::is_whitespace) {
        Some((n, t)) => (n, t.trim_start()),
        None => (rest, ""),
    };
    let n: usize = n
        .parse()
        .map_err(|_| format!("oczekiwano numeru linii, jest: {n}"))?;
    Ok((n, text))
}

fn run(argv: &[String]) -> Result<(String, i32), String> {
    let Some(cmd) = argv.first() else {
        // Bez argumentów: TUI pustego bufora (albo pomoc bez TTY).
        if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
            let mut buf = Buffer::new();
            let msg = zlom_edit::tui::run(&mut buf, SaveOptions::default())?;
            return Ok((msg, 0));
        }
        return Ok((HELP.to_string(), 2));
    };
    match cmd.as_str() {
        "-h" | "--help" | "help" => Ok((HELP.to_string(), 0)),
        "-V" | "--version" | "version" => Ok((format!("zlom-edit {VERSION}"), 0)),
        "languages" => {
            let list: Vec<String> = Language::all()
                .iter()
                .map(|l| l.name().to_string())
                .collect();
            Ok((list.join(", "), 0))
        }
        "mould" => {
            let out = zlom_edit::mould_core::mould_command(&argv[1..])?;
            Ok((out, 0))
        }
        "cat" => {
            let opts = parse_opts(&argv[1..])?;
            let pos = need_pos(&opts, 1, "zlom-edit cat [OPCJE] PLIK")?;
            let buf = open_existing(&pos[0])?;
            print_buffer(&buf, &opts, true, false);
            Ok((String::new(), 0))
        }
        "highlight" => {
            let opts = parse_opts(&argv[1..])?;
            let pos = need_pos(&opts, 1, "zlom-edit highlight PLIK")?;
            let buf = open_existing(&pos[0])?;
            if opts.number == Some(true) {
                print_buffer(&buf, &opts, true, true);
            } else {
                let lang = opts.lang.unwrap_or_else(|| buf.language());
                print!("{}", highlight_text(&buf.text(), lang));
                let _ = std::io::stdout().flush();
            }
            Ok((String::new(), 0))
        }
        "info" => {
            let opts = parse_opts(&argv[1..])?;
            let pos = need_pos(&opts, 1, "zlom-edit info PLIK")?;
            let buf = open_existing(&pos[0])?;
            Ok((
                format!(
                    "{}: język {}, {} linii, {} bajtów",
                    pos[0],
                    buf.language().name(),
                    buf.line_count(),
                    buf.text().len()
                ),
                0,
            ))
        }
        "insert" | "replace-line" => {
            let opts = parse_opts(&argv[1..])?;
            let pos = need_pos(&opts, 3, &format!("zlom-edit {cmd} PLIK LINIA TEKST..."))?;
            let n: usize = pos[1]
                .parse()
                .map_err(|_| format!("LINIA musi być liczbą, jest: {}", pos[1]))?;
            let text = pos[2..].join(" ");
            let mut buf = Buffer::open_or_new(&PathBuf::from(&pos[0]))?;
            if cmd == "insert" {
                buf.insert_line(n, &text)?;
            } else {
                buf.replace_line(n, &text)?;
            }
            let path = buf.save(opts.save)?;
            Ok((format!("{}: linia {n} zapisana", path.display()), 0))
        }
        "append" => {
            let opts = parse_opts(&argv[1..])?;
            let pos = need_pos(&opts, 2, "zlom-edit append PLIK TEKST...")?;
            let mut buf = Buffer::open_or_new(&PathBuf::from(&pos[0]))?;
            buf.append_line(&pos[1..].join(" "));
            let path = buf.save(opts.save)?;
            Ok((
                format!("{}: dopisano linię {}", path.display(), buf.line_count()),
                0,
            ))
        }
        "delete-line" => {
            let opts = parse_opts(&argv[1..])?;
            let pos = need_pos(&opts, 2, "zlom-edit delete-line PLIK LINIA")?;
            let n: usize = pos[1]
                .parse()
                .map_err(|_| format!("LINIA musi być liczbą, jest: {}", pos[1]))?;
            let mut buf = open_existing(&pos[0])?;
            let removed = buf.delete_line(n)?;
            let path = buf.save(opts.save)?;
            Ok((format!("{}: usunięto linię {n}: {removed}", path.display()), 0))
        }
        "find" => {
            let opts = parse_opts(&argv[1..])?;
            let pos = need_pos(&opts, 2, "zlom-edit find PLIK WZORZEC")?;
            let buf = open_existing(&pos[0])?;
            let hits = buf.find(&pos[1], opts.ignore_case);
            let mut out = String::new();
            for (l, c, text) in &hits {
                out.push_str(&format!("{l}:{c}: {text}\n"));
            }
            let code = if hits.is_empty() { 1 } else { 0 };
            Ok((out.trim_end().to_string(), code))
        }
        "replace" => {
            let opts = parse_opts(&argv[1..])?;
            let pos = need_pos(&opts, 3, "zlom-edit replace PLIK STARY NOWY")?;
            let mut buf = open_existing(&pos[0])?;
            let n = buf.replace(&pos[1], &pos[2], !opts.first);
            if n == 0 {
                return Ok((format!("{}: 0 zamian", pos[0]), 1));
            }
            let path = buf.save(opts.save)?;
            Ok((format!("{}: zamieniono {n} wystąpień", path.display()), 0))
        }
        "line" => {
            let opts = parse_opts(&argv[1..])?;
            let pos = need_pos(&opts, 1, "zlom-edit line PLIK")?;
            let msg = line_mode(&pos[0], &opts)?;
            Ok((msg, 0))
        }
        other if other.starts_with('-') => {
            Err(format!("nieznana opcja {other}, zobacz zlom-edit --help"))
        }
        file => {
            // zlom-edit PLIK [--follow-symlinks] [--force]
            let opts = parse_opts(argv)?;
            let pos = need_pos(&opts, 1, "zlom-edit PLIK")?;
            let _ = file;
            let mut buf = Buffer::open_or_new(&PathBuf::from(&pos[0]))?;
            if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
                let msg = zlom_edit::tui::run(&mut buf, opts.save)?;
                Ok((msg, 0))
            } else {
                // Bez TTY nie udajemy TUI: wypisz jak cat.
                print_buffer(&buf, &opts, true, false);
                Ok((String::new(), 0))
            }
        }
    }
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    zlom_edit::swapsrv_autostart::ensure_for_args(&argv, "zlom-edit");
    match run(&argv) {
        Ok((msg, code)) => {
            if !msg.is_empty() {
                println!("{msg}");
            }
            ExitCode::from(code as u8)
        }
        Err(e) => {
            // Błąd użycia (usage:) = 2, reszta = 1, jak w manie.
            let code = if e.starts_with("usage:") { 2 } else { 1 };
            eprintln!("zlom-edit: {e}");
            ExitCode::from(code)
        }
    }
}

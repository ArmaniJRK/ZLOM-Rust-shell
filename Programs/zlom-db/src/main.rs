//! zlom-db — CLI lokalnej bazy ZLOM (rdzeń Rust + rdzeń MOULD).

use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;
use std::process::ExitCode;
use zlom_db::json::Value;
use zlom_db::{default_path, format_fields, read_capped, Db, Record, Store, DEFAULT_NS};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn usage() -> String {
    format!(
        "zlom-db {VERSION} — lokalna baza danych ZLOM (rdzeń Rust + rdzeń MOULD)

Użycie: zlom-db [--db PLIK] [--ns PRZESTRZEŃ] [--json] <komenda> [argumenty]
Baza: --db, zmienna ZLOM_DB_PATH, domyślnie ~/.zlom-db/db.rdza
Przestrzeń aplikacji: --ns (domyślnie {DEFAULT_NS}); --json = wyjście JSON.

KEY-VALUE:
  set <klucz> <wartość...>     get <klucz>          delete <klucz>
  list [prefiks]               search <wzorzec>     (klucze, wartości, rekordy)

TABELE / KOLEKCJE:
  table insert <tabela> <id> [pole=wartość ...]
  table get <tabela> <id>      table delete <tabela> <id>
  table list [tabela]          table search <tabela> <wzorzec>

CONFIG (globalny; z --ns config przestrzeni):
  config set <klucz> <wartość...>   config get <klucz>
  config delete <klucz>             config list

REJESTR USŁUG:
  service register <nazwa> <adres> [opis...]
  service list                 service get <nazwa>   service remove <nazwa>

PRZESTRZENIE I HISTORIA:
  ns list                      ns create <nazwa>     ns delete <nazwa>
  history [ile]                stats                 init

TRANSAKCJE, BACKUP, EKSPORT/IMPORT JSON:
  tx <plik|->                  operacje linia po linii, całość albo nic:
                               set k v / delete k / config set k v /
                               table insert t id pole=wartość
  export [plik]                bez pliku: stdout
  import <plik> [--merge]      domyślnie podmienia całość; --merge scala
  backup [plik]                domyślnie backup-<unix>.json obok bazy
  restore <plik>               = import (podmiana)

RDZEŃ MOULD:
  mould check|info|emit|run <plik.mould>

INNE:
  -h, --help                   --version

Zapisy: blokada pliku, atomowy rename, prawa 0600 (katalog 0700)."
    )
}

struct Opts {
    db: PathBuf,
    ns: String,
    ns_given: bool,
    json: bool,
    merge: bool,
    args: Vec<String>,
}

fn parse_opts(argv: &[String]) -> Result<Opts, String> {
    let mut opts = Opts {
        db: default_path(),
        ns: std::env::var("ZLOM_DB_NS").unwrap_or_else(|_| DEFAULT_NS.into()),
        ns_given: false,
        json: false,
        merge: false,
        args: Vec::new(),
    };
    let mut i = 0;
    while i < argv.len() {
        match argv[i].as_str() {
            "--json" => opts.json = true,
            "--merge" => opts.merge = true,
            "--db" => {
                i += 1;
                opts.db = PathBuf::from(argv.get(i).ok_or("--db wymaga ścieżki")?);
            }
            "--ns" => {
                i += 1;
                opts.ns = argv.get(i).ok_or("--ns wymaga nazwy")?.clone();
                opts.ns_given = true;
            }
            a if a.starts_with("--db=") => opts.db = PathBuf::from(&a["--db=".len()..]),
            a if a.starts_with("--ns=") => {
                opts.ns = a["--ns=".len()..].to_string();
                opts.ns_given = true;
            }
            a => opts.args.push(a.to_string()),
        }
        i += 1;
    }
    Ok(opts)
}

fn emit(json: bool, human: String, value: Value) {
    if json {
        println!(
            "{}",
            Value::obj(vec![("ok", Value::Bool(true)), ("result", value)]).to_json()
        );
    } else if !human.is_empty() {
        println!("{human}");
    }
}

fn pairs_value(pairs: &[(String, String)]) -> Value {
    Value::Obj(
        pairs
            .iter()
            .map(|(k, v)| (k.clone(), Value::Str(v.clone())))
            .collect(),
    )
}

fn record_value(r: &Record) -> Value {
    Value::obj(vec![
        ("id", Value::Str(r.id.clone())),
        (
            "fields",
            Value::Obj(
                r.fields
                    .iter()
                    .map(|(k, v)| (k.clone(), Value::Str(v.clone())))
                    .collect(),
            ),
        ),
    ])
}

fn records_human(records: &[Record]) -> String {
    records
        .iter()
        .map(|r| {
            format!("{} {}", r.id, format_fields(&r.fields))
                .trim_end()
                .to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn need<'a>(args: &'a [String], idx: usize, what: &str) -> Result<&'a str, String> {
    args.get(idx)
        .map(String::as_str)
        .ok_or_else(|| format!("brak argumentu: {what}\n\n{}", usage()))
}

fn parse_fields(items: &[String]) -> Result<BTreeMap<String, String>, String> {
    let mut fields = BTreeMap::new();
    for item in items {
        let (k, v) = item
            .split_once('=')
            .ok_or_else(|| format!("pole bez '=': {item} (oczekiwano pole=wartość)"))?;
        fields.insert(k.to_string(), v.to_string());
    }
    Ok(fields)
}

/// Jedna operacja transakcji z linii tekstu (wspólna dla `tx`).
fn apply_tx_line(db: &mut Db, ns: &str, line: &str) -> Result<(), String> {
    let parts: Vec<&str> = line.split_whitespace().collect();
    match parts.as_slice() {
        [] => Ok(()),
        ["set", key, value @ ..] if !value.is_empty() => {
            db.set(ns, key, &value.join(" "))?;
            Ok(())
        }
        ["delete", key] | ["del", key] => {
            db.delete(ns, key)?;
            Ok(())
        }
        ["config", "set", key, value @ ..] if !value.is_empty() => {
            db.config_set(None, key, &value.join(" "))
        }
        ["config", "delete", key] => {
            db.config_delete(None, key)?;
            Ok(())
        }
        ["table", "insert", table, id, fields @ ..] => {
            let fields: Vec<String> = fields.iter().map(|s| s.to_string()).collect();
            db.table_insert(ns, table, id, parse_fields(&fields)?)?;
            Ok(())
        }
        ["table", "delete", table, id] => {
            db.table_delete(ns, table, id)?;
            Ok(())
        }
        ["service", "register", name, address, desc @ ..] => {
            db.service_register(name, address, &desc.join(" "))?;
            Ok(())
        }
        ["service", "remove", name] => {
            db.service_remove(name)?;
            Ok(())
        }
        _ => Err(format!("zła operacja transakcji: {line}")),
    }
}

fn run(opts: &Opts) -> Result<(), String> {
    let args = &opts.args;
    let cmd = need(args, 0, "komenda")?;
    let rest = &args[1..];
    let store = Store::new(opts.db.clone());
    let ns = opts.ns.as_str();
    let json = opts.json;

    match cmd {
        "-h" | "--help" | "help" => {
            println!("{}", usage());
            Ok(())
        }
        "--version" | "-V" | "version" => {
            emit(
                json,
                format!("zlom-db {VERSION}"),
                Value::obj(vec![("version", Value::Str(VERSION.into()))]),
            );
            Ok(())
        }
        "mould" => {
            let out = zlom_db::mould_core::mould_command(rest)?;
            emit(json, out.clone(), Value::Str(out));
            Ok(())
        }
        "init" => {
            store.update(|db| {
                db.create_namespace(ns)?;
                Ok(())
            })?;
            emit(
                json,
                format!("baza: {} (przestrzeń {ns})", opts.db.display()),
                Value::obj(vec![
                    ("path", Value::Str(opts.db.display().to_string())),
                    ("namespace", Value::Str(ns.into())),
                ]),
            );
            Ok(())
        }
        "set" => {
            let key = need(rest, 0, "klucz")?.to_string();
            if rest.len() < 2 {
                return Err("set wymaga wartości".into());
            }
            let value = rest[1..].join(" ");
            store.update(|db| db.set(ns, &key, &value).map(|_| ()))?;
            emit(
                json,
                format!("{key}={value}"),
                Value::obj(vec![("key", Value::Str(key)), ("value", Value::Str(value))]),
            );
            Ok(())
        }
        "get" => {
            let key = need(rest, 0, "klucz")?;
            let db = store.load()?;
            match db.get(ns, key) {
                Some(value) => {
                    emit(
                        json,
                        value.clone(),
                        Value::obj(vec![
                            ("key", Value::Str(key.into())),
                            ("value", Value::Str(value)),
                        ]),
                    );
                    Ok(())
                }
                None => Err(format!("brak klucza {key} w przestrzeni {ns}")),
            }
        }
        "delete" | "del" | "rm" => {
            let key = need(rest, 0, "klucz")?.to_string();
            let existed = store.update(|db| db.delete(ns, &key))?;
            emit(
                json,
                if existed {
                    format!("usunięto {key}")
                } else {
                    format!("nie było klucza {key}")
                },
                Value::obj(vec![
                    ("key", Value::Str(key)),
                    ("deleted", Value::Bool(existed)),
                ]),
            );
            Ok(())
        }
        "list" => {
            let db = store.load()?;
            let pairs = db.list(ns, rest.first().map(String::as_str));
            let human = pairs
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("\n");
            emit(json, human, pairs_value(&pairs));
            Ok(())
        }
        "search" => {
            let pattern = need(rest, 0, "wzorzec")?;
            let db = store.load()?;
            let hits = db.search(ns, pattern);
            emit(
                json,
                hits.join("\n"),
                Value::Arr(hits.into_iter().map(Value::Str).collect()),
            );
            Ok(())
        }
        "table" => run_table(opts, &store, rest),
        "config" => run_config(opts, &store, rest),
        "service" => run_service(opts, &store, rest),
        "ns" => {
            let sub = need(rest, 0, "akcja ns (list|create|delete)")?;
            match sub {
                "list" => {
                    let db = store.load()?;
                    let names = db.list_namespaces();
                    emit(
                        json,
                        names.join("\n"),
                        Value::Arr(names.into_iter().map(Value::Str).collect()),
                    );
                    Ok(())
                }
                "create" => {
                    let name = need(rest, 1, "nazwa przestrzeni")?.to_string();
                    let created = store.update(|db| db.create_namespace(&name))?;
                    emit(
                        json,
                        if created {
                            format!("utworzono przestrzeń {name}")
                        } else {
                            format!("przestrzeń {name} już istnieje")
                        },
                        Value::obj(vec![
                            ("namespace", Value::Str(name)),
                            ("created", Value::Bool(created)),
                        ]),
                    );
                    Ok(())
                }
                "delete" => {
                    let name = need(rest, 1, "nazwa przestrzeni")?.to_string();
                    let deleted = store.update(|db| db.delete_namespace(&name))?;
                    emit(
                        json,
                        if deleted {
                            format!("usunięto przestrzeń {name}")
                        } else {
                            format!("nie było przestrzeni {name}")
                        },
                        Value::obj(vec![
                            ("namespace", Value::Str(name)),
                            ("deleted", Value::Bool(deleted)),
                        ]),
                    );
                    Ok(())
                }
                other => Err(format!("nieznana akcja ns {other}")),
            }
        }
        "history" => {
            let limit: usize = rest
                .first()
                .map(|s| s.parse().map_err(|_| format!("zła liczba: {s}")))
                .transpose()?
                .unwrap_or(20);
            let db = store.load()?;
            let entries = db.history_tail(limit);
            let human = entries
                .iter()
                .map(|h| {
                    format!("{} {} {} {}", h.ts, h.op, h.namespace, h.detail)
                        .trim_end()
                        .to_string()
                })
                .collect::<Vec<_>>()
                .join("\n");
            let value = Value::Arr(
                entries
                    .iter()
                    .map(|h| {
                        Value::obj(vec![
                            ("ts", Value::Num(h.ts)),
                            ("op", Value::Str(h.op.clone())),
                            ("namespace", Value::Str(h.namespace.clone())),
                            ("detail", Value::Str(h.detail.clone())),
                        ])
                    })
                    .collect(),
            );
            emit(json, human, value);
            Ok(())
        }
        "stats" | "info" => {
            let db = store.load()?;
            let stats = db.stats();
            let human = match &stats {
                Value::Obj(m) => m
                    .iter()
                    .map(|(k, v)| format!("{k}: {}", v.as_i64().unwrap_or(0)))
                    .collect::<Vec<_>>()
                    .join("\n"),
                _ => String::new(),
            };
            emit(json, format!("baza: {}\n{human}", opts.db.display()), stats);
            Ok(())
        }
        "tx" => {
            let file = need(rest, 0, "plik transakcji (albo -)")?;
            let text = if file == "-" {
                let mut s = String::new();
                std::io::stdin()
                    .take(16 * 1024 * 1024)
                    .read_to_string(&mut s)
                    .map_err(|e| e.to_string())?;
                s
            } else {
                read_capped(&PathBuf::from(file))?
            };
            let lines: Vec<String> = text
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .map(str::to_string)
                .collect();
            let count = lines.len();
            // Jedna transakcja: błąd którejkolwiek linii = rollback całości.
            store.update(|db| {
                for line in &lines {
                    apply_tx_line(db, ns, line)?;
                }
                Ok(())
            })?;
            emit(
                json,
                format!("transakcja zatwierdzona: {count} operacji"),
                Value::obj(vec![("operations", Value::Num(count as i64))]),
            );
            Ok(())
        }
        "export" => {
            let db = store.load()?;
            match rest.first() {
                Some(file) => {
                    zlom_db::atomic_write(&PathBuf::from(file), db.to_json().as_bytes())?;
                    emit(
                        json,
                        format!("wyeksportowano do {file}"),
                        Value::obj(vec![("path", Value::Str(file.clone()))]),
                    );
                }
                None => print!("{}", db.to_json()),
            }
            Ok(())
        }
        "import" | "restore" => {
            let file = need(rest, 0, "plik JSON")?;
            let text = read_capped(&PathBuf::from(file))?;
            let other = Db::from_json(&text)?;
            let replace = cmd == "restore" || !opts.merge;
            store.update(|db| {
                db.import(other, replace);
                Ok(())
            })?;
            emit(
                json,
                format!(
                    "zaimportowano z {file} ({})",
                    if replace { "podmiana" } else { "scalenie" }
                ),
                Value::obj(vec![
                    ("path", Value::Str(file.into())),
                    ("merge", Value::Bool(!replace)),
                ]),
            );
            Ok(())
        }
        "backup" => {
            let dest = store.backup(rest.first().map(PathBuf::from).as_deref())?;
            emit(
                json,
                format!("kopia zapasowa: {}", dest.display()),
                Value::obj(vec![("path", Value::Str(dest.display().to_string()))]),
            );
            Ok(())
        }
        other => Err(format!("nieznana komenda {other}\n\n{}", usage())),
    }
}

fn run_table(opts: &Opts, store: &Store, rest: &[String]) -> Result<(), String> {
    let ns = opts.ns.as_str();
    let sub = need(rest, 0, "akcja table (insert|get|delete|list|search)")?;
    match sub {
        "insert" => {
            let table = need(rest, 1, "tabela")?.to_string();
            let id = need(rest, 2, "id rekordu")?.to_string();
            let fields = parse_fields(&rest[3..])?;
            let existed = store.update(|db| db.table_insert(ns, &table, &id, fields.clone()))?;
            emit(
                opts.json,
                format!(
                    "{} {table}/{id}",
                    if existed { "zaktualizowano" } else { "dodano" }
                ),
                Value::obj(vec![
                    ("table", Value::Str(table)),
                    ("id", Value::Str(id)),
                    ("updated", Value::Bool(existed)),
                ]),
            );
            Ok(())
        }
        "get" => {
            let table = need(rest, 1, "tabela")?;
            let id = need(rest, 2, "id rekordu")?;
            let db = store.load()?;
            match db.table_get(ns, table, id) {
                Some(rec) => {
                    emit(
                        opts.json,
                        records_human(std::slice::from_ref(&rec)),
                        record_value(&rec),
                    );
                    Ok(())
                }
                None => Err(format!("brak rekordu {table}/{id}")),
            }
        }
        "delete" | "del" => {
            let table = need(rest, 1, "tabela")?.to_string();
            let id = need(rest, 2, "id rekordu")?.to_string();
            let deleted = store.update(|db| db.table_delete(ns, &table, &id))?;
            emit(
                opts.json,
                if deleted {
                    format!("usunięto {table}/{id}")
                } else {
                    format!("nie było rekordu {table}/{id}")
                },
                Value::obj(vec![
                    ("table", Value::Str(table)),
                    ("id", Value::Str(id)),
                    ("deleted", Value::Bool(deleted)),
                ]),
            );
            Ok(())
        }
        "list" => {
            let db = store.load()?;
            match rest.get(1) {
                Some(table) => {
                    let records = db.table_list(ns, table);
                    emit(
                        opts.json,
                        records_human(&records),
                        Value::Arr(records.iter().map(record_value).collect()),
                    );
                }
                None => {
                    let tables = db.list_tables(ns);
                    let human = tables
                        .iter()
                        .map(|(name, n)| format!("{name} ({n})"))
                        .collect::<Vec<_>>()
                        .join("\n");
                    let value = Value::Obj(
                        tables
                            .into_iter()
                            .map(|(name, n)| (name, Value::Num(n as i64)))
                            .collect(),
                    );
                    emit(opts.json, human, value);
                }
            }
            Ok(())
        }
        "search" => {
            let table = need(rest, 1, "tabela")?;
            let pattern = need(rest, 2, "wzorzec")?;
            let db = store.load()?;
            let records = db.table_search(ns, table, pattern);
            emit(
                opts.json,
                records_human(&records),
                Value::Arr(records.iter().map(record_value).collect()),
            );
            Ok(())
        }
        other => Err(format!("nieznana akcja table {other}")),
    }
}

fn run_config(opts: &Opts, store: &Store, rest: &[String]) -> Result<(), String> {
    // Bez --ns: config globalny; z --ns: config przestrzeni.
    let scope: Option<&str> = if opts.ns_given {
        Some(opts.ns.as_str())
    } else {
        None
    };
    let sub = need(rest, 0, "akcja config (set|get|delete|list)")?;
    match sub {
        "set" => {
            let key = need(rest, 1, "klucz")?.to_string();
            if rest.len() < 3 {
                return Err("config set wymaga wartości".into());
            }
            let value = rest[2..].join(" ");
            store.update(|db| db.config_set(scope, &key, &value))?;
            emit(
                opts.json,
                format!("{key}={value}"),
                Value::obj(vec![
                    ("key", Value::Str(key)),
                    ("value", Value::Str(value)),
                    (
                        "namespace",
                        scope.map(|s| Value::Str(s.into())).unwrap_or(Value::Null),
                    ),
                ]),
            );
            Ok(())
        }
        "get" => {
            let key = need(rest, 1, "klucz")?;
            let db = store.load()?;
            match db.config_get(scope, key) {
                Some(value) => {
                    emit(
                        opts.json,
                        value.clone(),
                        Value::obj(vec![
                            ("key", Value::Str(key.into())),
                            ("value", Value::Str(value)),
                        ]),
                    );
                    Ok(())
                }
                None => Err(format!("brak klucza config {key}")),
            }
        }
        "delete" | "del" => {
            let key = need(rest, 1, "klucz")?.to_string();
            let deleted = store.update(|db| db.config_delete(scope, &key))?;
            emit(
                opts.json,
                if deleted {
                    format!("usunięto config {key}")
                } else {
                    format!("nie było config {key}")
                },
                Value::obj(vec![
                    ("key", Value::Str(key)),
                    ("deleted", Value::Bool(deleted)),
                ]),
            );
            Ok(())
        }
        "list" => {
            let db = store.load()?;
            let pairs = db.config_list(scope);
            let human = pairs
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("\n");
            emit(opts.json, human, pairs_value(&pairs));
            Ok(())
        }
        other => Err(format!("nieznana akcja config {other}")),
    }
}

fn run_service(opts: &Opts, store: &Store, rest: &[String]) -> Result<(), String> {
    let sub = need(rest, 0, "akcja service (register|list|get|remove)")?;
    let service_value = |s: &zlom_db::Service| {
        Value::obj(vec![
            ("name", Value::Str(s.name.clone())),
            ("address", Value::Str(s.address.clone())),
            ("description", Value::Str(s.description.clone())),
            ("updated", Value::Num(s.updated)),
        ])
    };
    match sub {
        "register" => {
            let name = need(rest, 1, "nazwa usługi")?.to_string();
            let address = need(rest, 2, "adres usługi")?.to_string();
            let description = rest[3..].join(" ");
            let existed = store.update(|db| db.service_register(&name, &address, &description))?;
            emit(
                opts.json,
                format!(
                    "{} usługę {name} ({address})",
                    if existed {
                        "zaktualizowano"
                    } else {
                        "zarejestrowano"
                    }
                ),
                Value::obj(vec![
                    ("name", Value::Str(name)),
                    ("address", Value::Str(address)),
                    ("updated", Value::Bool(existed)),
                ]),
            );
            Ok(())
        }
        "list" => {
            let db = store.load()?;
            let services = db.service_list();
            let human = services
                .iter()
                .map(|s| {
                    format!("{} {} {}", s.name, s.address, s.description)
                        .trim_end()
                        .to_string()
                })
                .collect::<Vec<_>>()
                .join("\n");
            emit(
                opts.json,
                human,
                Value::Arr(services.iter().map(service_value).collect()),
            );
            Ok(())
        }
        "get" => {
            let name = need(rest, 1, "nazwa usługi")?;
            let db = store.load()?;
            match db.service_get(name) {
                Some(s) => {
                    emit(
                        opts.json,
                        format!("{} {} {}", s.name, s.address, s.description)
                            .trim_end()
                            .to_string(),
                        service_value(&s),
                    );
                    Ok(())
                }
                None => Err(format!("brak usługi {name}")),
            }
        }
        "remove" | "delete" => {
            let name = need(rest, 1, "nazwa usługi")?.to_string();
            let removed = store.update(|db| db.service_remove(&name))?;
            emit(
                opts.json,
                if removed {
                    format!("usunięto usługę {name}")
                } else {
                    format!("nie było usługi {name}")
                },
                Value::obj(vec![
                    ("name", Value::Str(name)),
                    ("deleted", Value::Bool(removed)),
                ]),
            );
            Ok(())
        }
        other => Err(format!("nieznana akcja service {other}")),
    }
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    zlom_db::swapsrv_autostart::ensure_for_args(&argv, "zlom-db");
    if argv.is_empty() {
        println!("{}", usage());
        return ExitCode::SUCCESS;
    }
    let json_hint = argv.iter().any(|a| a == "--json");
    match parse_opts(&argv).and_then(|opts| run(&opts)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            if json_hint {
                eprintln!(
                    "{}",
                    Value::obj(vec![("ok", Value::Bool(false)), ("error", Value::Str(e)),])
                        .to_json()
                );
            } else {
                eprintln!("zlom-db: {e}");
            }
            ExitCode::FAILURE
        }
    }
}

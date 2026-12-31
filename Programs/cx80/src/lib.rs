//! CX80 — język x11: kuma wszystko, pisze wszystko.
//!
//! Nazwa CX80 zostaje (marka C+x8+0), ale od 0.3.0 w środku jest
//! 11 rdzeni: 8 języków Translations (Rust, MOULD, Python, Kotlin,
//! Node.js, C, C++, Ruby) plus Go, Java i PHP tylko w CX80.
//! Jeden pakiet i jeden program ze składnią wymieszaną między
//! nimi: zmienna ustawiona składnią Pythona jest widoczna w linii
//! Rusta/MOULD/Ruby/Node, funkcja zdefiniowana jedną składnią jest
//! wywoływalna inną. Pakiet to katalog z manifestem `Cx80.rdza`
//! i modułami-fragmentami jednego programu albo jeden pomieszany
//! plik `.cx80` (z nagłówkami `@jezyk` albo bez — składnia miesza
//! się linia po linii). Build składa jeden binarny program przez
//! kanoniczny Python i Translations do Rusta; `emit` wypisuje cały
//! program w czystej składni wybranego języka, `syntax` pokazuje
//! mapę: która linia jaką składnią napisana.
//!
//! Strażnikiem jest zlom-ai: `check`/`guard` audytuje pakiet
//! (parsowanie pomieszanej składni, duplikaty funkcji w jednej
//! przestrzeni nazw, skan niebezpiecznych wzorców względem
//! zadeklarowanych capability, mapa składni) i konsultuje
//! znaleziska z `zlom-ai explain command`. Bez zlom-ai działają
//! wbudowane reguły; `--require-ai` albo `guard.ai = "required"`
//! blokuje pakiet, gdy strażnika nie ma. Check niczego nie wykonuje.
//!
//! Od 0.2.0 CX80 jest silnikiem z rdzeniami języków (`cores`:
//! od 0.3.0 jedenaście — rust, mould, python, kotlin, node, c, cpp,
//! ruby, go, java, php — reguły składni, wykrywanie, parse/emit/
//! check, snippet dowodowy 42) nad wspólnym AST/IR;
//! `engine::Engine` jest API osadzania (pipeline, hooki, translate
//! rdzeń -> IR -> rdzeń, self-test: 110 kierunków).
//! Rdzenie to frontendy/backendy nad IR podzbioru Translations,
//! nie natywne runtime'y/VM języków; go/java/php emitują własnymi
//! generatorami kompletne programy, wykonanie idzie przez Rust.
//! Rdzeń MOULD obok rdzenia Rust
//! (`mould_core`, wzorzec swapsrv): `cx80 mould check|info|emit|run`.

pub mod cores;
pub mod engine;
pub mod mould_core;
pub mod swapsrv_autostart;
pub mod syntax;

use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub use cores::{CoreCheck, CoreLanguage, CoreRules, LanguageCore};
pub use engine::{
    CoreTestResult, Engine, EngineEvent, EngineTestReport, PipelineReport, Stage, StageReport,
};
pub use syntax::{Program, SyntaxEntry};
pub use translations::Language;

pub const VERSION: &str = "0.3.0";
pub const TAGLINE: &str = "CX80 — język x11: kuma wszystko, pisze wszystko";
/// Znane capability manifestu CX80. `env` to czytanie zmiennych
/// środowiskowych (potencjalnych sekretów) — osobna, jawna zgoda
/// obok fs_read/fs_write/exec/network.
pub const CAPABILITIES: [&str; 5] = ["fs_read", "fs_write", "exec", "network", "env"];

const MAX_SOURCE: u64 = 2 * 1024 * 1024;
const MAX_PACK: u64 = 64 * 1024 * 1024;

// ---------------------------------------------------------------------
// SHA-256 (własna implementacja, zero zależności)
// ---------------------------------------------------------------------

const SHA_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

pub fn sha256_hex(data: &[u8]) -> String {
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

// ---------------------------------------------------------------------
// Mini-parser formatu .rdza (manifest Cx80.rdza)
// ---------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Value {
    Str(String),
    Bool(bool),
    Num(String),
    Array(Vec<Value>),
    Map(Vec<(String, Value)>),
}

impl Value {
    fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }
    fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }
    fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Map(pairs) => pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
}

struct RdzaParser {
    chars: Vec<char>,
    pos: usize,
    line: usize,
    src_name: String,
}

impl RdzaParser {
    fn err(&self, msg: &str) -> String {
        format!("{}:{}: {msg}", self.src_name, self.line)
    }
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }
    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += 1;
        if c == '\n' {
            self.line += 1;
        }
        Some(c)
    }
    fn skip_ws(&mut self) {
        loop {
            match self.peek() {
                Some(c) if c.is_whitespace() => {
                    self.bump();
                }
                Some('#') => {
                    while let Some(c) = self.peek() {
                        if c == '\n' {
                            break;
                        }
                        self.bump();
                    }
                }
                _ => break,
            }
        }
    }
    fn ident(&mut self) -> Result<String, String> {
        self.skip_ws();
        let mut s = String::new();
        while let Some(c) = self.peek() {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.' {
                s.push(c);
                self.bump();
            } else {
                break;
            }
        }
        if s.is_empty() {
            return Err(self.err("oczekiwano nazwy"));
        }
        Ok(s)
    }
    fn string(&mut self) -> Result<String, String> {
        self.bump();
        let mut s = String::new();
        loop {
            match self.bump() {
                None => return Err(self.err("niedomknięty string")),
                Some('"') => return Ok(s),
                Some('\\') => match self.bump() {
                    Some('n') => s.push('\n'),
                    Some('t') => s.push('\t'),
                    Some('"') => s.push('"'),
                    Some('\\') => s.push('\\'),
                    Some(other) => {
                        s.push('\\');
                        s.push(other);
                    }
                    None => return Err(self.err("niedomknięty string")),
                },
                Some(c) => s.push(c),
            }
        }
    }
    fn value(&mut self) -> Result<Value, String> {
        self.skip_ws();
        match self.peek() {
            Some('"') => Ok(Value::Str(self.string()?)),
            Some('[') => {
                self.bump();
                let mut items = Vec::new();
                loop {
                    self.skip_ws();
                    if self.peek() == Some(']') {
                        self.bump();
                        return Ok(Value::Array(items));
                    }
                    items.push(self.value()?);
                    self.skip_ws();
                    match self.peek() {
                        Some(',') => {
                            self.bump();
                        }
                        Some(']') => {}
                        _ => return Err(self.err("oczekiwano ',' albo ']' w liście")),
                    }
                }
            }
            Some('{') => Ok(Value::Map(self.block_body()?)),
            Some(c) if c.is_ascii_digit() || c == '-' => {
                let mut s = String::new();
                while let Some(c) = self.peek() {
                    if c.is_ascii_digit() || c == '.' || c == '-' {
                        s.push(c);
                        self.bump();
                    } else {
                        break;
                    }
                }
                Ok(Value::Num(s))
            }
            Some(_) => {
                let word = self.ident()?;
                match word.as_str() {
                    "true" => Ok(Value::Bool(true)),
                    "false" => Ok(Value::Bool(false)),
                    _ => Ok(Value::Str(word)),
                }
            }
            None => Err(self.err("nieoczekiwany koniec pliku")),
        }
    }
    fn block_body(&mut self) -> Result<Vec<(String, Value)>, String> {
        self.skip_ws();
        if self.bump() != Some('{') {
            return Err(self.err("oczekiwano '{'"));
        }
        let mut pairs: Vec<(String, Value)> = Vec::new();
        loop {
            self.skip_ws();
            match self.peek() {
                Some('}') => {
                    self.bump();
                    return Ok(pairs);
                }
                Some(',') | Some(';') => {
                    self.bump();
                }
                Some(_) => {
                    let key = self.ident()?;
                    self.skip_ws();
                    if self.peek() == Some('=') {
                        self.bump();
                        let v = self.value()?;
                        pairs.push((key, v));
                    } else if self.peek() == Some('{') {
                        let inner = self.block_body()?;
                        pairs.push((key, Value::Map(inner)));
                    } else {
                        return Err(self.err("oczekiwano '=' albo '{' po nazwie"));
                    }
                }
                None => return Err(self.err("niedomknięty blok '{'")),
            }
        }
    }
    fn top(&mut self) -> Result<Vec<(String, Value)>, String> {
        let mut pairs: Vec<(String, Value)> = Vec::new();
        loop {
            self.skip_ws();
            if self.peek().is_none() {
                return Ok(pairs);
            }
            let key = self.ident()?;
            self.skip_ws();
            if self.peek() == Some('=') {
                self.bump();
                let v = self.value()?;
                pairs.push((key, v));
            } else if self.peek() == Some('{') {
                let inner = self.block_body()?;
                pairs.push((key, Value::Map(inner)));
            } else {
                return Err(self.err("oczekiwano '=' albo '{' po nazwie"));
            }
        }
    }
}

fn parse_rdza(text: &str, src_name: &str) -> Result<Value, String> {
    let mut p = RdzaParser {
        chars: text.chars().collect(),
        pos: 0,
        line: 1,
        src_name: src_name.to_string(),
    };
    Ok(Value::Map(p.top()?))
}

// ---------------------------------------------------------------------
// Pakiet CX80
// ---------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardAi {
    Optional,
    Required,
}

#[derive(Debug, Clone)]
pub struct Module {
    pub name: String,
    /// Język fragmentu z manifestu; None dla pomieszanego pliku .cx80
    /// bez nagłówków (składnia miesza się w środku).
    pub language: Option<CoreLanguage>,
    pub label: String,
    pub file: Option<PathBuf>,
    pub source: String,
}

#[derive(Debug, Clone)]
pub struct Package {
    pub name: String,
    pub version: String,
    pub capabilities: Vec<String>,
    pub guard_ai: GuardAi,
    pub strict: bool,
    pub modules: Vec<Module>,
    pub root: PathBuf,
    pub mixed_file: Option<PathBuf>,
    /// Jeden pomieszany program albo błąd parsowania/walidacji
    /// (check pokazuje go jako BLOCK, build/run/emit odmawiają).
    pub program: Result<Program, String>,
}

impl Package {
    pub fn program(&self) -> Result<&Program, String> {
        self.program.as_ref().map_err(|e| e.clone())
    }
}

/// Etykieta wyświetlana dla języka rdzenia (node zamiast javascript).
pub fn lang_label(lang: CoreLanguage) -> &'static str {
    lang.label()
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
        && !name.starts_with('.')
        && !name.contains("..")
}

fn read_text_file(path: &Path) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("{}: nie jest zwykłym plikiem", path.display()));
    }
    if meta.len() > MAX_SOURCE {
        return Err(format!("{}: plik za duży (limit 2 MiB)", path.display()));
    }
    std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn check_module_path(root: &Path, rel: &Path) -> Result<PathBuf, String> {
    if rel.is_absolute() {
        return Err(format!(
            "ścieżka modułu {} jest absolutna — dozwolone tylko względne w projekcie",
            rel.display()
        ));
    }
    for comp in rel.components() {
        match comp {
            Component::Normal(_) | Component::CurDir => {}
            _ => {
                return Err(format!(
                    "ścieżka modułu {} ucieka poza projekt (zakaz '..')",
                    rel.display()
                ))
            }
        }
    }
    let full = root.join(rel);
    let canon_root = root
        .canonicalize()
        .map_err(|e| format!("{}: {e}", root.display()))?;
    let canon = full
        .canonicalize()
        .map_err(|e| format!("moduł {}: {e}", rel.display()))?;
    if !canon.starts_with(&canon_root) {
        return Err(format!(
            "moduł {} prowadzi poza projekt (symlink?) — odrzucony",
            rel.display()
        ));
    }
    Ok(full)
}

/// Składa jeden program z modułów: każdy fragment parsowany
/// frontendem pomieszanej składni, potem merge w jedną przestrzeń
/// nazw i walidacja.
fn build_program(modules: &[Module]) -> Result<Program, String> {
    let mut parts: Vec<(Option<String>, Program)> = Vec::new();
    for m in modules {
        let src_name = m
            .file
            .as_ref()
            .map(|f| f.display().to_string())
            .unwrap_or_else(|| format!("{}.cx80", m.name));
        // fragment modułu parsuje rdzeń jego języka (silnik CX80);
        // plik pomieszany bez języka idzie frontendem x11
        let program = match m.language {
            Some(language) => {
                cores::core_for_language(language).parse_fragment(&m.source, &src_name)
            }
            None => syntax::parse_program(&m.source, &src_name, None),
        }
        .map_err(|e| format!("moduł '{}': {e}", m.name))?;
        parts.push((Some(m.name.clone()), program));
    }
    let mut merged = syntax::merge_programs(parts)?;
    syntax::resolve_and_validate(&mut merged)?;
    Ok(merged)
}

fn parse_manifest(text: &str, root: &Path) -> Result<Package, String> {
    let doc = parse_rdza(text, "Cx80.rdza")?;
    let pkg_block = doc.get("package").cloned().unwrap_or_else(|| doc.clone());
    let name = pkg_block
        .get("name")
        .and_then(|v| v.as_str())
        .ok_or("Cx80.rdza: brak package.name")?
        .to_string();
    if !valid_name(&name) {
        return Err(format!("Cx80.rdza: zła nazwa pakietu '{name}'"));
    }
    let version = pkg_block
        .get("version")
        .and_then(|v| v.as_str())
        .unwrap_or("0.1.0")
        .to_string();
    let mut capabilities: Vec<String> = Vec::new();
    if let Some(Value::Array(items)) = pkg_block.get("capabilities") {
        for item in items {
            let cap = item
                .as_str()
                .ok_or("Cx80.rdza: capabilities muszą być stringami")?
                .to_ascii_lowercase();
            if !CAPABILITIES.contains(&cap.as_str()) {
                return Err(format!(
                    "Cx80.rdza: nieznana capability '{cap}' (znane: {})",
                    CAPABILITIES.join(", ")
                ));
            }
            if !capabilities.contains(&cap) {
                capabilities.push(cap);
            }
        }
    }
    let guard = doc.get("guard").cloned().unwrap_or(Value::Map(Vec::new()));
    let guard_ai = match guard.get("ai").and_then(|v| v.as_str()) {
        None | Some("optional") => GuardAi::Optional,
        Some("required") => GuardAi::Required,
        Some(other) => {
            return Err(format!(
                "Cx80.rdza: guard.ai = \"{other}\" — dozwolone \"optional\" albo \"required\""
            ))
        }
    };
    let strict = guard
        .get("strict")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let modules_value = doc
        .get("modules")
        .ok_or("Cx80.rdza: brak listy modules = [ { name, language, file }, ... ]")?;
    let module_items = match modules_value {
        Value::Array(items) => items,
        _ => return Err("Cx80.rdza: modules musi być listą [ ... ]".into()),
    };
    if module_items.is_empty() {
        return Err("Cx80.rdza: lista modules jest pusta".into());
    }
    let mut modules: Vec<Module> = Vec::new();
    for item in module_items {
        let mname = item
            .get("name")
            .and_then(|v| v.as_str())
            .ok_or("Cx80.rdza: moduł bez name")?
            .to_string();
        if !valid_name(&mname) {
            return Err(format!("Cx80.rdza: zła nazwa modułu '{mname}'"));
        }
        if modules.iter().any(|m: &Module| m.name == mname) {
            return Err(format!("Cx80.rdza: duplikat nazwy modułu '{mname}'"));
        }
        let lang_word = item
            .get("language")
            .and_then(|v| v.as_str())
            .ok_or_else(|| format!("Cx80.rdza: moduł '{mname}' bez language"))?;
        let language = CoreLanguage::from_name(lang_word).ok_or_else(|| {
            format!(
                "Cx80.rdza: moduł '{mname}': nieznany język '{lang_word}' (znane: rust, mould, python, kotlin, node, c, cpp, ruby, go, java, php)"
            )
        })?;
        let file_rel = item
            .get("file")
            .and_then(|v| v.as_str())
            .ok_or_else(|| format!("Cx80.rdza: moduł '{mname}' bez file"))?;
        let rel = PathBuf::from(file_rel);
        let full = check_module_path(root, &rel)
            .map_err(|e| format!("Cx80.rdza: moduł '{mname}': {e}"))?;
        let source = read_text_file(&full)?;
        modules.push(Module {
            name: mname,
            language: Some(language),
            label: lang_label(language).to_string(),
            file: Some(rel),
            source,
        });
    }
    let program = build_program(&modules);
    Ok(Package {
        name,
        version,
        capabilities,
        guard_ai,
        strict,
        modules,
        root: root.to_path_buf(),
        mixed_file: None,
        program,
    })
}

fn load_mixed_file(path: &Path) -> Result<Package, String> {
    let text = read_text_file(path)?;
    let fname = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stem = fname.trim_end_matches(".cx80").to_string();
    let name = if valid_name(&stem) {
        stem.clone()
    } else {
        "cx80-pakiet".to_string()
    };
    let root = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    let modules = vec![Module {
        name: stem,
        language: None,
        label: "cx80".to_string(),
        file: Some(PathBuf::from(&fname)),
        source: text,
    }];
    let program = build_program(&modules);
    Ok(Package {
        name,
        version: "0.1.0".to_string(),
        capabilities: Vec::new(),
        guard_ai: GuardAi::Optional,
        strict: false,
        modules,
        root,
        mixed_file: Some(path.to_path_buf()),
        program,
    })
}

/// Wczytuje pakiet z katalogu (Cx80.rdza albo jedyny plik .cx80),
/// pliku Cx80.rdza albo pomieszanego pliku .cx80.
pub fn load_package(path: &Path) -> Result<Package, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.is_dir() {
        let manifest = path.join("Cx80.rdza");
        if manifest.is_file() {
            let text = read_text_file(&manifest)?;
            return parse_manifest(&text, path);
        }
        // katalog z jednym plikiem .cx80 (np. po unpack)
        let mut cx_files: Vec<PathBuf> = Vec::new();
        if let Ok(entries) = std::fs::read_dir(path) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.extension().map(|e| e == "cx80").unwrap_or(false) {
                    cx_files.push(p);
                }
            }
        }
        if cx_files.len() == 1 {
            return load_mixed_file(&cx_files[0]);
        }
        return Err(format!(
            "{}: brak Cx80.rdza (utwórz projekt: cx80 init NAZWA)",
            path.display()
        ));
    }
    let fname = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    if fname == "Cx80.rdza" {
        let root = path.parent().unwrap_or_else(|| Path::new("."));
        let text = read_text_file(path)?;
        return parse_manifest(&text, root);
    }
    if fname.ends_with(".cx80") {
        return load_mixed_file(path);
    }
    Err(format!(
        "{}: to nie katalog pakietu, Cx80.rdza ani plik .cx80",
        path.display()
    ))
}

// ---------------------------------------------------------------------
// init: projekt z fragmentami 11 języków + pomieszany przyklad.cx80
// ---------------------------------------------------------------------

/// Przykładowy, prawdziwie pomieszany program: funkcja zdefiniowana
/// składnią Pythona, wywołana składnią MOULD i Rusta, jedna zmienna
/// wypisywana składniami wszystkich języków.
pub const PRZYKLAD_CX80: &str = r#"# CX80 — język x11: kuma wszystko, pisze wszystko
# Skladnia wymienia sie miedzy jezykami, jedna przestrzen nazw.

def dodaj(a, b):
    return a + b

# python ustawia
x = 20
// rust doklada, funkcja z pythona wywolana skladnia MOULD
let y = dodaj[x, 22];
print[y]
console.log(y)
puts y
printf("C: %d\n", y)
System.out.println(y)
std::cout << y << std::endl;
fmt.Println("go:", y)
int java_y = y;
System.out.println("java: " + java_y);
echo "php: {$y}";
println!("{}", dodaj(3, 39))
/* kotlin i python tez */
val z = y + 0
println("kotlin: $z")
print(f"python: {z}")
if y > 40
    puts "ruby: y wieksze od 40"
end
for i in 0..3 {
    print[i]
}
"#;

/// Fragmenty modułów init: każdy swoją składnią, razem jeden program.
pub fn init_modules() -> Vec<(&'static str, CoreLanguage, &'static str, &'static str)> {
    vec![
        (
            "rust",
            CoreLanguage::Rust,
            "src/rust.rs",
            "let rust_total = 20 + 22;\nprintln!(\"rust: {}\", rust_total);\n",
        ),
        (
            "mould",
            CoreLanguage::Mould,
            "src/mould.mould",
            "let mould_total = 20 + 22;\nprint[\"mould: \" + mould_total];\n",
        ),
        (
            "python",
            CoreLanguage::Python,
            "src/python.py",
            "python_total = 20 + 22\nprint(f\"python: {python_total}\")\n",
        ),
        (
            "kotlin",
            CoreLanguage::Kotlin,
            "src/kotlin.kt",
            "val kotlin_total = 20 + 22\nprintln(\"kotlin: $kotlin_total\")\n",
        ),
        (
            "node",
            CoreLanguage::Node,
            "src/node.js",
            "let node_total = 20 + 22;\nconsole.log(`node: ${node_total}`);\n",
        ),
        (
            "c",
            CoreLanguage::C,
            "src/c.c",
            "long long c_total = 20 + 22;\nprintf(\"c: %lld\\n\", c_total);\n",
        ),
        (
            "cpp",
            CoreLanguage::Cpp,
            "src/cpp.cpp",
            "long long cpp_total = 20 + 22;\nstd::cout << \"cpp: \" << cpp_total << std::endl;\n",
        ),
        (
            "ruby",
            CoreLanguage::Ruby,
            "src/ruby.rb",
            "ruby_total = 20 + 22\nputs \"ruby: #{ruby_total}\"\n",
        ),
        (
            "go",
            CoreLanguage::Go,
            "src/go.go",
            "go_total := 20 + 22\nfmt.Println(\"go:\", go_total)\n",
        ),
        (
            "java",
            CoreLanguage::Java,
            "src/java.java",
            "int java_total = 20 + 22;\nSystem.out.println(\"java: \" + java_total);\n",
        ),
        (
            "php",
            CoreLanguage::Php,
            "src/php.php",
            "$php_total = 20 + 22;\necho \"php: {$php_total}\";\n",
        ),
    ]
}

pub fn init_project(dir: &Path, force: bool) -> Result<String, String> {
    let name = dir
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "cx80-pakiet".to_string());
    if !valid_name(&name) {
        return Err(format!(
            "zła nazwa projektu '{name}' (litery, cyfry, '-', '_', '.')"
        ));
    }
    if dir.exists() {
        let nonempty = std::fs::read_dir(dir)
            .map(|mut it| it.next().is_some())
            .unwrap_or(false);
        if nonempty && !force {
            return Err(format!(
                "{}: katalog istnieje i nie jest pusty (użyj --force, żeby nadpisać pliki CX80)",
                dir.display()
            ));
        }
    }
    std::fs::create_dir_all(dir.join("src")).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut manifest = String::new();
    manifest.push_str("# Manifest pakietu CX80 — język x11: kuma wszystko, pisze wszystko.\n");
    manifest.push_str("# Moduly to fragmenty JEDNEGO programu, jedna przestrzen nazw:\n");
    manifest.push_str("# zmienna z jednego modulu jest widoczna w nastepnych.\n");
    manifest.push_str("# Straznik: zlom-ai (cx80 check / cx80 guard).\n");
    manifest.push_str("package {\n");
    manifest.push_str(&format!("    name = \"{name}\"\n"));
    manifest.push_str("    version = \"0.1.0\"\n");
    manifest.push_str("    capabilities = []\n");
    manifest.push_str("}\n");
    manifest.push_str("guard {\n");
    manifest.push_str("    ai = \"optional\"\n");
    manifest.push_str("    strict = false\n");
    manifest.push_str("}\n");
    manifest.push_str("modules = [\n");
    for (mname, lang, file, source) in init_modules() {
        manifest.push_str(&format!(
            "    {{ name = \"{mname}\", language = \"{}\", file = \"{file}\" }},\n",
            lang_label(lang)
        ));
        std::fs::write(dir.join(file), source)
            .map_err(|e| format!("{}: {e}", dir.join(file).display()))?;
    }
    manifest.push_str("]\n");
    std::fs::write(dir.join("Cx80.rdza"), manifest)
        .map_err(|e| format!("{}: {e}", dir.join("Cx80.rdza").display()))?;
    std::fs::write(dir.join("przyklad.cx80"), PRZYKLAD_CX80)
        .map_err(|e| format!("{}: {e}", dir.join("przyklad.cx80").display()))?;
    let readme = format!(
        "# {name} (pakiet CX80)\n\nCX80 — język x11: kuma wszystko, pisze wszystko.\n\nModuły w `src/` to fragmenty jednego programu w 11 językach\n(rust, mould, python, kotlin, node, c, cpp, ruby, go, java, php), jedna\nprzestrzeń nazw. `przyklad.cx80` miesza składnię linia po linii.\n\n    cx80 check .              # strażnik zlom-ai + mapa składni\n    cx80 syntax przyklad.cx80 # która linia jaką składnią\n    cx80 run .                # jeden program, 11 linii z 42\n    cx80 run przyklad.cx80\n    cx80 emit rust .          # cały program czystym Rustem\n    cx80 emit python przyklad.cx80\n    cx80 pack . -o {name}.cx80.rdza\n"
    );
    std::fs::write(dir.join("README.md"), readme)
        .map_err(|e| format!("{}: {e}", dir.join("README.md").display()))?;
    Ok(name)
}

// ---------------------------------------------------------------------
// Strażnik zlom-ai: check / guard
// ---------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Info,
    Warn,
    Block,
}

impl Severity {
    pub fn label(&self) -> &'static str {
        match self {
            Severity::Info => "INFO",
            Severity::Warn => "WARN",
            Severity::Block => "BLOCK",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Finding {
    pub severity: Severity,
    pub category: String,
    pub module: Option<String>,
    pub line: Option<usize>,
    pub message: String,
    pub explanation: Option<String>,
    /// Fragment źródła do konsultacji z zlom-ai explain command.
    pub fragment: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Ok,
    Warn,
    Block,
}

impl Verdict {
    pub fn label(&self) -> &'static str {
        match self {
            Verdict::Ok => "OK",
            Verdict::Warn => "WARN",
            Verdict::Block => "BLOCK",
        }
    }
    pub fn exit_code(&self) -> i32 {
        match self {
            Verdict::Ok => 0,
            Verdict::Warn => 1,
            Verdict::Block => 2,
        }
    }
}

#[derive(Debug, Clone)]
pub struct AiStatus {
    pub required: bool,
    pub found: Option<PathBuf>,
    pub consulted: bool,
    pub note: String,
}

#[derive(Debug, Clone)]
pub struct Report {
    pub package: String,
    pub version: String,
    pub verdict: Verdict,
    pub findings: Vec<Finding>,
    pub ai: AiStatus,
    pub syntax_map: Vec<SyntaxEntry>,
}

struct DangerRule {
    capability: &'static str,
    label: &'static str,
    needles: &'static [&'static str],
    explanation: &'static str,
}

const DANGER_RULES: &[DangerRule] = &[
    DangerRule {
        capability: "exec",
        label: "wykonywanie komend/kodu",
        needles: &[
            "os.system", "subprocess", "popen", "exec_cmd", "command::new", "child_process",
            "processbuilder", "runtime.getruntime", "shell_exec", "execsync", "system(",
            "eval(", "exec(", "os/exec", "exec.command", "passthru", "proc_open", "syscall",
        ],
        explanation: "Kod może uruchamiać zewnętrzne komendy albo wykonywać obcy kod. Wymaga jawnej capability \"exec\" w Cx80.rdza.",
    },
    DangerRule {
        capability: "exec",
        label: "destrukcyjna komenda powłoki",
        needles: &["rm -rf", "rm -fr", "mkfs", "dd if=", "curl ", "wget "],
        explanation: "Wzorzec destrukcyjnej komendy (kasowanie/formatowanie/pobieranie i wykonywanie). Wymaga capability \"exec\" i ręcznego sprawdzenia celu.",
    },
    DangerRule {
        capability: "network",
        label: "sieć",
        needles: &[
            "socket", "http://", "https://", "urllib", "reqwest", "tcpstream", "fetch(",
            "open-uri", "requests.", "net::", "net/http", "java.net",
            "file_get_contents(\"http", "file_get_contents('http", "fopen(\"http",
            "include \"http", "include 'http", "require \"http", "require 'http",
            "include_once \"http", "require_once \"http",
        ],
        explanation: "Kod może łączyć się z siecią. Wymaga jawnej capability \"network\" w Cx80.rdza.",
    },
    DangerRule {
        capability: "fs_write",
        label: "zapis/kasowanie plików",
        needles: &[
            "write_file", "file.write", "fs.writefile", "ofstream", "remove_file", "unlink",
            "os.remove", "shutil.rmtree", "fileutils.rm", "std::fs::write", "create_dir",
            "file.delete", "mkdir", "os.create", "os.writefile", "ioutil.writefile",
            "files.write", "file_put_contents", "fwrite", "fopen",
        ],
        explanation: "Kod może zapisywać albo kasować pliki. Wymaga jawnej capability \"fs_write\" w Cx80.rdza.",
    },
    DangerRule {
        capability: "fs_read",
        label: "odczyt plików",
        needles: &[
            "read_file", "file.read", "fs.readfile", "ifstream", "std::fs::read",
            "fileinputstream", "io.read", "os.open", "os.readfile", "ioutil.readfile",
            "files.read", "file_get_contents",
        ],
        explanation: "Kod może czytać pliki spoza pakietu. Wymaga jawnej capability \"fs_read\" w Cx80.rdza.",
    },
    DangerRule {
        capability: "env",
        label: "czytanie zmiennych środowiskowych (sekrety)",
        needles: &[
            "env::var", "os.environ", "getenv", "process.env", "system.getenv", "env[",
            "env_get", "os.getenv", "$_env", "$_server",
        ],
        explanation: "Kod może czytać zmienne środowiskowe, w tym sekrety/tokeny. Wymaga jawnej capability \"env\" w Cx80.rdza.",
    },
];

/// Capability zadeklarowane w źródle MOULD modułu
/// (`capabilities fs_read;` / `permissions = fs_read`).
fn mould_declared_caps(source: &str) -> Vec<String> {
    let mut caps = Vec::new();
    for line in source.lines() {
        let lower = line.to_ascii_lowercase();
        if lower.contains("capabilit") || lower.contains("permissions") {
            for cap in CAPABILITIES {
                if lower.contains(cap) && !caps.contains(&cap.to_string()) {
                    caps.push(cap.to_string());
                }
            }
        }
    }
    caps
}

pub fn find_zlom_ai() -> Option<PathBuf> {
    if let Ok(env_path) = std::env::var("CX80_ZLOM_AI_BIN") {
        let p = PathBuf::from(&env_path);
        // jawne wskazanie: bez fallbacku, strażnik ma być jednoznaczny
        return if is_executable(&p) { Some(p) } else { None };
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidates = [
                dir.join("zlom-ai"),
                dir.join("../zlom-ai"),
                dir.join("../../zlom-ai/target/release/zlom-ai"),
                dir.join("../../zlom-ai/target/debug/zlom-ai"),
            ];
            for cand in candidates {
                if is_executable(&cand) {
                    return Some(cand);
                }
            }
        }
    }
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let cand = dir.join("zlom-ai");
            if is_executable(&cand) {
                return Some(cand);
            }
        }
    }
    None
}

fn is_executable(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|m| m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn run_with_timeout(cmd: &mut Command, timeout: Duration) -> Option<(bool, String)> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().ok()?;
    let mut out_pipe = child.stdout.take();
    let out_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(pipe) = out_pipe.as_mut() {
            let _ = pipe.take(64 * 1024).read_to_end(&mut buf);
        }
        buf
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() > deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => return None,
        }
    };
    let stdout = out_thread.join().unwrap_or_default();
    Some((
        status.success(),
        String::from_utf8_lossy(&stdout).into_owned(),
    ))
}

fn consult_zlom_ai(ai_bin: &Path, fragment: &str) -> Option<String> {
    let frag: String = fragment.chars().take(200).collect();
    let (_, out) = run_with_timeout(
        Command::new(ai_bin)
            .arg("--no-history")
            .arg("explain")
            .arg("command")
            .arg(&frag),
        Duration::from_secs(5),
    )?;
    let trimmed = out.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.chars().take(600).collect())
    }
}

/// Audyt pakietu przez strażnika. Niczego nie wykonuje z kodu pakietu;
/// jedyny uruchamiany program to zlom-ai explain (analiza tekstu).
pub fn check_package(path: &Path, require_ai_flag: bool) -> Report {
    let pkg = match load_package(path) {
        Ok(pkg) => pkg,
        Err(e) => {
            let ai_found = find_zlom_ai();
            return Report {
                package: path.display().to_string(),
                version: "-".to_string(),
                verdict: Verdict::Block,
                findings: vec![Finding {
                    severity: Severity::Block,
                    category: "manifest".to_string(),
                    module: None,
                    line: None,
                    message: e,
                    explanation: None,
                    fragment: None,
                }],
                ai: AiStatus {
                    required: require_ai_flag,
                    found: ai_found,
                    consulted: false,
                    note: "pakiet nie wczytał się, strażnik nie konsultował znalezisk".to_string(),
                },
                syntax_map: Vec::new(),
            };
        }
    };
    check_loaded(&pkg, require_ai_flag)
}

pub fn check_loaded(pkg: &Package, require_ai_flag: bool) -> Report {
    let mut findings: Vec<Finding> = Vec::new();
    // 1. pomieszana składnia / jedna przestrzeń nazw / duplikaty funkcji
    let syntax_map = match &pkg.program {
        Ok(program) => {
            // kontrolne tłumaczenie kanonicznego Pythona na Rust
            let canonical = syntax::to_canonical_python(program);
            if let Err(e) = translations::translate(&canonical, Language::Python, Language::Rust) {
                findings.push(Finding {
                    severity: Severity::Block,
                    category: "tlumaczenie".to_string(),
                    module: None,
                    line: e.line,
                    message: format!("program nie tłumaczy się na Rust przez Translations: {e}"),
                    explanation: None,
                    fragment: None,
                });
            }
            program.map.clone()
        }
        Err(e) => {
            findings.push(Finding {
                severity: Severity::Block,
                category: "skladnia".to_string(),
                module: None,
                line: None,
                message: e.clone(),
                explanation: Some(
                    "Pomieszana składnia poza podzbiorem CX80 albo duplikat funkcji w jednej przestrzeni nazw. Mapa: cx80 syntax."
                        .to_string(),
                ),
                fragment: None,
            });
            Vec::new()
        }
    };
    // 2. skan niebezpiecznych wzorców względem capability
    for module in &pkg.modules {
        let mut declared: Vec<String> = pkg.capabilities.clone();
        if module.language == Some(CoreLanguage::Mould) {
            for cap in mould_declared_caps(&module.source) {
                if !declared.contains(&cap) {
                    declared.push(cap);
                }
            }
        }
        for (idx, raw_line) in module.source.lines().enumerate() {
            let lower = raw_line.to_ascii_lowercase();
            for rule in DANGER_RULES {
                if rule.needles.iter().any(|n| lower.contains(n)) {
                    let has_cap = declared.iter().any(|c| c == rule.capability);
                    let severity = if has_cap {
                        Severity::Warn
                    } else {
                        Severity::Block
                    };
                    findings.push(Finding {
                        severity,
                        category: rule.capability.to_string(),
                        module: Some(module.name.clone()),
                        line: Some(idx + 1),
                        message: format!(
                            "{} (capability \"{}\" {})",
                            rule.label,
                            rule.capability,
                            if has_cap {
                                "zadeklarowana"
                            } else {
                                "NIE zadeklarowana w Cx80.rdza"
                            }
                        ),
                        explanation: Some(rule.explanation.to_string()),
                        fragment: Some(raw_line.trim().to_string()),
                    });
                    break; // jedno znalezisko na linię wystarczy
                }
            }
        }
    }
    // 3. strażnik zlom-ai
    let required = require_ai_flag || pkg.guard_ai == GuardAi::Required;
    let ai_found = find_zlom_ai();
    let mut consulted = false;
    let note = match &ai_found {
        Some(bin) => {
            let mut count = 0;
            for finding in findings.iter_mut() {
                if count >= 10 {
                    break;
                }
                if let Some(fragment) = &finding.fragment {
                    if let Some(explanation) = consult_zlom_ai(bin, fragment) {
                        finding.explanation = Some(format!("zlom-ai: {explanation}"));
                        consulted = true;
                        count += 1;
                    }
                }
            }
            if consulted {
                format!(
                    "zlom-ai ({}) skonsultował {count} znalezisk przez explain command",
                    bin.display()
                )
            } else {
                format!(
                    "zlom-ai ({}) obecny, brak niebezpiecznych znalezisk do konsultacji",
                    bin.display()
                )
            }
        }
        None => {
            if required {
                findings.push(Finding {
                    severity: Severity::Block,
                    category: "straznik".to_string(),
                    module: None,
                    line: None,
                    message:
                        "strażnik zlom-ai wymagany (--require-ai / guard.ai = \"required\"), ale nie znaleziono binarki zlom-ai — bez niego pakiet nie przechodzi"
                            .to_string(),
                    explanation: Some(
                        "Zbuduj zlom-ai (Programs/zlom-ai) albo wskaż CX80_ZLOM_AI_BIN=/sciezka/zlom-ai."
                            .to_string(),
                    ),
                    fragment: None,
                });
                "zlom-ai nie znaleziony, a jest wymagany: BLOCK".to_string()
            } else {
                findings.push(Finding {
                    severity: Severity::Info,
                    category: "straznik".to_string(),
                    module: None,
                    line: None,
                    message:
                        "zlom-ai nie znaleziony: działają wbudowane reguły CX80 (zbuduj Programs/zlom-ai albo ustaw CX80_ZLOM_AI_BIN; --require-ai wymusza strażnika)"
                            .to_string(),
                    explanation: None,
                    fragment: None,
                });
                "zlom-ai nie znaleziony, wbudowane reguły".to_string()
            }
        }
    };
    // 4. strict: WARN eskaluje do BLOCK
    if pkg.strict {
        for finding in findings.iter_mut() {
            if finding.severity == Severity::Warn {
                finding.severity = Severity::Block;
                finding.message.push_str(" [strict: WARN -> BLOCK]");
            }
        }
    }
    let verdict = if findings.iter().any(|f| f.severity == Severity::Block) {
        Verdict::Block
    } else if findings.iter().any(|f| f.severity == Severity::Warn) {
        Verdict::Warn
    } else {
        Verdict::Ok
    };
    Report {
        package: pkg.name.clone(),
        version: pkg.version.clone(),
        verdict,
        findings,
        ai: AiStatus {
            required,
            found: ai_found,
            consulted,
            note,
        },
        syntax_map,
    }
}

fn json_escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

pub fn report_json(report: &Report) -> String {
    let mut s = String::new();
    s.push_str("{\n");
    s.push_str(&format!(
        "  \"package\": \"{}\",\n  \"version\": \"{}\",\n  \"verdict\": \"{}\",\n  \"exit_code\": {},\n",
        json_escape(&report.package),
        json_escape(&report.version),
        report.verdict.label(),
        report.verdict.exit_code()
    ));
    s.push_str(&format!(
        "  \"ai\": {{\"required\": {}, \"found\": {}, \"consulted\": {}, \"note\": \"{}\"}},\n",
        report.ai.required,
        match &report.ai.found {
            Some(p) => format!("\"{}\"", json_escape(&p.display().to_string())),
            None => "null".to_string(),
        },
        report.ai.consulted,
        json_escape(&report.ai.note)
    ));
    s.push_str("  \"findings\": [");
    for (i, f) in report.findings.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&format!(
            "\n    {{\"severity\": \"{}\", \"category\": \"{}\", \"module\": {}, \"line\": {}, \"message\": \"{}\", \"explanation\": {}}}",
            f.severity.label(),
            json_escape(&f.category),
            match &f.module {
                Some(m) => format!("\"{}\"", json_escape(m)),
                None => "null".to_string(),
            },
            match f.line {
                Some(l) => l.to_string(),
                None => "null".to_string(),
            },
            json_escape(&f.message),
            match &f.explanation {
                Some(e) => format!("\"{}\"", json_escape(e)),
                None => "null".to_string(),
            }
        ));
    }
    if !report.findings.is_empty() {
        s.push_str("\n  ");
    }
    s.push_str("],\n  \"syntax_map\": [");
    for (i, e) in report.syntax_map.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&format!(
            "\n    {{\"line\": {}, \"origin\": \"{}\", \"kind\": \"{}\", \"module\": {}}}",
            e.line,
            json_escape(&e.origin),
            json_escape(&e.kind),
            match &e.module {
                Some(m) => format!("\"{}\"", json_escape(m)),
                None => "null".to_string(),
            }
        ));
    }
    if !report.syntax_map.is_empty() {
        s.push_str("\n  ");
    }
    s.push_str("]\n}\n");
    s
}

pub fn report_text(report: &Report) -> String {
    let mut s = String::new();
    s.push_str(&format!(
        "CX80 check: {} {} — werdykt {}\n",
        report.package,
        report.version,
        report.verdict.label()
    ));
    s.push_str(&format!("strażnik: {}\n", report.ai.note));
    if report.findings.is_empty() {
        s.push_str("znaleziska: brak\n");
    } else {
        for f in &report.findings {
            let loc = match (&f.module, f.line) {
                (Some(m), Some(l)) => format!("{m}:{l}"),
                (Some(m), None) => m.clone(),
                (None, Some(l)) => format!("linia {l}"),
                (None, None) => "-".to_string(),
            };
            s.push_str(&format!(
                "[{}] {} {}: {}\n",
                f.severity.label(),
                f.category,
                loc,
                f.message
            ));
            if let Some(explanation) = &f.explanation {
                for line in explanation.lines() {
                    s.push_str(&format!("    {line}\n"));
                }
            }
        }
    }
    if !report.syntax_map.is_empty() {
        s.push_str("mapa składni (linia: składnia — rodzaj):\n");
        for e in &report.syntax_map {
            let module = e
                .module
                .as_ref()
                .map(|m| format!("{m}:"))
                .unwrap_or_default();
            s.push_str(&format!(
                "  {module}{}: {} — {}\n",
                e.line, e.origin, e.kind
            ));
        }
        let summary = syntax::syntax_summary(&report.syntax_map);
        if !summary.is_empty() {
            let parts: Vec<String> = summary
                .iter()
                .map(|(origin, count)| format!("{origin} x{count}"))
                .collect();
            s.push_str(&format!("składnie w programie: {}\n", parts.join(", ")));
        }
    }
    s
}

// ---------------------------------------------------------------------
// emit / build / run: jeden program
// ---------------------------------------------------------------------

/// Cały pomieszany program w czystej składni wybranego języka:
/// AST -> kanoniczny Python -> Translations -> język docelowy.
/// Skrypty język2język Translations zostają bez zmian; CX80 tylko
/// korzysta z tej samej biblioteki.
pub fn emit_program(pkg: &Package, target: CoreLanguage) -> Result<String, String> {
    Engine::new().emit_package(pkg, target)
}

fn rustc_path() -> String {
    std::env::var("CX80_RUSTC")
        .or_else(|_| std::env::var("RUSTC"))
        .unwrap_or_else(|_| "rustc".to_string())
}

/// Preludium wstrzykiwane do wygenerowanego Rusta: input()/read_line()
/// czytają linię ze stdin (dane do programu przez pipe).
const RUST_PRELUDE: &str = r#"
fn read_line() -> String {
    use std::io::BufRead;
    let mut s = String::new();
    let _ = std::io::stdin().lock().read_line(&mut s);
    s.trim_end_matches('\n').trim_end_matches('\r').to_string()
}
fn input() -> String {
    read_line()
}
"#;

pub struct BuildOutput {
    pub dir: PathBuf,
    pub binary: PathBuf,
    pub rust_source: PathBuf,
    pub descriptor: PathBuf,
}

/// Buduje jeden binarny program: pomieszana składnia -> kanoniczny
/// Python -> Rust (Translations) -> rustc. Wyniki w build/:
/// <nazwa>.rs, binarka <nazwa>, deskryptor <nazwa>.rdza z SHA-256.
pub fn build_package(pkg: &Package, out_dir: Option<&Path>) -> Result<BuildOutput, String> {
    let program = pkg.program()?;
    let canonical = syntax::to_canonical_python(program);
    let mut rust = translations::translate(&canonical, Language::Python, Language::Rust)
        .map_err(|e| format!("tłumaczenie na Rust: {e}"))?;
    if !rust.contains("fn input(") && !rust.contains("fn read_line(") {
        rust.push_str(RUST_PRELUDE);
    }
    let dir = out_dir
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| pkg.root.join("build"));
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let rust_source = dir.join(format!("{}.rs", pkg.name));
    std::fs::write(&rust_source, &rust).map_err(|e| format!("{}: {e}", rust_source.display()))?;
    let binary = dir.join(&pkg.name);
    let rustc = rustc_path();
    let output = Command::new(&rustc)
        .arg("--edition=2021")
        .arg("-Awarnings")
        .arg("-O")
        .arg("-o")
        .arg(&binary)
        .arg(&rust_source)
        .output()
        .map_err(|e| {
            format!(
                "nie mogę uruchomić rustc ('{rustc}'): {e} — zainstaluj Rust albo ustaw CX80_RUSTC"
            )
        })?;
    if !output.status.success() {
        return Err(format!(
            "rustc odrzucił wygenerowany program ({}):\n{}",
            rust_source.display(),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let binary_real = if binary.is_file() {
        binary.clone()
    } else if dir.join(format!("{}.exe", pkg.name)).is_file() {
        dir.join(format!("{}.exe", pkg.name))
    } else {
        binary.clone()
    };
    // deskryptor pakietu .rdza z sumami SHA-256
    let mut descriptor = String::new();
    descriptor.push_str("# Deskryptor builda CX80 (jeden program, składnia x11).\n");
    descriptor.push_str("package {\n");
    descriptor.push_str(&format!("    name = \"{}\"\n", pkg.name));
    descriptor.push_str(&format!("    version = \"{}\"\n", pkg.version));
    descriptor.push_str(&format!(
        "    canonical_python_sha256 = \"{}\"\n",
        sha256_hex(canonical.as_bytes())
    ));
    descriptor.push_str(&format!(
        "    rust_sha256 = \"{}\"\n",
        sha256_hex(rust.as_bytes())
    ));
    let binary_bytes = std::fs::read(&binary_real).unwrap_or_default();
    descriptor.push_str(&format!(
        "    binary_sha256 = \"{}\"\n",
        sha256_hex(&binary_bytes)
    ));
    descriptor.push_str("}\n");
    descriptor.push_str("modules = [\n");
    for m in &pkg.modules {
        descriptor.push_str(&format!(
            "    {{ name = \"{}\", language = \"{}\", source_sha256 = \"{}\" }},\n",
            m.name,
            m.label,
            sha256_hex(m.source.as_bytes())
        ));
    }
    descriptor.push_str("]\n");
    let summary = syntax::syntax_summary(&program.map);
    descriptor.push_str("syntax = [\n");
    for (origin, count) in summary {
        descriptor.push_str(&format!(
            "    {{ origin = \"{origin}\", lines = {count} }},\n"
        ));
    }
    descriptor.push_str("]\n");
    let descriptor_path = dir.join(format!("{}.rdza", pkg.name));
    std::fs::write(&descriptor_path, descriptor)
        .map_err(|e| format!("{}: {e}", descriptor_path.display()))?;
    Ok(BuildOutput {
        dir,
        binary: binary_real,
        rust_source,
        descriptor: descriptor_path,
    })
}

/// Uruchamia zbudowany program; stdin/stdout/stderr dziedziczone,
/// więc `echo dane | cx80 run` karmi input(). Zwraca kod wyjścia.
pub fn run_binary(binary: &Path, args: &[String]) -> Result<i32, String> {
    let status = Command::new(binary)
        .args(args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .map_err(|e| format!("{}: {e}", binary.display()))?;
    Ok(status.code().unwrap_or(1))
}

// ---------------------------------------------------------------------
// guard --watch
// ---------------------------------------------------------------------

fn package_fingerprint(pkg: &Package) -> String {
    let mut data = Vec::new();
    for m in &pkg.modules {
        data.extend_from_slice(m.name.as_bytes());
        data.extend_from_slice(m.source.as_bytes());
    }
    data.extend_from_slice(pkg.capabilities.join(",").as_bytes());
    sha256_hex(&data)
}

fn guard_log_path() -> Result<PathBuf, String> {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .map_err(|_| "brak HOME: nie wiem, gdzie zapisać ~/.cx80/guard.log".to_string())?;
    Ok(PathBuf::from(home).join(".cx80").join("guard.log"))
}

fn append_guard_log(line: &str) -> Result<(), String> {
    let path = guard_log_path()?;
    if let Some(dir) = path.parent() {
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
            .create(dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts
        .open(&path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    writeln!(file, "{line}").map_err(|e| format!("{}: {e}", path.display()))
}

/// Strażnik w trybie watch: audyt teraz i po każdej zmianie plików
/// pakietu (polling hashy), log ~/.cx80/guard.log. `once` = jeden
/// audyt (do testów/skryptów). Zwraca kod werdyktu ostatniego audytu.
pub fn guard_watch(
    path: &Path,
    require_ai: bool,
    interval_secs: u64,
    once: bool,
    json: bool,
) -> Result<i32, String> {
    let mut last_fingerprint: Option<String> = None;
    loop {
        let fingerprint = load_package(path)
            .map(|pkg| package_fingerprint(&pkg))
            .unwrap_or_else(|e| format!("blad:{e}"));
        if last_fingerprint.as_deref() != Some(fingerprint.as_str()) {
            let report = check_package(path, require_ai);
            if json {
                print!("{}", report_json(&report));
            } else {
                print!("{}", report_text(&report));
            }
            let _ = std::io::stdout().flush();
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            append_guard_log(&format!(
                "{stamp} {} {} werdykt={} znaleziska={}",
                report.package,
                path.display(),
                report.verdict.label(),
                report.findings.len()
            ))?;
            last_fingerprint = Some(fingerprint);
            if once {
                return Ok(report.verdict.exit_code());
            }
        } else if once {
            return Ok(0);
        }
        std::thread::sleep(Duration::from_secs(interval_secs.max(1)));
    }
}

// ---------------------------------------------------------------------
// pack / unpack / verify: jeden plik .cx80.rdza ze wszystkimi językami
// ---------------------------------------------------------------------

/// Pliki wchodzące do paczki: manifest + moduły + dodatki z korzenia
/// (*.cx80, README.md); dla pomieszanego pliku .cx80 tylko on sam.
fn pack_files(pkg: &Package) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    if let Some(mixed) = &pkg.mixed_file {
        if let Ok(bytes) = std::fs::read(mixed) {
            let name = mixed
                .file_name()
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("przyklad.cx80"));
            files.push((name, bytes));
        }
        return files;
    }
    if let Ok(bytes) = std::fs::read(pkg.root.join("Cx80.rdza")) {
        files.push((PathBuf::from("Cx80.rdza"), bytes));
    }
    for m in &pkg.modules {
        if let Some(file) = &m.file {
            files.push((file.clone(), m.source.clone().into_bytes()));
        }
    }
    if let Ok(entries) = std::fs::read_dir(&pkg.root) {
        let mut extras: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && (p.extension().map(|e| e == "cx80").unwrap_or(false)
                        || p.file_name().map(|n| n == "README.md").unwrap_or(false))
            })
            .collect();
        extras.sort();
        for extra in extras {
            if let (Some(name), Ok(bytes)) = (extra.file_name(), std::fs::read(&extra)) {
                let rel = PathBuf::from(name);
                if !files.iter().any(|(f, _)| f == &rel) {
                    files.push((rel, bytes));
                }
            }
        }
    }
    files
}

/// Format paczki (tekstowe nagłówki + surowe bajty plików):
/// CX80-PACKAGE 1 / name: / version: / file: <sciezka> <rozmiar> <sha256>
/// <bajty pliku> / end
pub fn pack_package(pkg: &Package, out: &Path) -> Result<usize, String> {
    let files = pack_files(pkg);
    if files.is_empty() {
        return Err("brak plików do spakowania".into());
    }
    let mut data: Vec<u8> = Vec::new();
    data.extend_from_slice(b"CX80-PACKAGE 1\n");
    data.extend_from_slice(format!("name: {}\n", pkg.name).as_bytes());
    data.extend_from_slice(format!("version: {}\n", pkg.version).as_bytes());
    for (rel, bytes) in &files {
        data.extend_from_slice(
            format!(
                "file: {} {} {}\n",
                rel.display(),
                bytes.len(),
                sha256_hex(bytes)
            )
            .as_bytes(),
        );
        data.extend_from_slice(bytes);
        data.push(b'\n');
    }
    data.extend_from_slice(b"end\n");
    std::fs::write(out, &data).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(files.len())
}

pub struct PackEntry {
    pub path: PathBuf,
    pub sha256: String,
    pub bytes: Vec<u8>,
}

pub struct Pack {
    pub name: String,
    pub version: String,
    pub entries: Vec<PackEntry>,
}

pub fn read_pack(path: &Path) -> Result<Pack, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.len() > MAX_PACK {
        return Err(format!("{}: paczka za duża (limit 64 MiB)", path.display()));
    }
    let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse_pack(&data)
}

fn parse_pack(data: &[u8]) -> Result<Pack, String> {
    let mut pos = 0usize;
    let read_line = |pos: &mut usize| -> Result<String, String> {
        let start = *pos;
        while *pos < data.len() && data[*pos] != b'\n' {
            *pos += 1;
        }
        if *pos >= data.len() {
            return Err("paczka CX80: nieoczekiwany koniec pliku".into());
        }
        let line = String::from_utf8_lossy(&data[start..*pos]).into_owned();
        *pos += 1;
        Ok(line)
    };
    let magic = read_line(&mut pos)?;
    if magic != "CX80-PACKAGE 1" {
        return Err("to nie jest paczka CX80 (brak nagłówka CX80-PACKAGE 1)".into());
    }
    let mut name = String::new();
    let mut version = String::new();
    let mut entries: Vec<PackEntry> = Vec::new();
    loop {
        let line = read_line(&mut pos)?;
        if line == "end" {
            break;
        }
        if let Some(rest) = line.strip_prefix("name: ") {
            name = rest.to_string();
        } else if let Some(rest) = line.strip_prefix("version: ") {
            version = rest.to_string();
        } else if let Some(rest) = line.strip_prefix("file: ") {
            let mut parts = rest.rsplitn(3, ' ');
            let sha = parts.next().unwrap_or_default().to_string();
            let size: usize = parts
                .next()
                .and_then(|s| s.parse().ok())
                .ok_or("paczka CX80: zły rozmiar pliku w nagłówku")?;
            let rel = parts.next().unwrap_or_default().to_string();
            if rel.is_empty() || sha.len() != 64 {
                return Err("paczka CX80: zły nagłówek pliku".into());
            }
            if pos + size > data.len() {
                return Err("paczka CX80: plik urwany w połowie".into());
            }
            let bytes = data[pos..pos + size].to_vec();
            pos += size;
            if pos < data.len() && data[pos] == b'\n' {
                pos += 1;
            }
            entries.push(PackEntry {
                path: PathBuf::from(rel),
                sha256: sha,
                bytes,
            });
        } else {
            return Err(format!("paczka CX80: nieznana linia nagłówka '{line}'"));
        }
    }
    if entries.is_empty() {
        return Err("paczka CX80: brak plików".into());
    }
    Ok(Pack {
        name,
        version,
        entries,
    })
}

fn safe_pack_path(rel: &Path) -> Result<(), String> {
    if rel.is_absolute() {
        return Err(format!(
            "paczka CX80: absolutna ścieżka {} — odrzucona",
            rel.display()
        ));
    }
    for comp in rel.components() {
        match comp {
            Component::Normal(_) | Component::CurDir => {}
            _ => {
                return Err(format!(
                    "paczka CX80: ścieżka {} ucieka poza katalog (path traversal) — odrzucona",
                    rel.display()
                ))
            }
        }
    }
    Ok(())
}

/// Weryfikuje sumy SHA-256 i spójność paczki (manifest + moduły
/// albo plik .cx80 parsujący się jako program). Zwraca listę błędów;
/// pusta = paczka dobra. Sumy wykrywają podmianę/uszkodzenie, ale
/// bez klucza podpisu atakujący może przeliczyć sumy (uczciwy limit).
pub fn verify_pack(path: &Path) -> Result<Vec<String>, String> {
    let pack = read_pack(path)?;
    let mut errors: Vec<String> = Vec::new();
    for entry in &pack.entries {
        if let Err(e) = safe_pack_path(&entry.path) {
            errors.push(e);
        }
        let actual = sha256_hex(&entry.bytes);
        if actual != entry.sha256 {
            errors.push(format!(
                "{}: suma SHA-256 się nie zgadza (podmiana albo uszkodzenie)",
                entry.path.display()
            ));
        }
    }
    // spójność: manifest wymienia moduły obecne w paczce / .cx80 się parsuje
    if let Some(manifest) = pack
        .entries
        .iter()
        .find(|e| e.path == Path::new("Cx80.rdza"))
    {
        let text = String::from_utf8_lossy(&manifest.bytes).into_owned();
        match parse_rdza(&text, "Cx80.rdza") {
            Ok(doc) => {
                if let Some(Value::Array(items)) = doc.get("modules") {
                    for item in items {
                        if let Some(file) = item.get("file").and_then(|v| v.as_str()) {
                            if !pack.entries.iter().any(|e| e.path == Path::new(file)) {
                                errors
                                    .push(format!("Cx80.rdza: moduł {file} nie ma pliku w paczce"));
                            }
                        }
                    }
                }
            }
            Err(e) => errors.push(e),
        }
    } else if let Some(mixed) = pack
        .entries
        .iter()
        .find(|e| e.path.extension().map(|x| x == "cx80").unwrap_or(false))
    {
        let text = String::from_utf8_lossy(&mixed.bytes).into_owned();
        if let Err(e) = syntax::parse_program(&text, &mixed.path.display().to_string(), None) {
            errors.push(e);
        }
    } else {
        errors.push("paczka bez Cx80.rdza ani pliku .cx80".to_string());
    }
    Ok(errors)
}

pub fn unpack_pack(path: &Path, target: Option<&Path>, force: bool) -> Result<PathBuf, String> {
    let pack = read_pack(path)?;
    for entry in &pack.entries {
        safe_pack_path(&entry.path)?;
        if sha256_hex(&entry.bytes) != entry.sha256 {
            return Err(format!(
                "{}: suma SHA-256 się nie zgadza — nie rozpakowuję podmienionej paczki",
                entry.path.display()
            ));
        }
    }
    let dir = target.map(|p| p.to_path_buf()).unwrap_or_else(|| {
        PathBuf::from(if valid_name(&pack.name) {
            &pack.name
        } else {
            "cx80-pakiet"
        })
    });
    if dir.exists() && !force {
        let nonempty = std::fs::read_dir(&dir)
            .map(|mut it| it.next().is_some())
            .unwrap_or(false);
        if nonempty {
            return Err(format!(
                "{}: katalog istnieje i nie jest pusty (użyj --force)",
                dir.display()
            ));
        }
    }
    for entry in &pack.entries {
        let dest = dir.join(&entry.path);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::write(&dest, &entry.bytes).map_err(|e| format!("{}: {e}", dest.display()))?;
    }
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_known_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn przyklad_parses_and_emits_all_languages() {
        let dir = std::env::temp_dir().join(format!("cx80-unit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("przyklad.cx80");
        std::fs::write(&file, PRZYKLAD_CX80).unwrap();
        let pkg = load_package(&file).unwrap();
        for lang in CoreLanguage::all() {
            let emitted = emit_program(&pkg, lang).unwrap();
            assert!(!emitted.is_empty(), "emit {}", lang_label(lang));
            assert!(emitted.contains("dodaj"), "emit {}", lang_label(lang));
            match lang {
                CoreLanguage::Go => {
                    assert!(emitted.contains("package main"), "{emitted}");
                    assert!(emitted.contains("func main()"), "{emitted}");
                }
                CoreLanguage::Java => {
                    assert!(emitted.contains("public class Main"), "{emitted}");
                    assert!(emitted.contains("public static void main"), "{emitted}");
                }
                CoreLanguage::Php => {
                    assert!(emitted.starts_with("<?php"), "{emitted}");
                }
                _ => {}
            }
            if matches!(
                lang,
                CoreLanguage::Go | CoreLanguage::Java | CoreLanguage::Php
            ) {
                cores::core_for_language(lang)
                    .parse(&emitted, "emit-roundtrip")
                    .unwrap_or_else(|e| {
                        panic!("emit {} reparse: {e}\n{emitted}", lang_label(lang))
                    });
            }
            // emit python i mould da się z powrotem przetłumaczyć przez
            // Translations; emit rust dowodzi kompilacja rustc w
            // build/run (zagnieżdżony format! jest poza podzbiorem
            // parsera Rusta w Translations, podobnie String() w node)
            if matches!(lang, CoreLanguage::Python | CoreLanguage::Mould) {
                translations::translate(&emitted, lang.translations().unwrap(), Language::Rust)
                    .unwrap_or_else(|e| panic!("emit {} nie parsuje się: {e}", lang_label(lang)));
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

//! Universal FFI: wspólna warstwa wywoływania bibliotek współdzielonych
//! (.so) z Rust/ZLOM/Translations. Deskryptor C ABI w formacie .rdza:
//!
//! ```text
//! ffi {
//!     library = "libwitaj.so"
//!     function dodaj { args = ["i64", "i64"] returns = "i64" }
//!     function powitaj { args = ["string"] returns = "string" }
//! }
//! ```
//!
//! Mapowanie typów: i32/i64/f64/bool/string/bytes/ptr/void.
//! Wywołanie przez dlopen/dlsym (FFI do libc, zero zależności).
//! UWAGA: wywołanie obcego kodu jest z natury unsafe — deskryptor musi
//! odpowiadać prawdziwej sygnaturze, inaczej UB. Ładuj tylko zaufane .so
//! (podpisane w Module Registry, `rdza module verify`).

use std::ffi::{c_char, c_void, CString};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FfiType {
    I32,
    I64,
    F64,
    Bool,
    Str,
    Bytes,
    Ptr,
    Void,
}
impl FfiType {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "i32" | "int" | "c_int" => Self::I32,
            "i64" | "long" | "c_long" => Self::I64,
            "f64" | "double" => Self::F64,
            "bool" => Self::Bool,
            "string" | "str" | "cstr" | "char*" => Self::Str,
            "bytes" | "buffer" => Self::Bytes,
            "ptr" | "pointer" | "void*" => Self::Ptr,
            "void" | "()" => Self::Void,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::I32 => "i32",
            Self::I64 => "i64",
            Self::F64 => "f64",
            Self::Bool => "bool",
            Self::Str => "string",
            Self::Bytes => "bytes",
            Self::Ptr => "ptr",
            Self::Void => "void",
        }
    }
    pub fn rust_type(self) -> &'static str {
        match self {
            Self::I32 => "i32",
            Self::I64 => "i64",
            Self::F64 => "f64",
            Self::Bool => "bool",
            Self::Str => "*const c_char",
            Self::Bytes => "*const u8",
            Self::Ptr => "*mut c_void",
            Self::Void => "()",
        }
    }
    pub fn python_type(self) -> &'static str {
        match self {
            Self::I32 => "ctypes.c_int32",
            Self::I64 => "ctypes.c_int64",
            Self::F64 => "ctypes.c_double",
            Self::Bool => "ctypes.c_bool",
            Self::Str => "ctypes.c_char_p",
            Self::Bytes => "ctypes.c_char_p",
            Self::Ptr => "ctypes.c_void_p",
            Self::Void => "None",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    I32(i32),
    I64(i64),
    F64(f64),
    Bool(bool),
    Str(String),
    Bytes(Vec<u8>),
    Ptr(usize),
    Void,
}
impl Value {
    pub fn parse(ty: FfiType, text: &str) -> Result<Self, String> {
        Ok(match ty {
            FfiType::I32 => Value::I32(text.parse().map_err(|_| format!("nie i32: {text}"))?),
            FfiType::I64 => Value::I64(text.parse().map_err(|_| format!("nie i64: {text}"))?),
            FfiType::F64 => Value::F64(text.parse().map_err(|_| format!("nie f64: {text}"))?),
            FfiType::Bool => Value::Bool(matches!(text, "true" | "1" | "yes")),
            FfiType::Str => Value::Str(text.to_string()),
            FfiType::Bytes => Value::Bytes(text.as_bytes().to_vec()),
            FfiType::Ptr => Value::Ptr(text.parse().map_err(|_| format!("nie ptr: {text}"))?),
            FfiType::Void => Value::Void,
        })
    }
    pub fn display(&self) -> String {
        match self {
            Value::I32(v) => v.to_string(),
            Value::I64(v) => v.to_string(),
            Value::F64(v) => v.to_string(),
            Value::Bool(v) => v.to_string(),
            Value::Str(s) => s.clone(),
            Value::Bytes(b) => String::from_utf8_lossy(b).into(),
            Value::Ptr(p) => format!("0x{p:x}"),
            Value::Void => String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct FfiFunction {
    pub name: String,
    pub args: Vec<FfiType>,
    pub returns: FfiType,
}
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FfiDescriptor {
    pub library: String,
    pub functions: Vec<FfiFunction>,
}

fn name_len(rest: &str) -> usize {
    rest.split_whitespace().next().map(|n| n.len()).unwrap_or(0)
}
fn split_kv(tail: &str) -> Vec<String> {
    // Dziel "args = [...] returns = \"i64\"" na pary klucz = wartość.
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0i32;
    let mut in_str = false;
    let words: Vec<&str> = tail.split_whitespace().collect();
    let mut i = 0;
    while i < words.len() {
        if (words[i] == "args"
            || words[i] == "returns"
            || words[i] == "return"
            || words[i] == "library")
            && !cur.is_empty()
            && depth == 0
            && !in_str
        {
            out.push(cur.trim().to_string());
            cur = String::new();
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(words[i]);
        for c in words[i].chars() {
            match c {
                '[' => depth += 1,
                ']' => depth -= 1,
                '"' => in_str = !in_str,
                _ => {}
            }
        }
        i += 1;
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().trim_end_matches('}').trim().to_string());
    }
    out
}
fn apply_kv(
    desc: &mut FfiDescriptor,
    current: &mut Option<FfiFunction>,
    line: &str,
) -> Result<(), String> {
    if let Some((key, val)) = line.split_once('=') {
        let (key, val) = (key.trim(), val.trim().trim_end_matches('}').trim());
        let unq = val.trim_matches('"');
        match (key, current) {
            ("library", _) => desc.library = unq.to_string(),
            ("args", Some(f)) => {
                for t in val
                    .trim_matches(|c| c == '[' || c == ']')
                    .split(',')
                    .map(|s| s.trim().trim_matches('"'))
                    .filter(|s| !s.is_empty())
                {
                    f.args
                        .push(FfiType::parse(t).ok_or_else(|| format!("ffi: nieznany typ {t}"))?);
                }
            }
            ("returns" | "return", Some(f)) => {
                f.returns =
                    FfiType::parse(unq).ok_or_else(|| format!("ffi: nieznany typ {unq}"))?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// Parser deskryptora .rdza (podzbiór formatu: bloki, stringi, listy).
pub fn parse_descriptor(text: &str) -> Result<FfiDescriptor, String> {
    let mut desc = FfiDescriptor::default();
    let mut current: Option<FfiFunction> = None;
    for raw in text.lines() {
        let line = raw
            .split('#')
            .next()
            .unwrap_or("")
            .trim()
            .trim_end_matches('{')
            .trim();
        if line.is_empty() || line == "ffi" {
            continue;
        }
        if line == "}" {
            if let Some(f) = current.take() {
                desc.functions.push(f);
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("function ") {
            if let Some(f) = current.take() {
                desc.functions.push(f);
            }
            let name = rest.split_whitespace().next().unwrap_or("").to_string();
            if name.is_empty() {
                return Err("ffi: function bez nazwy".into());
            }
            current = Some(FfiFunction {
                name,
                args: Vec::new(),
                returns: FfiType::Void,
            });
            // Forma jednolinijkowa: function f { args = [...] returns = "i64" }
            let tail = rest[name_len(rest)..].trim().trim_start_matches('{').trim();
            if tail.contains('=') {
                for part in split_kv(tail) {
                    apply_kv(&mut desc, &mut current, &part)?;
                }
                if let Some(f) = current.take() {
                    desc.functions.push(f);
                }
            }
            continue;
        }
        if let Some((key, val)) = line.split_once('=') {
            let (key, val) = (key.trim(), val.trim());
            let unq = val.trim_matches('"');
            match (key, &mut current) {
                ("library", _) => desc.library = unq.to_string(),
                ("args", Some(f)) => {
                    for t in val
                        .trim_matches(|c| c == '[' || c == ']')
                        .split(',')
                        .map(|s| s.trim().trim_matches('"'))
                        .filter(|s| !s.is_empty())
                    {
                        f.args.push(
                            FfiType::parse(t).ok_or_else(|| format!("ffi: nieznany typ {t}"))?,
                        );
                    }
                }
                ("returns" | "return", Some(f)) => {
                    f.returns =
                        FfiType::parse(unq).ok_or_else(|| format!("ffi: nieznany typ {unq}"))?;
                }
                _ => {}
            }
        }
    }
    if let Some(f) = current.take() {
        desc.functions.push(f);
    }
    if desc.library.is_empty()
        || desc.library.len() > 512
        || desc.library.bytes().any(|b| b < b' ' || b == 0x7f)
    {
        return Err("ffi: brak/nieprawidłowa library w deskryptorze".into());
    }
    if desc.functions.len() > 1024 {
        return Err("ffi: too many functions in descriptor".into());
    }
    for f in &desc.functions {
        // Nazwa trafia wprost do generowanego wrappera Rust/Python:
        // bez walidacji deskryptor wstrzykiwał kod do wrappera.
        if f.name.is_empty()
            || f.name.len() > 128
            || !f
                .name
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
            || !f
                .name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || f.args.len() > 16
        {
            return Err(format!("ffi: invalid function name {:?}", f.name));
        }
    }
    Ok(desc)
}

extern "C" {
    fn dlopen(filename: *const c_char, flag: i32) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> i32;
    fn dlerror() -> *mut c_char;
}
const RTLD_NOW: i32 = 2;

pub struct Library {
    handle: *mut c_void,
    pub path: String,
}
impl Library {
    pub fn open(path: &Path) -> Result<Self, String> {
        let c = CString::new(path.to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;
        let handle = unsafe { dlopen(c.as_ptr(), RTLD_NOW) };
        if handle.is_null() {
            let err = unsafe { dlerror() };
            let msg: String = if err.is_null() {
                "dlopen failed".into()
            } else {
                unsafe { std::ffi::CStr::from_ptr(err) }
                    .to_string_lossy()
                    .into()
            };
            return Err(format!("dlopen {}: {msg}", path.display()));
        }
        Ok(Self {
            handle,
            path: path.display().to_string(),
        })
    }
    fn symbol(&self, name: &str) -> Result<*mut c_void, String> {
        let c = CString::new(name).map_err(|e| e.to_string())?;
        let p = unsafe { dlsym(self.handle, c.as_ptr()) };
        if p.is_null() {
            return Err(format!("brak symbolu {name} w {}", self.path));
        }
        Ok(p)
    }
    /// Wywołaj funkcję wg deskryptora. Max 4 argumenty skalarne/string.
    ///
    /// # Safety
    /// Sygnatura w deskryptorze musi być prawdziwa.
    pub unsafe fn call(&self, func: &FfiFunction, args: &[Value]) -> Result<Value, String> {
        if args.len() != func.args.len() {
            return Err(format!(
                "{}: oczekiwano {} argumentów, jest {}",
                func.name,
                func.args.len(),
                args.len()
            ));
        }
        if args.len() > 4 {
            return Err("ffi: max 4 argumenty w warstwie uniwersalnej".into());
        }
        let sym = self.symbol(&func.name)?;
        // Argumenty jako słowa maszynowe; stringi/bytes trzymane żywe do końca wywołania.
        let mut keepalive: Vec<CString> = Vec::new();
        let mut words: Vec<usize> = Vec::new();
        for (ty, v) in func.args.iter().zip(args) {
            words.push(match (ty, v) {
                (FfiType::I32, Value::I32(x)) => *x as i64 as usize,
                (FfiType::I64, Value::I64(x)) => *x as usize,
                (FfiType::Bool, Value::Bool(x)) => *x as usize,
                (FfiType::Ptr, Value::Ptr(x)) => *x,
                (FfiType::Str, Value::Str(s)) => {
                    let c = CString::new(s.as_str()).map_err(|e| e.to_string())?;
                    let p = c.as_ptr() as usize;
                    keepalive.push(c);
                    p
                }
                (FfiType::Bytes, Value::Bytes(b)) => {
                    let c = CString::new(b.as_slice()).map_err(|e| e.to_string())?;
                    let p = c.as_ptr() as usize;
                    keepalive.push(c);
                    p
                }
                (FfiType::F64, Value::F64(x)) => x.to_bits() as usize,
                _ => {
                    return Err(format!(
                        "ffi: typ argumentu niezgodny z deskryptorem ({})",
                        ty.name()
                    ))
                }
            });
        }
        // f64 w rejestrach FP: obsługiwane tylko jako jedyny argument lub zwrot
        // przez osobne ścieżki; mieszane sygnatury z f64 odrzucane uczciwie.
        let has_f64_arg = func.args.contains(&FfiType::F64);
        if has_f64_arg && !(func.args.len() == 1) {
            return Err(
                "ffi: f64 obsługiwane jako jedyny argument (mieszane sygnatury: wygeneruj wrapper)"
                    .into(),
            );
        }
        let w = |i: usize| words.get(i).copied().unwrap_or(0);
        macro_rules! call_int {
            ($n:expr) => {{
                let f: unsafe extern "C" fn(usize, usize, usize, usize) -> usize =
                    std::mem::transmute(sym);
                f(w(0), w(1), w(2), w(3))
            }};
        }
        let result = if has_f64_arg {
            let x = if let Value::F64(x) = args[0] { x } else { 0.0 };
            if func.returns == FfiType::F64 {
                let f: unsafe extern "C" fn(f64) -> f64 = std::mem::transmute(sym);
                return Ok(Value::F64(f(x)));
            }
            let f: unsafe extern "C" fn(f64) -> usize = std::mem::transmute(sym);
            f(x)
        } else if func.returns == FfiType::F64 {
            let f: unsafe extern "C" fn(usize, usize, usize, usize) -> f64 =
                std::mem::transmute(sym);
            return Ok(Value::F64(f(w(0), w(1), w(2), w(3))));
        } else {
            call_int!(4)
        };
        Ok(match func.returns {
            FfiType::I32 => Value::I32(result as i32),
            FfiType::I64 => Value::I64(result as i64),
            FfiType::Bool => Value::Bool(result != 0),
            FfiType::Ptr => Value::Ptr(result),
            FfiType::Str => {
                if result == 0 {
                    Value::Str(String::new())
                } else {
                    Value::Str(
                        std::ffi::CStr::from_ptr(result as *const c_char)
                            .to_string_lossy()
                            .into(),
                    )
                }
            }
            FfiType::Bytes => Value::Bytes(if result == 0 {
                Vec::new()
            } else {
                std::ffi::CStr::from_ptr(result as *const c_char)
                    .to_bytes()
                    .to_vec()
            }),
            FfiType::F64 => unreachable!(),
            FfiType::Void => Value::Void,
        })
    }
}
impl Drop for Library {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe { dlclose(self.handle) };
        }
    }
}

/// Generuj bezpieczny wrapper Rust z deskryptora.
pub fn gen_rust_wrapper(desc: &FfiDescriptor) -> String {
    let mut s = format!("// Wygenerowano z deskryptora FFI: {}\n// Bezpieczny wrapper: typy sprawdzone, wywołanie unsafe ukryte.\nuse std::ffi::{{c_char, c_void, CString}};\n\n", desc.library);
    for f in &desc.functions {
        let params: Vec<String> = f
            .args
            .iter()
            .enumerate()
            .map(|(i, t)| {
                format!(
                    "a{i}: {}",
                    match t {
                        FfiType::Str => "&str",
                        FfiType::Bytes => "&[u8]",
                        _ => t.rust_type(),
                    }
                )
            })
            .collect();
        let ret = match f.returns {
            FfiType::Str => "String",
            FfiType::Void => "()",
            t => t.rust_type(),
        };
        s += &format!("pub fn {}({}) -> {} {{\n    // TODO: dlsym(\"{}\") przez rdza::ffi::Library i rzutowanie sygnatury\n    unimplemented!(\"wrapper wygenerowany; podepnij Library::call\")\n}}\n\n",
            f.name, params.join(", "), ret, f.name);
    }
    s
}
/// Generuj wrapper Python (ctypes) — ten sam deskryptor dla Translations/ZLOM pluginów.
pub fn gen_python_wrapper(desc: &FfiDescriptor) -> String {
    let mut s = format!(
        "# Wygenerowano z deskryptora FFI: {}\nimport ctypes\n_lib = ctypes.CDLL({:?})\n\n",
        desc.library, desc.library
    );
    for f in &desc.functions {
        let argtypes: Vec<&str> = f.args.iter().map(|t| t.python_type()).collect();
        s += &format!("_lib.{}.argtypes = [{}]\n_lib.{}.restype = {}\ndef {}({}):\n    return _lib.{}({})\n\n",
            f.name, argtypes.join(", "), f.name, f.returns.python_type(), f.name,
            (0..f.args.len()).map(|i| format!("a{i}")).collect::<Vec<_>>().join(", "),
            f.name, (0..f.args.len()).map(|i| format!("a{i}")).collect::<Vec<_>>().join(", "));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    const DESC: &str = "ffi {\n    library = \"libwitaj.so\"\n    function dodaj {\n        args = [\"i64\", \"i64\"]\n        returns = \"i64\"\n    }\n    function powitaj { args = [\"string\"] returns = \"string\" }\n}\n";
    #[test]
    fn parse_desc() {
        let d = parse_descriptor(DESC).unwrap();
        assert_eq!(d.library, "libwitaj.so");
        assert_eq!(d.functions.len(), 2);
        assert_eq!(d.functions[0].args, vec![FfiType::I64, FfiType::I64]);
        assert_eq!(d.functions[1].returns, FfiType::Str);
    }
    #[test]
    fn descriptor_rejects_wrapper_injection() {
        assert!(parse_descriptor(
            "ffi {\n library = \"x.so\"\n function evil(){};fn pwned { args = [] }\n}\n"
        )
        .is_err());
        assert!(parse_descriptor(
            "ffi {\n library = \"x.so\u{1b}[31m\"\n function f { args = [] }\n}\n"
        )
        .is_err());
    }
    #[test]
    fn wrappers() {
        let d = parse_descriptor(DESC).unwrap();
        assert!(gen_rust_wrapper(&d).contains("pub fn dodaj(a0: i64, a1: i64) -> i64"));
        assert!(gen_python_wrapper(&d).contains("ctypes.c_int64"));
    }
    #[test]
    fn call_libm() {
        // Prawdziwe wywołanie .so: fabs z libm, f64 -> f64.
        let lib = Library::open(Path::new("libm.so.6")).expect("libm");
        let f = FfiFunction {
            name: "fabs".into(),
            args: vec![FfiType::F64],
            returns: FfiType::F64,
        };
        let v = unsafe { lib.call(&f, &[Value::F64(-2.5)]) }.unwrap();
        assert_eq!(v, Value::F64(2.5));
    }
}

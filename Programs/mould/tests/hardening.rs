//! Regresje: capability w polu klasy i przez alias, glob import
//! przykrywający builtin, limity loadera modułów.

#[test]
fn class_field_default_requires_capability() {
    let src = "class C { x: string = read_file[\"/etc/hosts\"]; fn new[] {} }\n\
               fn main[] { let c = C[]; print[c.x]; }";
    let err = mould::compile_to_rust(src).unwrap_err();
    assert!(err.contains("fs_read"), "{err}");
    let declared = format!("capabilities fs_read;\n{src}");
    let rust = mould::compile_to_rust(&declared).unwrap();
    assert!(rust.contains("fn read_file"), "{rust}");
}

#[test]
fn capability_alias_requires_declaration() {
    let src = "fn main[] { let f = read_file; print[f]; }";
    let err = mould::compile_to_rust(src).unwrap_err();
    assert!(err.contains("fs_read"), "{err}");
    let declared = format!("capabilities fs_read;\n{src}");
    let rust = mould::compile_to_rust(&declared).unwrap();
    assert!(rust.contains("fn read_file"), "{rust}");
}

#[test]
fn glob_imported_user_function_shadows_builtin() {
    // Importowana funkcja read_file z modułu nie może zamienić się
    // w builtin fs_read tylko dlatego, że przyszła przez use *.
    let modules = vec![(
        "geo".to_string(),
        "fn read_file[path: string] -> string { return \"z modulu\"; }".to_string(),
    )];
    let src = "import geo;\nuse geo.*;\nfn main[] { print[read_file[\"x\"]]; }";
    let rust = mould::compile_to_rust_with_modules(src, &modules).unwrap();
    assert!(rust.contains("geo__read_file"), "{rust}");
    assert!(!rust.contains("read_to_string"), "{rust}");
}

#[test]
fn import_chain_depth_is_limited() {
    let mut modules = Vec::new();
    for i in 0..40 {
        modules.push((
            format!("m{i}"),
            format!("import m{};\nfn f{i}[] -> int {{ return {i}; }}", i + 1),
        ));
    }
    modules.push(("m40".to_string(), "fn f40[] -> int { return 40; }".into()));
    let src = "import m0;\nfn main[] { print[1]; }";
    let err = mould::compile_to_rust_with_modules(src, &modules).unwrap_err();
    assert!(err.contains("too deep"), "{err}");
}

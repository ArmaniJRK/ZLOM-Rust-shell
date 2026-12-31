//! Testy integracyjne: uruchamiają zbudowaną binarkę `zlom -c ...`.

use std::process::{Command, Output};

fn zlom(command: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_zlom"))
        .arg("-c")
        .arg(command)
        .output()
        .expect("nie udało się uruchomić zlom")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).to_string()
}

#[test]
fn echo_and_quotes() {
    let out = zlom("echo witaj 'swiecie $HOME' \"x\"");
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stdout(&out), "witaj swiecie $HOME x\n");
}

#[test]
fn pipe_external_and_builtin() {
    let out = zlom("echo abc | tr a-z A-Z");
    assert_eq!(stdout(&out), "ABC\n");
    // Builtin na początku potoku.
    let out = zlom("echo abc | grep b");
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stdout(&out), "abc\n");
}

#[test]
fn and_or_and_status() {
    let out = zlom("true && echo tak || echo nie");
    assert_eq!(stdout(&out), "tak\n");
    let out = zlom("false && echo tak || echo nie");
    assert_eq!(stdout(&out), "nie\n");
    let out = zlom("false; echo status=$?");
    assert_eq!(stdout(&out), "status=1\n");
}

#[test]
fn assignments_and_export() {
    let out = zlom("X=zlom; echo $X ${X}!");
    assert_eq!(stdout(&out), "zlom zlom!\n");
    let out = zlom("export Y=42; sh -c 'echo $Y'");
    assert_eq!(stdout(&out), "42\n");
    // Przypisanie przed komendą nie zostaje w powłoce.
    let out = zlom("Z=1 env | grep ^Z=; echo \"[$Z]\"");
    assert_eq!(stdout(&out), "Z=1\n[]\n");
}

#[test]
fn redirect_and_append() {
    let dir = std::env::temp_dir().join(format!("zlom-it-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("out.txt");
    let f = file.display();
    let out = zlom(&format!("echo jeden > {f}; echo dwa >> {f}; cat < {f}"));
    assert_eq!(stdout(&out), "jeden\ndwa\n");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn command_not_found_127() {
    let out = zlom("nie-ma-takiej-komendy-zlom");
    assert_eq!(out.status.code(), Some(127));
}

#[test]
fn cd_and_pwd() {
    let out = zlom("cd /; pwd; cd - >/dev/null; pwd");
    let text = stdout(&out);
    assert!(text.starts_with("/\n"), "wynik: {text}");
}

#[test]
fn test_builtin() {
    assert_eq!(zlom("test -d / && echo katalog").status.code(), Some(0));
    assert_eq!(stdout(&zlom("[ 3 -gt 2 ] && echo wieksze")), "wieksze\n");
    assert_eq!(zlom("test -z ''").status.code(), Some(0));
    assert_eq!(zlom("test a = b").status.code(), Some(1));
}

#[test]
fn alias_and_exit_code() {
    // Jak w bashu: alias działa od następnej linii, nie w tej samej.
    let dir = std::env::temp_dir().join(format!("zlom-alias-it-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("alias.zlom");
    std::fs::write(&script, "alias ll='echo lista'\nll\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .arg(&script)
        .output()
        .unwrap();
    assert_eq!(stdout(&out), "lista\n");
    std::fs::remove_dir_all(&dir).ok();
    assert_eq!(zlom("exit 3").status.code(), Some(3));
}

#[test]
fn glob_expansion() {
    let dir = std::env::temp_dir().join(format!("zlom-glob-it-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.zlom"), "").unwrap();
    std::fs::write(dir.join("b.zlom"), "").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .arg("-c")
        .arg("echo *.zlom; echo *.brak")
        .current_dir(&dir)
        .output()
        .unwrap();
    assert_eq!(stdout(&out), "a.zlom b.zlom\n*.brak\n");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn script_file() {
    let dir = std::env::temp_dir().join(format!("zlom-script-it-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("skrypt.zlom");
    std::fs::write(&script, "# komentarz\nX=skrypt\necho $X dziala\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .arg(&script)
        .output()
        .unwrap();
    assert_eq!(stdout(&out), "skrypt dziala\n");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn background_and_wait() {
    let out = zlom("sleep 0.1 & wait; echo po-czekaniu");
    assert_eq!(out.status.code(), Some(0));
    assert!(stdout(&out).contains("po-czekaniu"));
}

// ---------------------------------------------------------------------------
// Język: funkcje, pętle, warunki, tablice, arytmetyka, podstawienia
// ---------------------------------------------------------------------------

fn zlom_stdin(command: &str, input: &str) -> Output {
    use std::io::Write;
    let mut child = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .arg("-c")
        .arg(command)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("nie udało się uruchomić zlom");
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).to_string()
}

fn temp_dir(tag: &str) -> std::path::PathBuf {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "zlom-it-{tag}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn functions_local_return_shift() {
    let out = zlom(
        "x=outer; f() { local x=$1; echo \"f:$x $# $@\"; shift; echo \"po-shift:$1\"; return 3; }; \
         f a b c; echo \"rc=$? x=$x\"",
    );
    assert_eq!(stdout(&out), "f:a 3 a b c\npo-shift:b\nrc=3 x=outer\n");
    // Forma z `function`, zakres dynamiczny local.
    let out =
        zlom("function g { echo \"g:$x\"; }; f() { local x=inner; g; }; x=outer; f; echo \"x=$x\"");
    assert_eq!(stdout(&out), "g:inner\nx=outer\n");
}

#[test]
fn function_recursion_and_pipeline() {
    let out = zlom(
        "fib() { if (( $1 < 2 )); then echo $1; \
         else echo $(( $(fib $(($1-1))) + $(fib $(($1-2))) )); fi; }; fib 10",
    );
    assert_eq!(stdout(&out), "55\n");
    let out = zlom("f() { echo hello; }; f | tr a-z A-Z");
    assert_eq!(stdout(&out), "HELLO\n");
}

#[test]
fn loops_break_continue_levels() {
    let out = zlom(
        "for i in 1 2 3; do echo \"i=$i\"; done; \
         x=0; while ((x < 2)); do echo \"w=$x\"; ((x++)); done; \
         until ((x >= 4)); do echo \"u=$x\"; ((x++)); done",
    );
    assert_eq!(stdout(&out), "i=1\ni=2\ni=3\nw=0\nw=1\nu=2\nu=3\n");
    let out = zlom(
        "for i in 1 2 3; do for j in a b c; do \
           if [[ $j == b ]]; then break 2; fi; echo \"$i$j\"; done; \
           echo inner; done; echo outer",
    );
    assert_eq!(stdout(&out), "1a\nouter\n");
    let out = zlom("for i in 1 2 3 4; do if ((i % 2 == 0)); then continue; fi; echo $i; done");
    assert_eq!(stdout(&out), "1\n3\n");
}

#[test]
fn arith_for_let_and_arith_cmd() {
    let out = zlom("for ((i=0; i<3; i++)); do echo $i; done");
    assert_eq!(stdout(&out), "0\n1\n2\n");
    let out = zlom("let x=2+3; echo $x; ((x *= 4)); echo $x; ((x > 10)) && echo duze");
    assert_eq!(stdout(&out), "5\n20\nduze\n");
    assert_eq!(zlom("let x=0").status.code(), Some(1));
    assert_eq!(zlom("((0))").status.code(), Some(1));
    assert_eq!(zlom("((1))").status.code(), Some(0));
}

#[test]
fn if_elif_else_and_case() {
    let out = zlom(
        "x=2; if ((x == 1)); then echo jeden; elif ((x == 2)); then echo dwa; \
         else echo inne; fi; if false; then echo nie; fi; echo \"rc=$?\"",
    );
    assert_eq!(stdout(&out), "dwa\nrc=0\n");
    let out = zlom(
        "for w in apple banana cherry; do case $w in \
           a*|b*) echo \"ab:$w\";; *) echo \"inne:$w\";; esac; done",
    );
    assert_eq!(stdout(&out), "ab:apple\nab:banana\ninne:cherry\n");
    // ;& wykonuje następną gałąź, ;;& sprawdza następne wzorce.
    let out = zlom("case a in a) echo A;& b) echo B;; c) echo C;; esac");
    assert_eq!(stdout(&out), "A\nB\n");
    let out = zlom("case x in a) echo A;;& x) echo X;; esac");
    assert_eq!(stdout(&out), "X\n");
}

#[test]
fn command_substitution() {
    let out = zlom("echo \"nested=$(echo \"a $(echo b) c\")\"; echo `echo backtick`");
    assert_eq!(stdout(&out), "nested=a b c\nbacktick\n");
    // Końcowe nowe linie ucinane, przypisanie dostaje status podstawienia.
    let out = zlom("x=$(printf 'a\\n\\n\\n'); echo \"[$x]\"; y=$(false); echo \"rc=$?\"");
    assert_eq!(stdout(&out), "[a]\nrc=1\n");
    // Podstawienie działa w podpowłoce: zmienne nie wyciekają.
    let out = zlom("x=outer; y=$(x=inner; echo $x); echo \"$x/$y\"");
    assert_eq!(stdout(&out), "outer/inner\n");
}

#[test]
fn arithmetic_expansion() {
    let out = zlom(
        "echo $((2 + 3 * 4)) $(((2 + 3) * 4)) $((2 ** 10)) $((10 % 3)) \
         $((1 ? 10 : 20)) $((5 > 3)) $((-2 ** 2))",
    );
    assert_eq!(stdout(&out), "14 20 1024 1 10 1 4\n");
    let out = zlom("x=5; echo $((x++)) $((++x)) $((x += 10)) $x");
    assert_eq!(stdout(&out), "5 7 17 17\n");
}

#[test]
fn arrays() {
    let out = zlom(
        "arr=(a \"b c\" d); arr[3]=e; arr+=(f); \
         echo \"${arr[0]}|${arr[1]}|${#arr[@]}|${#arr[1]}\"; \
         echo \"${arr[@]}\"; echo \"${arr[*]}\"; \
         for x in \"${arr[@]}\"; do echo \"elem:$x\"; done",
    );
    assert_eq!(
        stdout(&out),
        "a|b c|5|3\na b c d e f\na b c d e f\nelem:a\nelem:b c\nelem:d\nelem:e\nelem:f\n"
    );
    let out = zlom("arr=(1 2 3); unset arr[1]; echo \"${arr[@]} ${#arr[@]} ${!arr[@]}\"");
    assert_eq!(stdout(&out), "1 3 2 0 2\n");
    let out = zlom("arr=([2]=c [0]=a); echo \"${arr[@]} ${!arr[@]}\"");
    assert_eq!(stdout(&out), "a c 0 2\n");
}

#[test]
fn positional_params() {
    let dir = temp_dir("pos");
    let script = dir.join("skrypt.zlom");
    std::fs::write(&script, "echo \"$0|$1|$2|$#\"; shift; echo \"$1 $#\"\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .arg(&script)
        .arg("aa")
        .arg("bb")
        .output()
        .unwrap();
    assert_eq!(
        stdout(&out),
        format!("{}|aa|bb|2\nbb 1\n", script.display())
    );
    std::fs::remove_dir_all(&dir).ok();

    let out = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .args(["-c", "echo \"$0|$1|$#\"", "nazwa", "arg1"])
        .output()
        .unwrap();
    assert_eq!(stdout(&out), "nazwa|arg1|1\n");

    let out = zlom("set -- x \"y z\"; echo \"$1|$2|$#\"; echo \"$@\"");
    assert_eq!(stdout(&out), "x|y z|2\nx y z\n");
}

#[test]
fn multiline_constructs() {
    let out = zlom("if true\nthen\necho tak\nfi\nfor i in 1 2\ndo\necho $i\ndone");
    assert_eq!(stdout(&out), "tak\n1\n2\n");
    let dir = temp_dir("multi");
    let script = dir.join("multi.zlom");
    std::fs::write(
        &script,
        "f() {\n  local x=$1\n  if ((x > 1)); then\n    echo duze\n  else\n    echo male\n  fi\n}\nf 5\nf 1\n",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .arg(&script)
        .output()
        .unwrap();
    assert_eq!(stdout(&out), "duze\nmale\n");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn repl_continuation_via_pipe() {
    // REPL na potoku: konstrukcje wielolinijkowe i `read` dzielą stdin.
    let mut child = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(
            b"if true\nthen\necho repl-if\nfi\nfor i in 1 2\ndo\necho repl-$i\ndone\nread v\nhello\necho \"read:$v\"\n",
        )
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(stdout(&out), "repl-if\nrepl-1\nrepl-2\nread:hello\n");
}

#[test]
fn glob_components_recursive() {
    let dir = temp_dir("glob2");
    std::fs::create_dir_all(dir.join("src/a")).unwrap();
    std::fs::create_dir_all(dir.join("src/b/deep")).unwrap();
    for name in [
        "src/a/mod.rs",
        "src/b/mod.rs",
        "src/b/deep/x.rs",
        "src/top.rs",
        ".hidden.txt",
        "visible.txt",
    ] {
        std::fs::write(dir.join(name), "").unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .arg("-c")
        .arg("echo src/*/mod.rs; echo src/**/*.rs; echo *.txt; echo .*.txt; echo *.brak")
        .current_dir(&dir)
        .output()
        .unwrap();
    assert_eq!(
        stdout(&out),
        "src/a/mod.rs src/b/mod.rs\n\
         src/a/mod.rs src/b/deep/x.rs src/b/mod.rs src/top.rs\n\
         visible.txt\n.hidden.txt\n*.brak\n"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn read_builtin() {
    let out = zlom("read x <<< \"hello\"; echo \"hs:$x\"");
    assert_eq!(stdout(&out), "hs:hello\n");
    // W potoku read działa w podpowłoce jak w bashu: x nie zostaje.
    let out = zlom("echo hi | read x; echo \"pipe:[$x]\"");
    assert_eq!(stdout(&out), "pipe:[]\n");
    let out = zlom("printf 'a b c\\n' | { read p q; echo \"group:$p/$q\"; }");
    assert_eq!(stdout(&out), "group:a/b c\n");

    let dir = temp_dir("read");
    let file = dir.join("dane.txt");
    std::fs::write(&file, "one\ntwo\n").unwrap();
    let f = file.display();
    let out = zlom(&format!(
        "while read line; do echo \"L:$line\"; done < {f}; \
         read -p 'Prompt: ' v < {f}; echo \"v=$v\""
    ));
    assert_eq!(stdout(&out), "L:one\nL:two\nv=one\n");
    assert!(stderr(&out).contains("Prompt: "));
    std::fs::remove_dir_all(&dir).ok();

    // IFS, -a, -r, REPLY.
    let out = zlom_stdin("IFS=: read x y z; echo \"$x|$y|$z\"", "a::c\n");
    assert_eq!(stdout(&out), "a||c\n");
    let out = zlom_stdin("read -a arr; echo \"${arr[@]} ${#arr[@]}\"", "a b c\n");
    assert_eq!(stdout(&out), "a b c 3\n");
    let out = zlom_stdin("read -r x; echo \"$x\"", "a\\b\n");
    assert_eq!(stdout(&out), "a\\b\n");
    let out = zlom_stdin("read; echo \"[$REPLY]\"", "  hi  \n");
    assert_eq!(stdout(&out), "[  hi  ]\n");
}

#[test]
fn kill_builtin() {
    let out = zlom("sleep 5 & kill -TERM %1; wait; echo \"rc=$?\"");
    assert!(stdout(&out).contains("rc=143"), "wynik: {}", stdout(&out));
    let out = zlom("sleep 5 & pid=$!; kill -9 $pid; wait; echo \"rc=$?\"");
    assert!(stdout(&out).contains("rc=137"), "wynik: {}", stdout(&out));
    let out = zlom("kill -l");
    assert!(stdout(&out).contains("SIGTERM"));
    assert!(stdout(&out).contains("SIGKILL"));
    assert_eq!(stdout(&zlom("kill -l 9")), "KILL\n");
    assert_eq!(stdout(&zlom("kill -l TERM")), "15\n");
    assert_eq!(zlom("kill -0 $$").status.code(), Some(0));
    assert_eq!(zlom("kill -s TERM 999999").status.code(), Some(1));
}

#[test]
fn alias_same_line() {
    // Świadome odstępstwo od basha: alias działa po ; w tej samej linii.
    let out = zlom("alias ll='echo lista'; ll");
    assert_eq!(stdout(&out), "lista\n");
    let out = zlom("alias a='echo x'; alias b='a y'; b");
    assert_eq!(stdout(&out), "x y\n");
}

#[test]
fn heredoc_and_group_redirects() {
    let out = zlom("x=swiat; cat <<EOF\nwitaj $x\nEOF\ncat <<'EOF'\nliteral $x\nEOF");
    assert_eq!(stdout(&out), "witaj swiat\nliteral $x\n");
    let out = zlom("{ echo jeden; echo dwa; } | tr a-z A-Z; (cd /; pwd); pwd");
    let text = stdout(&out);
    assert!(text.starts_with("JEDEN\nDWA\n/\n"), "wynik: {text}");
    let out = zlom("echo err >&2; echo out 2>/dev/null");
    assert_eq!(stdout(&out), "out\n");
    assert_eq!(stderr(&out), "err\n");
}

#[test]
fn cond_bracket_and_brace_and_params() {
    let out = zlom(
        "[[ abc == a* ]] && echo glob; [[ abc =~ ^a(b+)c$ ]] && echo \"regex:${BASH_REMATCH[0]}\"; \
         [[ 3 -gt 2 && -n x ]] && echo cond; [[ ! -e /nie-ma-takiego ]] && echo not-exists",
    );
    assert_eq!(stdout(&out), "glob\nregex:abc\ncond\nnot-exists\n");
    let out = zlom(
        "echo {a,b}{1,2} {1..3}; x=hello.txt; echo ${x#*.} ${x%.*} ${x:1:3} ${BRAK:-domyslna}",
    );
    assert_eq!(stdout(&out), "a1 a2 b1 b2 1 2 3\ntxt hello ell domyslna\n");
}

#[test]
fn printf_and_test_combinators() {
    let out = zlom("printf '%s-%03d-%.1f\\n' x 7 3.14159; printf '%s\\n' a b");
    assert_eq!(stdout(&out), "x-007-3.1\na\nb\n");
    assert_eq!(zlom("test 1 -eq 1 -a 2 -gt 1").status.code(), Some(0));
    assert_eq!(zlom("[ ! -e /nie-ma-takiego ]").status.code(), Some(0));
    assert_eq!(zlom("test -d / -o -f /").status.code(), Some(0));
}

#[test]
fn set_options() {
    let out = zlom("set -e; false; echo nie");
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stdout(&out), "");
    let out = zlom("set -e; false || true; echo po; if false; then echo x; fi; echo koniec");
    assert_eq!(stdout(&out), "po\nkoniec\n");
    let out = zlom("set -u; echo $BRAK_ZMIENNEJ_XYZ; echo nie");
    assert_eq!(out.status.code(), Some(1));
    let out = zlom("set -o pipefail; false | true; echo \"rc=$?\"");
    assert_eq!(stdout(&out), "rc=1\n");
    let out = zlom("false | true; echo \"rc=$?\"; ! false; echo \"neg=$?\"");
    assert_eq!(stdout(&out), "rc=0\nneg=0\n");
}

#[test]
fn source_with_args_and_return() {
    let dir = temp_dir("source");
    let file = dir.join("lib.zlom");
    std::fs::write(
        &file,
        "echo \"lib:$1\"; f_lib() { echo z-lib; }; return 5; echo nie\n",
    )
    .unwrap();
    let out = zlom(&format!(
        "source {} arg1; echo \"rc=$?\"; f_lib",
        file.display()
    ));
    assert_eq!(stdout(&out), "lib:arg1\nrc=5\nz-lib\n");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn background_compound_and_select() {
    let out = zlom("{ sleep 0.2; echo bg-done; } & echo fg; wait; echo after");
    let text = stdout(&out);
    assert!(text.contains("fg\n"), "wynik: {text}");
    assert!(text.contains("bg-done\n"), "wynik: {text}");
    assert!(text.ends_with("after\n"), "wynik: {text}");

    let out = zlom_stdin(
        "select opt in jeden dwa; do echo \"wybrano:$opt\"; break; done",
        "2\n",
    );
    assert_eq!(stdout(&out), "wybrano:dwa\n");
}

#[test]
fn declare_readonly_eval() {
    let out = zlom("declare -a arr=(x y); declare -p arr; readonly R=1; echo $R");
    assert_eq!(stdout(&out), "declare -a arr=([0]='x' [1]='y')\n1\n");
    let out = zlom("readonly R=1; R=2; echo \"rc=$? R=$R\"");
    assert_eq!(stdout(&out), "rc=1 R=1\n");
    let out = zlom("eval 'echo eval-ok'; command echo via-command; builtin echo via-builtin");
    assert_eq!(stdout(&out), "eval-ok\nvia-command\nvia-builtin\n");
}

#[test]
fn combined_language_script() {
    // Funkcja + for + if + case + tablica + $(...) + $(( )) w jednym skrypcie.
    let script = "\
suma() {
  local total=0
  for n in \"$@\"; do
    total=$((total + n))
  done
  echo $total
}
liczby=(1 2 3 4)
wynik=$(suma \"${liczby[@]}\")
echo \"suma=$wynik\"
for n in \"${liczby[@]}\"; do
  if ((n % 2 == 0)); then
    rodzaj=parzysta
  else
    rodzaj=nieparzysta
  fi
  case $n in
    1) opis=jeden;;
    2|3) opis=srodek;;
    *) opis=koniec;;
  esac
  echo \"$n:$rodzaj:$opis:$((n * n))\"
done
";
    let dir = temp_dir("combined");
    let file = dir.join("combined.zlom");
    std::fs::write(&file, script).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .arg(&file)
        .output()
        .unwrap();
    assert_eq!(
        stdout(&out),
        "suma=10\n\
         1:nieparzysta:jeden:1\n\
         2:parzysta:srodek:4\n\
         3:nieparzysta:srodek:9\n\
         4:parzysta:koniec:16\n"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn procsub_mapfile_printf_v() {
    let out = zlom("diff <(echo a) <(echo a) && echo same; cat <(echo from-procsub)");
    assert_eq!(stdout(&out), "same\nfrom-procsub\n");
    let out = zlom(
        "printf -v v '%s-%d' x 3; echo $v; \
         printf 'a\\nb\\n' | { mapfile -t arr; echo \"${arr[@]} ${#arr[@]}\"; }",
    );
    assert_eq!(stdout(&out), "x-3\na b 2\n");
    let dir = temp_dir("cmdsubfile");
    let file = dir.join("dane.txt");
    std::fs::write(&file, "tresc\n").unwrap();
    let out = zlom(&format!("x=$(<{}); echo \"x=$x\"", file.display()));
    assert_eq!(stdout(&out), "x=tresc\n");
    std::fs::remove_dir_all(&dir).ok();
}

// ---------------------------------------------------------------------------
// v0.2.0: job control, historia trwała, translate, strażnik, trap
// ---------------------------------------------------------------------------

fn zlom_env(command: &str, env: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_zlom"));
    cmd.arg("-c").arg(command);
    for (key, value) in env {
        cmd.env(key, value);
    }
    cmd.output().expect("nie udało się uruchomić zlom")
}

fn repl_stdin(input: &str, home: &std::path::Path) -> Output {
    use std::io::Write;
    let mut child = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .env("HOME", home)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("nie udało się uruchomić zlom");
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn job_control_stop_bg_fg() {
    // SIGSTOP na zadanie -> jobs pokazuje Stopped, bg wznawia, wait zbiera.
    let out =
        zlom("sleep 2 & kill -STOP %1; sleep 0.2; jobs; bg; jobs; kill -TERM %1; wait; echo rc=$?");
    let text = stdout(&out);
    assert!(text.contains("Stopped"), "wynik: {text}");
    assert!(text.contains("Running"), "wynik: {text}");
    assert!(text.contains("rc=143"), "wynik: {text}");
    // fg wznawia zatrzymane zadanie i czeka do końca.
    let out = zlom("sleep 0.3 & kill -STOP %1; sleep 0.1; jobs; fg; echo fg-rc=$?");
    let text = stdout(&out);
    assert!(text.contains("Stopped"), "wynik: {text}");
    assert!(text.contains("fg-rc=0"), "wynik: {text}");
    // Zakończone zadanie: jobs pokazuje Done raz.
    let out = zlom("sleep 0.1 & sleep 0.4; jobs; jobs; echo koniec");
    let text = stdout(&out);
    assert_eq!(text.matches("Zakończone (0)").count(), 1, "wynik: {text}");
}

#[test]
fn history_persisted_between_sessions() {
    let home = temp_dir("hist-home");
    let out = repl_stdin("echo jeden\necho dwa\n", &home);
    assert_eq!(stdout(&out), "jeden\ndwa\n");
    let history_file = home.join(".zlom_history");
    let content = std::fs::read_to_string(&history_file).unwrap();
    assert_eq!(content, "echo jeden\necho dwa\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&history_file)
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "mode={mode:o}");
    }
    // Druga sesja: historia wczytana, !! działa.
    let out = repl_stdin("history\n", &home);
    let text = stdout(&out);
    assert!(text.contains("echo jeden"), "wynik: {text}");
    assert!(text.contains("echo dwa"), "wynik: {text}");
    std::fs::remove_dir_all(&home).ok();
}

#[test]
fn translate_builtin() {
    let dir = temp_dir("translate");
    let py = dir.join("program.py");
    std::fs::write(&py, "x = 40 + 2\nprint(x)\n").unwrap();
    // Wykrywanie z rozszerzenia, domyślnie do Rusta.
    let out = zlom(&format!("translate {}", py.display()));
    let text = stdout(&out);
    assert!(text.contains("fn main()"), "wynik: {text}");
    assert!(text.contains("println!"), "wynik: {text}");
    // Jawny język docelowy.
    let rs = dir.join("program.rs");
    std::fs::write(
        &rs,
        "fn main() {\n    let x = 40 + 2;\n    println!(\"{}\", x);\n}\n",
    )
    .unwrap();
    let out = zlom(&format!("translate --to python {}", rs.display()));
    assert!(stdout(&out).contains("print(x)"), "wynik: {}", stdout(&out));
    // stdin z --from.
    let out = zlom_stdin("translate --from python", "print(\"witaj\")\n");
    assert!(stdout(&out).contains("println!"), "wynik: {}", stdout(&out));
    // -o zapisuje do pliku.
    let dest = dir.join("wynik.rs");
    let out = zlom(&format!("translate -o {} {}", dest.display(), py.display()));
    assert_eq!(out.status.code(), Some(0));
    assert!(std::fs::read_to_string(&dest)
        .unwrap()
        .contains("fn main()"));
    // Błąd tłumaczenia: jasny komunikat i status 1.
    let bad = dir.join("zly.py");
    std::fs::write(&bad, "class Foo(Bar):\n    pass\n").unwrap();
    let out = zlom(&format!("translate {}", bad.display()));
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("błąd tłumaczenia"),
        "stderr: {}",
        stderr(&out)
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn translate_run_if_rustc_available() {
    // rustc z PATH albo $RUSTC; bez niego test pomijamy z powodem.
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_string());
    let available = Command::new(&rustc)
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !available {
        eprintln!("pomijam translate --run: brak rustc ({rustc})");
        return;
    }
    let dir = temp_dir("translate-run");
    let py = dir.join("program.py");
    std::fs::write(&py, "x = 40 + 2\nprint(x)\n").unwrap();
    let out = zlom_env(
        &format!("translate --run {}; echo rc=$?", py.display()),
        &[("RUSTC", &rustc)],
    );
    let text = stdout(&out);
    assert!(text.contains("42"), "wynik: {text}");
    assert!(text.contains("rc=0"), "wynik: {text}");
    assert!(
        stderr(&out).contains("z Twoimi uprawnieniami"),
        "stderr: {}",
        stderr(&out)
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn guard_warns_and_strict_refuses() {
    // Nieinteraktywnie: ostrzeżenie na stderr, komenda się wykonuje
    // (dd count=0 na nieistniejące urządzenie niczego nie zapisuje).
    let out = zlom("dd if=/dev/zero of=/dev/sdz bs=1 count=0; echo po-dd");
    assert!(
        stderr(&out).contains("strażnik"),
        "stderr: {}",
        stderr(&out)
    );
    assert!(stdout(&out).contains("po-dd"));
    // ZLOM_STRICT=1: odmowa, rm się nie wykonuje.
    let out = zlom_env("rm -rf /; echo rc=$?", &[("ZLOM_STRICT", "1")]);
    assert!(stderr(&out).contains("odmowa"), "stderr: {}", stderr(&out));
    assert!(stdout(&out).contains("rc=1"), "wynik: {}", stdout(&out));
    // Normalne rm -rf ./build nie budzi strażnika.
    let dir = temp_dir("guard-rm");
    std::fs::create_dir_all(dir.join("build")).unwrap();
    let out = zlom(&format!("cd {}; rm -rf ./build; echo rc=$?", dir.display()));
    assert!(
        !stderr(&out).contains("strażnik"),
        "stderr: {}",
        stderr(&out)
    );
    assert!(stdout(&out).contains("rc=0"));
    assert!(!dir.join("build").exists());
    // ZLOM_UNSAFE=1 wyłącza ostrzeżenia.
    let out = zlom_env(
        "dd if=/dev/zero of=/dev/sdz bs=1 count=0; echo ok",
        &[("ZLOM_UNSAFE", "1")],
    );
    assert!(
        !stderr(&out).contains("strażnik"),
        "stderr: {}",
        stderr(&out)
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn trap_exit_and_int_listing() {
    let out = zlom("trap 'echo sprzatam' EXIT; echo praca");
    assert_eq!(stdout(&out), "praca\nsprzatam\n");
    let out = zlom("trap 'echo int' INT; trap; trap - INT; trap; echo ok");
    let text = stdout(&out);
    assert!(text.contains("trap -- 'echo int' INT"), "wynik: {text}");
    assert!(text.ends_with("ok\n"), "wynik: {text}");
}

#[test]
fn version_is_0_6_0_alpha_1() {
    let out = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .arg("--version")
        .output()
        .unwrap();
    assert_eq!(stdout(&out), "zlom 0.6.0-alpha.2\n");
}

fn zlom_in(dir: &std::path::Path, command: &str, envs: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_zlom"));
    cmd.arg("-c").arg(command).current_dir(dir);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.output().expect("nie udało się uruchomić zlom")
}

fn auto_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("zlom-auto-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn auto_translate_python_file_direct() {
    // Konflikt języka: ./skrypt.py bez shebanga uruchamia się
    // automatycznie przez py2rust --run.
    let dir = auto_dir("py");
    std::fs::write(dir.join("skrypt.py"), "print(40 + 2)\n").unwrap();
    let out = zlom_in(&dir, "./skrypt.py", &[]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(stdout(&out), "42\n");
    // Sama nazwa pliku też działa.
    let out = zlom_in(&dir, "skrypt.py", &[]);
    assert_eq!(stdout(&out), "42\n");
    // zlom skrypt.py jako argument.
    let out = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .arg("skrypt.py")
        .current_dir(&dir)
        .output()
        .unwrap();
    assert_eq!(stdout(&out), "42\n");
    // source pliku obcego języka: podproces, ten sam wynik.
    let out = zlom_in(&dir, "source skrypt.py", &[]);
    assert_eq!(stdout(&out), "42\n");
}

#[test]
fn auto_translate_disabled_by_env() {
    let dir = auto_dir("off");
    std::fs::write(dir.join("skrypt.py"), "print(42)\n").unwrap();
    let out = zlom_in(&dir, "./skrypt.py", &[("ZLOM_NO_AUTOTRANSLATE", "1")]);
    assert_eq!(out.status.code(), Some(126));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("ZLOM_NO_AUTOTRANSLATE"), "{stderr}");
    assert!(stderr.contains("py2rust --run"), "{stderr}");
}

#[test]
fn auto_translate_ruby_and_js_files() {
    let dir = auto_dir("rbjs");
    std::fs::write(dir.join("a.rb"), "puts 40 + 2\n").unwrap();
    std::fs::write(dir.join("b.js"), "console.log(40 + 2);\n").unwrap();
    let out = zlom_in(&dir, "./a.rb; ./b.js", &[]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(stdout(&out), "42\n42\n");
}

#[test]
fn not_found_hint_names_foreign_file() {
    let dir = auto_dir("hint");
    std::fs::write(dir.join("narzedzie.py"), "print(1)\n").unwrap();
    let out = zlom_in(&dir, "narzedzie", &[]);
    assert_eq!(out.status.code(), Some(127));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("py2rust --run"), "{stderr}");
}

// ---------------------------------------------------------------------------
// v0.3.0 część A: język (assoc, nameref, extglob, read -s/-t, alias po
// operatorach, BASH_REMATCH, coproc, printf -v, cola, obcy shebang)
// ---------------------------------------------------------------------------

#[test]
fn associative_arrays() {
    let out = zlom(
        "declare -A map; map[key]=val; map[drugi]=2; \
         echo \"${map[key]} ${#map[@]}\"; echo \"${!map[@]}\"; echo \"${map[@]}\"; \
         unset map[key]; echo \"${#map[@]} ${map[drugi]}\"",
    );
    // Klucze/wartości w kolejności posortowanej (deterministycznie).
    assert_eq!(stdout(&out), "val 2\ndrugi key\n2 val\n1 2\n");
    let out = zlom(
        "declare -A m=([a]=1 [b]=2); echo \"${m[a]}${m[b]} ${#m[@]}\"; declare -p m; \
         m=([c]=3); echo \"${#m[@]} ${m[c]} ${m[a]:-brak}\"; \
         k=c; echo \"${m[$k]}\"; ((m[c]++)); echo \"${m[c]}\"",
    );
    assert_eq!(
        stdout(&out),
        "12 2\ndeclare -A m=([a]='1' [b]='2')\n1 3 brak\n3\n4\n"
    );
    let out =
        zlom("declare -A m; k=klucz; m[$k]=v; m[\"a b\"]=1; echo \"${m[klucz]} ${m[\"a b\"]}\"");
    assert_eq!(stdout(&out), "v 1\n");
    // local -A i migawka podpowłoki nie psują mapy globalnej.
    let out = zlom(
        "declare -A m=([a]=global); f() { local -A m=([a]=local [b]=2); \
         echo \"f:${m[a]} ${#m[@]}\"; }; f; echo \"po:${m[a]} ${#m[@]}\"; \
         x=$(m[a]=sub; echo ${m[a]}); echo \"sub:$x ${m[a]}\"",
    );
    assert_eq!(stdout(&out), "f:local 2\npo:global 1\nsub:sub global\n");
}

#[test]
fn nameref_read_write_unset() {
    let out = zlom(
        "x=stara; declare -n ref=x; echo $ref; ref=nowa; echo $x; \
         declare -n ref; unset -n ref; echo \"ref=[$ref] x=$x\"",
    );
    assert_eq!(
        stdout(&out),
        "stara\nnowa\ndeclare -n ref='x'\nref=[] x=nowa\n"
    );
    // unset ref bez -n usuwa cel, nameref zostaje.
    let out = zlom("y=1; declare -n r=y; unset r; echo \"y=[$y]\"; r=2; echo \"y=$y\"");
    assert_eq!(stdout(&out), "y=[]\ny=2\n");
    // Nameref do tablicy i mapy.
    let out = zlom(
        "arr=(a b c); declare -n r=arr; echo \"${r[1]} ${r[@]}\"; r[1]=B; echo \"${arr[@]}\"; \
         declare -A m=([k]=v); declare -n rm=m; echo \"${rm[k]} ${!rm[@]}\"; \
         rm[k]=v2; echo ${m[k]}; echo ${!rm}",
    );
    assert_eq!(stdout(&out), "b a b c\na B c\nv k\nv2\nm\n");
}

#[test]
fn extglob_glob_case_cond() {
    let out = zlom(
        "for w in abc abd a c xyz; do case $w in \
           @(abc|abd)) echo \"at:$w\";; ?(a)) echo \"q:$w\";; \
           !(x*)) echo \"not:$w\";; *) echo \"star:$w\";; esac; done",
    );
    assert_eq!(stdout(&out), "at:abc\nat:abd\nq:a\nnot:c\nstar:xyz\n");
    let out = zlom(
        "[[ abbb == a+(b) ]] && echo plus; [[ aaa == *(a) ]] && echo star; \
         [[ \"\" == ?(a) ]] && echo q-empty; [[ file.md == !(*.txt) ]] && echo not-ok; \
         [[ file.txt == !(*.txt) ]] || echo not-reject; \
         [[ abc == @(a|b)* ]] && echo prefix",
    );
    assert_eq!(
        stdout(&out),
        "plus\nstar\nq-empty\nnot-ok\nnot-reject\nprefix\n"
    );
    let dir = temp_dir("extglob");
    for name in ["a.txt", "b.md", "c.txt", "ab.txt"] {
        std::fs::write(dir.join(name), "").unwrap();
    }
    let out = zlom_in(
        &dir,
        "echo @(*.txt|*.md); echo !(*.txt); echo +(a|b).txt; echo ?(a).txt",
        &[],
    );
    assert_eq!(
        stdout(&out),
        "a.txt ab.txt b.md c.txt\nb.md\na.txt ab.txt\na.txt\n"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn read_silent_timeout_prompt() {
    // -p prompt na stderr, -s poza tty po prostu czyta.
    let out = zlom_stdin("read -s -p 'Haslo: ' p; echo \"p=$p\"", "sekret\n");
    assert_eq!(stdout(&out), "p=sekret\n");
    assert!(stderr(&out).contains("Haslo: "));
    // -t z danymi na czas: status 0.
    let out = zlom_stdin("read -t 2 x; echo \"rc=$? x=$x\"", "abc\n");
    assert_eq!(stdout(&out), "rc=0 x=abc\n");
    // -t bez danych (otwarty potok ze sleep): status 142 (>128).
    let out = zlom("read -t 0.2 x < <(sleep 1); echo rc=$?");
    assert_eq!(stdout(&out), "rc=142\n");
    // Częściowe dane przed timeoutem trafiają do zmiennej.
    let out = zlom("read -t 0.3 x < <(printf czes; sleep 1); echo \"rc=$? x=$x\"");
    assert_eq!(stdout(&out), "rc=142 x=czes\n");
}

#[test]
fn alias_after_operators_same_line() {
    let out = zlom(
        "alias hi='echo czesc'; hi && hi; false || hi; echo x | hi; \
         alias yo='echo yo' && yo; alias zz='echo zz' | zz; \
         true && alias ww='echo ww' && ww",
    );
    assert_eq!(stdout(&out), "czesc\nczesc\nczesc\nczesc\nyo\nzz\nww\n");
    // Krótkie spięcie &&/|| i set -e z łańcuchem segmentów.
    let out = zlom("false && echo nie; echo po; set -e; false && echo nie2; echo koniec");
    assert_eq!(stdout(&out), "po\nkoniec\n");
    assert_eq!(out.status.code(), Some(0));
}

#[test]
fn bash_rematch_capture_groups() {
    let out = zlom(
        "x=123-45; if [[ $x =~ ^([0-9]+)-([0-9]+)$ ]]; then \
           echo \"all=${BASH_REMATCH[0]} a=${BASH_REMATCH[1]} b=${BASH_REMATCH[2]} n=${#BASH_REMATCH[@]}\"; fi; \
         [[ abc =~ ^z ]] || echo \"no-match n=${#BASH_REMATCH[@]}\"",
    );
    assert_eq!(stdout(&out), "all=123-45 a=123 b=45 n=3\nno-match n=0\n");
    let out = zlom(
        "if [[ jan@firma.pl =~ ^([a-z]+)@([a-z]+)\\.([a-z]+)$ ]]; then \
           echo \"${BASH_REMATCH[1]}|${BASH_REMATCH[2]}|${BASH_REMATCH[3]}\"; fi; \
         [[ a1b2 =~ ([0-9]) ]] && echo \"digit=${BASH_REMATCH[1]}\"",
    );
    assert_eq!(stdout(&out), "jan|firma|pl\ndigit=1\n");
}

#[test]
fn coproc_basic_and_named() {
    let out = zlom(
        "coproc cat; echo \"pid-ok:$([[ $COPROC_PID -gt 0 ]] && echo tak)\"; \
         echo hello >&${COPROC[1]}; read line <&${COPROC[0]}; echo \"got:$line\"; \
         kill $COPROC_PID",
    );
    assert_eq!(stdout(&out), "pid-ok:tak\ngot:hello\n");
    let out = zlom(
        "coproc MOJ { while read l; do echo \"echo:$l\"; done; }; \
         echo abc >&${MOJ[1]}; read -u ${MOJ[0]} line; echo \"got:$line\"; \
         kill $MOJ_PID; wait $MOJ_PID; echo rc=$?",
    );
    assert_eq!(stdout(&out), "got:echo:abc\nrc=143\n");
}

#[test]
fn printf_v_targets() {
    let out = zlom(
        "printf -v v '%s-%d' x 3; echo $v; \
         declare -A m; printf -v 'm[klucz]' '%s' wartosc; echo ${m[klucz]}; \
         y=stara; declare -n r=y; printf -v r '%s' nowa; echo $y",
    );
    assert_eq!(stdout(&out), "x-3\nwartosc\nnowa\n");
}

#[test]
fn rdza_builtin_passthrough_and_hint() {
    // rdza w PATH: passthrough z argumentami i statusem.
    let dir = temp_dir("rdza-bin");
    let fake = dir.join("rdza");
    std::fs::write(&fake, "#!/bin/sh\necho \"rdza-fake:$@\"\nexit 7\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = format!(
        "{}:{}",
        dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let out = zlom_env("rdza update; echo rc=$?", &[("PATH", &path)]);
    assert_eq!(stdout(&out), "rdza-fake:update\nrc=7\n");
    let out = zlom("help rdza");
    assert!(stdout(&out).contains("RDZA"), "wynik: {}", stdout(&out));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn tor_builtin_sets_and_clears_proxy_env() {
    // Port 1 prawie na pewno zamknięty: tor on ustawia zmienne,
    // ale zwraca 1 z podpowiedzią; status i off działają.
    let out = zlom(
        "tor on 127.0.0.1:1; echo rc=$?; echo $ALL_PROXY $RDZA_TOR $RDZA_TOR_PROXY; \
         tor status 127.0.0.1:1; tor off; echo \"[$ALL_PROXY][$RDZA_TOR]\"",
    );
    let text = stdout(&out);
    assert!(text.contains("rc=1"), "wynik: {text}");
    assert!(
        text.contains("socks5h://127.0.0.1:1 1 socks5h://127.0.0.1:1"),
        "wynik: {text}"
    );
    assert!(text.contains("osiągalny: nie"), "wynik: {text}");
    assert!(text.contains("[][]"), "wynik: {text}");
    assert!(
        stderr(&out).contains("pkg install tor"),
        "stderr: {}",
        stderr(&out)
    );
}

#[test]
fn foreign_shebang_without_extension() {
    // Interpreter z shebanga obecny: natywnie przez ./plik, source
    // i `zlom plik` (bez obcego rozszerzenia).
    let python_ok = Command::new("python3")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !python_ok {
        eprintln!("pomijam foreign_shebang: brak python3");
        return;
    }
    let dir = temp_dir("shebang");
    let tool = dir.join("narzedzie");
    std::fs::write(&tool, "#!/usr/bin/env python3\nprint(40 + 2)\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let out = zlom_in(&dir, "./narzedzie; source narzedzie", &[]);
    assert_eq!(stdout(&out), "42\n42\n", "stderr: {}", stderr(&out));
    let out = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .arg(&tool)
        .output()
        .unwrap();
    assert_eq!(stdout(&out), "42\n");
    // Argumenty przez `zlom plik args`.
    let with_arg = dir.join("zarg");
    std::fs::write(
        &with_arg,
        "#!/usr/bin/env python3\nimport sys\nprint(sys.argv[1])\n",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .arg(&with_arg)
        .arg("witaj")
        .output()
        .unwrap();
    assert_eq!(stdout(&out), "witaj\n");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn foreign_shebang_missing_interpreter_translates() {
    // Shebang wskazuje nieistniejący interpreter Pythona: plik bez
    // rozszerzenia idzie przez auto-tłumaczenie zamiast do parsera
    // powłoki. Wymaga rustc (jak translate --run).
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_string());
    let available = Command::new(&rustc)
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !available {
        eprintln!("pomijam shebang-translate: brak rustc ({rustc})");
        return;
    }
    let dir = temp_dir("shebang-translate");
    let tool = dir.join("narzedzie");
    std::fs::write(
        &tool,
        "#!/usr/bin/env python3.99-zlom-brak\nprint(40 + 2)\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let out = zlom_in(&dir, "./narzedzie", &[("RUSTC", &rustc)]);
    assert_eq!(stdout(&out), "42\n", "stderr: {}", stderr(&out));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn config_rdza_alias_and_env_in_repl() {
    use std::io::Write;
    let home = temp_dir("config-home");
    let cfg_dir = home.join(".zlom");
    std::fs::create_dir_all(&cfg_dir).unwrap();
    std::fs::write(
        cfg_dir.join("config.rdza"),
        "shell { theme = \"color\" }\nalias { witaj = \"echo czesc-z-configu\" }\nenv { ZLOM_TEST_ENV = \"z-pliku\" }\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            cfg_dir.join("config.rdza"),
            std::fs::Permissions::from_mode(0o600),
        )
        .unwrap();
        // Config jest zaufany tylko przy ~/.zlom bez zapisu grupy/innych.
        std::fs::set_permissions(&cfg_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let mut child = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .env("HOME", &home)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"witaj\necho $ZLOM_TEST_ENV $ZLOM_THEME\nconfig path\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let text = stdout(&out);
    assert!(
        text.contains("czesc-z-configu"),
        "{text} stderr: {}",
        stderr(&out)
    );
    assert!(text.contains("z-pliku color"), "{text}");
    assert!(text.contains("config.rdza"), "{text}");
    std::fs::remove_dir_all(&home).ok();
}

#[test]
fn i18n_english_command_not_found() {
    let out = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .arg("-c")
        .arg("nie-ma-takiej-komendy-zlom")
        .env("ZLOM_LANG", "en")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(127));
    assert!(
        stderr(&out).contains("command not found"),
        "{}",
        stderr(&out)
    );
    let out = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .arg("-c")
        .arg("nie-ma-takiej-komendy-zlom")
        .env("ZLOM_LANG", "pl")
        .output()
        .unwrap();
    assert!(
        stderr(&out).contains("nie znaleziono komendy"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn tui_without_tty_is_clear_error() {
    let out = zlom("tui");
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("tui"), "{}", stderr(&out));
}

// ---------------------------------------------------------------------------
// Audyt bezpieczeństwa: tryby piaskownicy, strażnik, config.
// ---------------------------------------------------------------------------

fn audit_temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "zlom-audit-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(unix)]
fn chmod(path: &std::path::Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
fn sandbox_modes_off_limits_and_errors() {
    let dir = audit_temp_dir("modes");
    let script = dir.join("s.zlom");
    std::fs::write(&script, "echo tryb=$ZLOM_SANDBOX_MODE sekret=[$SEKRET]\n").unwrap();

    // off: jawny brak piaskownicy, zmienne widoczne.
    let out = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .arg("--sandbox=off")
        .arg(&script)
        .env("SEKRET", "widoczny")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(
        stdout(&out).contains("tryb=off sekret=[widoczny]"),
        "{}",
        stdout(&out)
    );

    // limits + clean-env: sekret ukryty.
    let out = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .arg("--sandbox=limits")
        .arg("--clean-env")
        .arg(&script)
        .env("SEKRET", "widoczny")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(
        stdout(&out).contains("tryb=limits sekret=[]"),
        "{}",
        stdout(&out)
    );

    // off + timeout = jawny błąd, skrypt nie startuje.
    let out = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .arg("--sandbox=off")
        .arg("--timeout")
        .arg("5")
        .arg(&script)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(!stdout(&out).contains("tryb="));

    // Nieznany tryb = błąd.
    let out = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .arg("--sandbox=mocny")
        .arg(&script)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn sandbox_full_isolates_or_errors_never_downgrades() {
    let dir = audit_temp_dir("full");
    std::fs::write(dir.join("sekret.txt"), "TAJNE\n").unwrap();
    let script = dir.join("s.zlom");
    std::fs::write(
        &script,
        "echo w-srodku; cat /work/sekret.txt 2>/dev/null || echo sekret-niewidoczny; echo tryb=$ZLOM_SANDBOX_MODE\n",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .arg("--sandbox=full")
        .arg(&script)
        .output()
        .unwrap();
    let text = stdout(&out);
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    if out.status.code() == Some(0) {
        // Izolacja działa: sekret z katalogu skryptu niewidoczny.
        assert!(text.contains("w-srodku"), "{text}");
        assert!(text.contains("sekret-niewidoczny"), "{text}");
        assert!(!text.contains("TAJNE"), "{text}");
        assert!(text.contains("tryb=full"), "{text}");
    } else {
        // Niedostępne w tym środowisku: jasny błąd 126, skrypt NIE
        // uruchomiony w limits (brak markera, komunikat o braku
        // obniżenia).
        assert_eq!(out.status.code(), Some(126), "stderr: {stderr}");
        assert!(!text.contains("w-srodku"), "{text}");
        assert!(stderr.contains("full"), "{stderr}");
        assert!(
            stderr.contains("nie obniżam") || stderr.contains("NIE został"),
            "{stderr}"
        );
    }
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn sandbox_config_mode_applies_to_plain_script() {
    let dir = audit_temp_dir("cfg");
    let home = dir.join("home");
    let zlom_dir = home.join(".zlom");
    std::fs::create_dir_all(&zlom_dir).unwrap();
    #[cfg(unix)]
    {
        chmod(&home, 0o700);
        chmod(&zlom_dir, 0o700);
    }
    std::fs::write(
        zlom_dir.join("config.rdza"),
        "sandbox {\n    mode = \"limits\"\n    clean_env = true\n}\n",
    )
    .unwrap();
    #[cfg(unix)]
    chmod(&zlom_dir.join("config.rdza"), 0o600);
    let script = dir.join("s.zlom");
    std::fs::write(&script, "echo tryb=$ZLOM_SANDBOX_MODE sekret=[$SEKRET]\n").unwrap();

    // Zwykłe `zlom skrypt` z config mode=limits: piaskownica działa.
    let out = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .arg(&script)
        .env("HOME", &home)
        .env("SEKRET", "widoczny")
        .env_remove("ZLOM_SANDBOX_MODE")
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        stdout(&out).contains("tryb=limits sekret=[]"),
        "{}",
        stdout(&out)
    );

    // CLI wygrywa z configiem.
    let out = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .arg("--sandbox=off")
        .arg(&script)
        .env("HOME", &home)
        .env("SEKRET", "widoczny")
        .env_remove("ZLOM_SANDBOX_MODE")
        .output()
        .unwrap();
    assert!(
        stdout(&out).contains("tryb=off sekret=[widoczny]"),
        "{}",
        stdout(&out)
    );

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn guard_strict_refuses_wrapped_destructive() {
    for command in [
        "sudo rm -rf /",
        "exec rm -rf /",
        "env X=1 rm -rf /",
        "command rm -rf /etc",
        "rm -rf /home/../etc",
        "find / -delete",
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_zlom"))
            .arg("-c")
            .arg(command)
            .env("ZLOM_STRICT", "1")
            .output()
            .unwrap();
        assert_ne!(out.status.code(), Some(0), "{command} przeszło strażnika");
    }
    // Bezpieczny odpowiednik przechodzi.
    let dir = audit_temp_dir("guard-ok");
    let out = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .arg("-c")
        .arg("mkdir -p build && touch build/x && rm -rf ./build && echo ok")
        .current_dir(&dir)
        .env("ZLOM_STRICT", "1")
        .output()
        .unwrap();
    assert_eq!(stdout(&out), "ok\n");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn malformed_input_does_not_panic() {
    // Głębokie zagnieżdżenia: błąd składni, nie panic (101) ani zawiecha.
    let deep_parens = "(".repeat(500) + "echo x" + &")".repeat(500);
    let out = zlom(&deep_parens);
    assert_ne!(out.status.code(), Some(101));
    let deep_cmdsub = format!("echo {}x{}", "$(".repeat(200), ")".repeat(200));
    let out = zlom(&deep_cmdsub);
    assert_ne!(out.status.code(), Some(101));
    let out = zlom("echo {1..9223372036854775807..-9223372036854775808} | head -c 20");
    assert_ne!(out.status.code(), Some(101));
}

#[test]
fn plugin_api_install_run_and_command() {
    if Command::new("python3").arg("--version").output().is_err() {
        return;
    }
    let home = std::env::temp_dir().join(format!("zlom-it-plugin-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(home.join(".zlom/plugins")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for d in [&home, &home.join(".zlom"), &home.join(".zlom/plugins")] {
            std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
    }
    let example = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/plugins/witaj-python");
    let run = |command: &str| {
        Command::new(env!("CARGO_BIN_EXE_zlom"))
            .arg("-c")
            .arg(command)
            .env("HOME", &home)
            .output()
            .unwrap()
    };
    let out = run(&format!("plugin install {example}"));
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = run("plugin list");
    assert!(
        stdout(&out).contains("witaj 0.1.0 [python]"),
        "{}",
        stdout(&out)
    );
    let out = run("plugin run witaj Armani");
    assert_eq!(stdout(&out), "witaj, Armani!\n");
    // Komenda zadeklarowana przez plugin, ładowana dynamicznie.
    let out = run("witaj swiecie");
    assert_eq!(stdout(&out), "witaj, swiecie!\n");
    let out = run("plugin disable witaj; plugin run witaj");
    assert_ne!(out.status.code(), Some(0));
    std::fs::remove_dir_all(&home).ok();
}

#[test]
fn backup_snapshot_cli_and_builtin() {
    let home = std::env::temp_dir().join(format!("zlom-it-backup-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(home.join(".zlom/sessions")).unwrap();
    std::fs::write(
        home.join(".zlom/config.rdza"),
        "zlom {\n  theme = \"color\"\n}\n",
    )
    .unwrap();
    std::fs::write(
        home.join(".zlom/sessions/dom.rdza"),
        "session {\n  name = \"dom\"\n}\n",
    )
    .unwrap();
    let cli = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_zlom"))
            .args(args)
            .env("HOME", &home)
            .output()
            .unwrap()
    };
    let out = cli(&["backup", "create", "przed"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(stdout(&out).contains("backup przed:"), "{}", stdout(&out));
    let out = cli(&["backup", "list"]);
    assert!(stdout(&out).contains("przed"), "{}", stdout(&out));
    let out = cli(&["backup", "verify", "przed"]);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    // Zmiana configu: restore bez --force odmawia, z --force przywraca.
    std::fs::write(home.join(".zlom/config.rdza"), "zmieniony\n").unwrap();
    let out = cli(&["backup", "restore", "przed"]);
    assert_ne!(out.status.code(), Some(0));
    let out = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .arg("-c")
        .arg("backup restore przed --force")
        .env("HOME", &home)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(std::fs::read_to_string(home.join(".zlom/config.rdza"))
        .unwrap()
        .contains("color"));
    std::fs::remove_dir_all(&home).ok();
}

#[test]
fn plugin_registry_search_install_publish_via_swapsrv() {
    if Command::new("python3").arg("--version").output().is_err() {
        return;
    }
    let home = std::env::temp_dir().join(format!("zlom-it-registry-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(home.join(".zlom/plugins")).unwrap();
    let registry = home.join("fake-registry");
    std::fs::create_dir_all(&registry).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for d in [&home, &home.join(".zlom"), &home.join(".zlom/plugins")] {
            std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
    }
    // Udawany swapsrv: list/info/get/put na katalogu plików.
    let fake = home.join("fake-swapsrv.sh");
    std::fs::write(
        &fake,
        format!(
            "#!/bin/sh\nDIR='{}'\ncase \"$1\" in\n\
             list) printf '{{\"server\":\"swapsrv\",\"modules\":['; first=1; \
             for f in \"$DIR\"/*.bundle; do [ -e \"$f\" ] || continue; \
             name=$(basename \"$f\" .bundle); ver=$(cat \"$DIR/$name.version\"); \
             [ $first -eq 1 ] || printf ','; first=0; \
             printf '{{\"name\":\"%s\",\"versions\":[{{\"version\":\"%s\",\"file\":\"b.rdza\",\"size\":1,\"sha256\":\"x\",\"description\":\"testowy\",\"kind\":\"rdza-package\"}}]}}' \"$name\" \"$ver\"; \
             done; printf ']}}\\n';;\n\
             info) ver=$(cat \"$DIR/$2.version\") || exit 1; \
             printf '{{\"name\":\"%s\",\"versions\":[{{\"version\":\"%s\",\"file\":\"b.rdza\",\"size\":1,\"sha256\":\"x\",\"description\":\"testowy\",\"kind\":\"rdza-package\"}}]}}\\n' \"$2\" \"$ver\";;\n\
             get) cp \"$DIR/$2.bundle\" \"$7\" && echo \"$2 $3 -> $7\";;\n\
             put) cp \"$2\" \"$DIR/$4.bundle\" && printf %s \"$6\" > \"$DIR/$4.version\" && echo \"put $4 $6\";;\n\
             *) echo \"fake swapsrv: $1\" >&2; exit 2;;\nesac\n",
            registry.display()
        ),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let example = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/plugins/witaj-python");
    let run = |command: &str| {
        Command::new(env!("CARGO_BIN_EXE_zlom"))
            .arg("-c")
            .arg(command)
            .env("HOME", &home)
            .env("ZLOM_SWAPSRV_BIN", &fake)
            .output()
            .unwrap()
    };
    let out = run(&format!("plugin install {example}"));
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = run("plugin publish witaj");
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        stdout(&out).contains("opublikowano plugin witaj"),
        "{}",
        stdout(&out)
    );
    // Usuń lokalną kopię: instalacja ma przyjść z rejestru.
    std::fs::remove_dir_all(home.join(".zlom/plugins/witaj")).unwrap();
    let out = run("plugin search witaj");
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(stdout(&out).contains("witaj 0.1.0"), "{}", stdout(&out));
    let out = run("plugin install witaj");
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        stdout(&out).contains("z rejestru SWAPSRV"),
        "{}",
        stdout(&out)
    );
    let out = run("plugin run witaj Armani");
    assert_eq!(stdout(&out), "witaj, Armani!\n");
    std::fs::remove_dir_all(&home).ok();
}

#[test]
fn mux_windows_cli() {
    let dir = std::env::temp_dir().join(format!("zlom-it-mux-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_zlom"))
            .args(args)
            .env("HOME", &dir)
            .env("ZLOM_MUX_DIR", dir.join("mux"))
            .output()
            .unwrap()
    };
    let cwd = dir.to_string_lossy().to_string();
    let out = run(&["mux", "new", "testwin", &cwd, "-d"]);
    let created = out.status.code();
    let windows = run(&["mux", "windows", "testwin"]);
    let windows_text = stdout(&windows);
    let _ = run(&["mux", "kill", "testwin"]);
    assert_eq!(created, Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(windows.status.code(), Some(0), "{windows_text}");
    assert!(windows_text.contains("0: zlom*"), "{windows_text}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn help_and_man_builtin() {
    for flag in ["-h", "--help"] {
        let out = Command::new(env!("CARGO_BIN_EXE_zlom"))
            .arg(flag)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{flag}");
        assert!(stdout(&out).contains("Użycie"), "{flag}: {}", stdout(&out));
    }
    let out = zlom("man zlom");
    assert_eq!(out.status.code(), Some(0));
    assert!(stdout(&out).contains("Powłoka"), "{}", stdout(&out));
    let out = zlom("man py2rust");
    assert_eq!(out.status.code(), Some(0));
    assert!(stdout(&out).contains("py -> rust"), "{}", stdout(&out));
    let out = zlom("man --list");
    let text = stdout(&out);
    assert_eq!(text.lines().count(), 62, "{text}");
    assert!(text.contains("mouldc") && text.contains("mould2rust"));
    let out = zlom("man nie-ma-takiego");
    assert_eq!(out.status.code(), Some(1));
}

#[test]
fn trap_all_signals() {
    // Dowolny łapalny sygnał, nazwa z SIG i numer.
    let out = zlom("trap 'echo usr1' USR1; kill -USR1 $$; echo done");
    assert_eq!(stdout(&out), "usr1\ndone\n");
    let out = zlom("trap 'echo term' SIGTERM; kill -TERM $$; echo done");
    assert_eq!(stdout(&out), "term\ndone\n");
    let out = zlom("trap 'echo u2' 12; kill -USR2 $$; echo done");
    assert_eq!(stdout(&out), "u2\ndone\n");
    // Ignorowanie i zdejmowanie trapa.
    let out = zlom("trap '' USR1; kill -USR1 $$; echo alive; trap");
    assert_eq!(stdout(&out), "alive\ntrap -- '' USR1\n");
    let out = zlom("trap 'echo T' HUP WINCH; trap -p WINCH; trap - HUP; trap");
    assert_eq!(
        stdout(&out),
        "trap -- 'echo T' WINCH\ntrap -- 'echo T' WINCH\n"
    );
    // Zły sygnał to błąd, nie cisza.
    let out = zlom("trap 'echo x' BOGUS; echo rc=$?");
    assert_eq!(stdout(&out), "rc=1\n");
    // ERR trap.
    let out = zlom("trap 'echo err' ERR; false; echo after");
    assert_eq!(stdout(&out), "err\nafter\n");
}

#[test]
fn trap_subshell_reset() {
    // Trap rodzica jest zresetowany w podpowłoce (sygnał do $BASHPID
    // kończy tylko ją), ale listing nadal go pokazuje jak w bashu.
    let out = zlom("trap 'echo T' USR1; (trap; kill -USR1 $BASHPID; echo sub-alive); echo main");
    assert_eq!(stdout(&out), "trap -- 'echo T' USR1\nmain\n");
    // Sygnał do $$ z podpowłoki trafia do trapa rodzica.
    let out = zlom("trap 'echo T' USR1; (kill -USR1 $$; echo sub-alive); echo main");
    assert_eq!(stdout(&out), "sub-alive\nT\nmain\n");
    // Ignorowany sygnał zostaje ignorowany w podpowłoce.
    let out = zlom("trap '' USR1; (kill -USR1 $BASHPID; echo sub-alive); echo main");
    assert_eq!(stdout(&out), "sub-alive\nmain\n");
    // EXIT trap nie wykonuje się w podpowłoce.
    let out = zlom("trap 'echo bye' EXIT; (echo in-sub); echo main");
    assert_eq!(stdout(&out), "in-sub\nmain\nbye\n");
}

#[test]
fn syntax_errors_have_position() {
    let out = zlom("echo b | | echo c");
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(err.contains("linia 1, kolumna 10"), "stderr: {err}");
    let out = zlom("echo \"unclosed");
    let err = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(err.contains("linia 1, kolumna 6"), "stderr: {err}");
    let out = zlom("if true; then echo x");
    let err = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(err.contains("linia 1"), "stderr: {err}");
    assert!(err.contains("brak `fi`"), "stderr: {err}");
}

#[test]
fn fd_allocation_and_dup() {
    let dir = std::env::temp_dir().join(format!("zlom-fd-it-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("alloc.txt");
    let f = file.display();
    let out = zlom(&format!(
        "exec {{fd}}>{f}; echo via >&$fd; exec {{fd}}>&-; cat {f}; echo fd=$fd"
    ));
    assert_eq!(stdout(&out), "via\nfd=10\n");
    // exec N<plik + read -u N + <&N (plik lądujący na fd N).
    let out = zlom(&format!(
        "printf 'l1\\nl2\\n' > {f}; exec 3<{f}; read -u 3 a; read b <&3; echo \"$a $b\""
    ));
    assert_eq!(stdout(&out), "l1 l2\n");
    // Dup z zamkniętego fd to błąd i komenda się nie wykonuje.
    let out = zlom("echo hi >&10; echo rc=$?");
    assert_eq!(stdout(&out), "rc=1\n");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn shift_too_much_is_silent() {
    let out = zlom("shift; echo rc=$?");
    assert_eq!(stdout(&out), "rc=1\n");
    assert!(out.stderr.is_empty(), "stderr: {:?}", out.stderr);
    let out = zlom("set -- a; shift 2; echo rc=$?; echo $1");
    assert_eq!(stdout(&out), "rc=1\na\n");
}

#[test]
fn dangling_connectors_and_empty_segments_are_syntax_errors() {
    // Wiszący &&/|| i pusty segment przed ; nie mogą cicho znikać
    // przy dzieleniu na segmenty (wcześniej: rc=0).
    for bad in [
        "echo hi &&",
        "echo hi ||",
        "; echo hi",
        ";",
        "echo hi && ; echo bye",
        "echo a && && echo b",
        "echo hi &; echo bye",
    ] {
        let out = zlom(bad);
        assert_eq!(out.status.code(), Some(2), "wejście: {bad}");
    }
    // Poprawne łańcuchy nadal działają, też przez nową linię.
    let out = zlom("echo a &&\necho b");
    assert_eq!(stdout(&out), "a\nb\n");
    let out = zlom("false && echo nie || echo tak");
    assert_eq!(stdout(&out), "tak\n");
}

#[test]
fn syntax_error_stops_source_and_keeps_code_2() {
    // Późniejszy segment nie przykrywa błędu składni kodem 0
    // i nie wykonuje się po nim.
    let out = zlom("echo a; fi; echo b");
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(stdout(&out), "a\n");
    // Pominięty segment &&/|| też musi być poprawny składniowo.
    let out = zlom("false && fi; echo b");
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(stdout(&out), "");
    // Błąd w eval nie zabija zewnętrznego źródła.
    let out = zlom("eval 'echo a; fi; echo b'; echo outer");
    assert_eq!(stdout(&out), "a\nouter\n");
}

#[test]
fn double_negation_and_empty_constructs() {
    let out = zlom("! ! true; echo $?; ! ! ! false; echo $?");
    assert_eq!(stdout(&out), "0\n0\n");
    for bad in ["()", "( ; )", "case x esac", "{ echo a; ; }"] {
        let out = zlom(bad);
        assert_eq!(out.status.code(), Some(2), "wejście: {bad}");
    }
    let out = zlom("case in in esac; echo ok");
    assert_eq!(stdout(&out), "ok\n");
}

#[test]
fn dynamic_variables() {
    // RANDOM: ziarno daje powtarzalną sekwencję w zakresie 0..32767.
    let out = zlom("RANDOM=42; echo $RANDOM; RANDOM=42; echo $RANDOM");
    let text = stdout(&out);
    let lines: Vec<&str> = text.lines().map(|l| l.trim()).collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0], lines[1]);
    let value: i64 = lines[0].parse().unwrap();
    assert!((0..32768).contains(&value));
    let out = zlom("SECONDS=100; echo $SECONDS $PPID $UID $HOSTNAME");
    let text = stdout(&out);
    let fields: Vec<&str> = text.split_whitespace().collect();
    assert_eq!(fields.len(), 4, "wynik: {text}");
    assert_eq!(fields[0], "100");
    assert!(fields[1].parse::<i64>().unwrap() > 0);
    assert!(fields[2].parse::<i64>().is_ok());
    assert!(!fields[3].is_empty());
    let out = zlom("f() { echo $FUNCNAME; }; f; echo \"[$FUNCNAME]\"; echo $ZLOM_VERSION");
    let text = stdout(&out);
    assert!(text.starts_with("f\n[]\n"), "wynik: {text}");
    assert!(text.lines().nth(2).is_some_and(|v| v.contains('.')));
}

#[test]
fn tilde_user_plus_minus_and_case_pattern() {
    let out = zlom("echo ~root ~nosuchuser-zlom-xyz");
    assert_eq!(stdout(&out), "/root ~nosuchuser-zlom-xyz\n");
    let out = zlom("cd /; echo ~+; cd /tmp; echo ~-");
    assert_eq!(stdout(&out), "/\n/\n");
    let out = zlom("x=hello; echo ${x^^l} ${x^h}; y=HELLO; echo ${y,,L}");
    assert_eq!(stdout(&out), "heLLo Hello\nHEllO\n");
}

#[test]
fn doctor_fix_creates_safe_defaults() {
    let home = std::env::temp_dir().join(format!("zlom-it-doctor-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .arg("doctor")
        .arg("--fix")
        .env("HOME", &home)
        .env_remove("ALL_PROXY")
        .output()
        .expect("doctor --fix");
    let text = stdout(&out);
    assert!(text.contains("config zlom"), "wynik: {text}");
    assert!(home.join(".zlom/config.rdza").is_file());
    assert!(home.join(".zlomrc").is_file());
    assert!(home.join(".zlom_history").is_file());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(home.join(".zlom/config.rdza"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
        let mode = std::fs::metadata(home.join(".zlom"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o700);
    }
    // Drugi przebieg nie nadpisuje istniejącego .zlomrc.
    std::fs::write(home.join(".zlomrc"), "# moje\n").unwrap();
    let _ = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .arg("doctor")
        .arg("--fix")
        .env("HOME", &home)
        .env_remove("ALL_PROXY")
        .output()
        .expect("doctor --fix 2");
    assert_eq!(
        std::fs::read_to_string(home.join(".zlomrc")).unwrap(),
        "# moje\n"
    );
    let _ = std::fs::remove_dir_all(&home);
}

// ---------------------------------------------------------------------------
// Automatyzacja: cron / queue / notify
// ---------------------------------------------------------------------------

fn automation_home(tag: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let home = std::env::temp_dir().join(format!(
        "zlom-automation-it-{tag}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&home).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    home
}

fn zlom_home(home: &std::path::Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_zlom"))
        .args(args)
        .env("HOME", home)
        .env_remove("ZLOM_AUTOMATION_DIR")
        .env_remove("ZLOM_NOTIFY")
        .output()
        .expect("nie udało się uruchomić zlom")
}

#[test]
fn cron_add_list_run_persists_private_state() {
    let home = automation_home("cron");
    let out = zlom_home(
        &home,
        &[
            "cron",
            "add",
            "--every",
            "5m",
            "--name",
            "witaj",
            "--",
            "echo cron-dziala >> $HOME/wynik.txt",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert!(
        stdout(&out).contains("dodano zadanie #1"),
        "{}",
        stdout(&out)
    );

    let out = zlom_home(&home, &["cron", "list"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(stdout(&out).contains("witaj"), "{}", stdout(&out));
    assert!(stdout(&out).contains("@every 300"), "{}", stdout(&out));

    // Ten sam stan widzi builtin w powłoce.
    let out = zlom_home(&home, &["-c", "cron list --json"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert!(
        stdout(&out).contains("\"name\":\"witaj\""),
        "{}",
        stdout(&out)
    );

    let out = zlom_home(&home, &["cron", "run", "witaj"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert_eq!(
        std::fs::read_to_string(home.join("wynik.txt")).unwrap(),
        "cron-dziala\n"
    );

    // Stan prywatny: katalog 0700, plik 0600, format .rdza.
    let store = std::fs::read_to_string(home.join(".zlom/cron.rdza")).unwrap();
    assert!(store.contains("schedule = \"@every 300\""), "{store}");
    assert!(store.contains("runs = 1"), "{store}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: std::path::PathBuf| {
            std::fs::metadata(path).unwrap().permissions().mode() & 0o777
        };
        assert_eq!(mode(home.join(".zlom")), 0o700);
        assert_eq!(mode(home.join(".zlom/cron.rdza")), 0o600);
    }

    // disable/enable/remove.
    assert_eq!(
        zlom_home(&home, &["cron", "disable", "witaj"])
            .status
            .code(),
        Some(0)
    );
    assert!(stdout(&zlom_home(&home, &["cron", "list"])).contains("wyłączone"));
    assert_eq!(
        zlom_home(&home, &["cron", "enable", "1"]).status.code(),
        Some(0)
    );
    assert_eq!(
        zlom_home(&home, &["cron", "remove", "witaj"]).status.code(),
        Some(0)
    );
    assert!(stdout(&zlom_home(&home, &["cron", "list"])).contains("brak zadań"));
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn cron_run_due_only_due_jobs_and_advances() {
    let home = automation_home("run-due");
    let out = zlom_home(
        &home,
        &[
            "cron",
            "add",
            "--every",
            "1h",
            "--",
            "echo due >> $HOME/wynik.txt",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    // Jeszcze niewymagalne.
    let out = zlom_home(&home, &["cron", "run-due", "--dry-run"]);
    assert!(
        stdout(&out).contains("brak wymagalnych"),
        "{}",
        stdout(&out)
    );
    let out = zlom_home(&home, &["cron", "run-due"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(!home.join("wynik.txt").exists());
    // Cofamy next_run w pliku stanu (jakby daemon był wyłączony).
    let path = home.join(".zlom/cron.rdza");
    let text = std::fs::read_to_string(&path).unwrap();
    let start = text.find("next_run = ").unwrap() + "next_run = ".len();
    let end = text[start..].find('\n').unwrap() + start;
    let text = format!("{}1{}", &text[..start], &text[end..]);
    std::fs::write(&path, text).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let out = zlom_home(&home, &["cron", "run-due"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert_eq!(
        std::fs::read_to_string(home.join("wynik.txt")).unwrap(),
        "due\n"
    );
    // Następny termin przesunięty w przyszłość: drugi run-due nic nie robi.
    let out = zlom_home(&home, &["cron", "run-due"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        std::fs::read_to_string(home.join("wynik.txt")).unwrap(),
        "due\n"
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn queue_priority_retry_and_statuses() {
    let home = automation_home("queue");
    for args in [
        vec![
            "queue",
            "add",
            "--name",
            "niska",
            "--priority",
            "-5",
            "--",
            "echo niska >> $HOME/kolejnosc.txt",
        ],
        vec![
            "queue",
            "add",
            "--name",
            "wysoka",
            "--priority",
            "5",
            "--",
            "echo wysoka >> $HOME/kolejnosc.txt",
        ],
        vec![
            "queue",
            "add",
            "--name",
            "pada",
            "--retries",
            "1",
            "--retry-delay",
            "0",
            "--",
            "false",
        ],
    ] {
        let out = zlom_home(&home, &args);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{args:?} stderr: {}",
            stderr(&out)
        );
    }
    let out = zlom_home(&home, &["queue", "run"]);
    // Zadanie "pada" ostatecznie failed po 2 próbach -> status 1.
    assert_eq!(out.status.code(), Some(1), "stdout: {}", stdout(&out));
    assert_eq!(
        std::fs::read_to_string(home.join("kolejnosc.txt")).unwrap(),
        "wysoka\nniska\n",
        "wyższy priorytet najpierw, sekwencyjnie"
    );
    let list = stdout(&zlom_home(&home, &["queue", "list"]));
    assert!(list.contains("[done]"), "{list}");
    assert!(list.contains("[failed]"), "{list}");
    assert!(list.contains("próby=2/2"), "{list}");
    // retry wraca do pending, cancel anuluje, clear sprząta zakończone.
    assert_eq!(
        zlom_home(&home, &["queue", "retry", "pada"]).status.code(),
        Some(0)
    );
    assert_eq!(
        zlom_home(&home, &["queue", "cancel", "pada"]).status.code(),
        Some(0)
    );
    let out = zlom_home(&home, &["queue", "clear"]);
    assert!(stdout(&out).contains("usunięto 3"), "{}", stdout(&out));
    assert!(stdout(&zlom_home(&home, &["queue", "list"])).contains("kolejka pusta"));
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn queue_timeout_and_sandbox_limits() {
    let home = automation_home("timeout");
    let out = zlom_home(
        &home,
        &[
            "queue",
            "add",
            "--timeout",
            "1",
            "--name",
            "wolne",
            "--",
            "sleep 5",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let started = std::time::Instant::now();
    let out = zlom_home(&home, &["queue", "run", "--once"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        started.elapsed() < std::time::Duration::from_secs(4),
        "timeout nie zadziałał"
    );
    let list = stdout(&zlom_home(&home, &["queue", "list"]));
    assert!(list.contains("[failed]"), "{list}");
    assert!(list.contains("status_wyjścia=124"), "{list}");

    let out = zlom_home(
        &home,
        &[
            "queue",
            "add",
            "--sandbox",
            "limits",
            "--timeout",
            "10",
            "--",
            "echo z-piaskownicy >> $HOME/wynik.txt",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let out = zlom_home(&home, &["queue", "run"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert_eq!(
        std::fs::read_to_string(home.join("wynik.txt")).unwrap(),
        "z-piaskownicy\n"
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn notify_opt_in_run_wrapper_and_job_errors() {
    let home = automation_home("notify");
    // Ustaw kanały bez pulpitu, potem wyłącz: opt-in domyślnie off.
    assert_eq!(
        zlom_home(&home, &["notify", "on", "--no-desktop"])
            .status
            .code(),
        Some(0)
    );
    assert_eq!(zlom_home(&home, &["notify", "off"]).status.code(), Some(0));
    let out = zlom_home(&home, &["notify", "status"]);
    assert!(stdout(&out).contains("wyłączone"), "{}", stdout(&out));
    // send bez --force przy wyłączonych = błąd, bez logu.
    let out = zlom_home(&home, &["notify", "send", "hej"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(!home.join(".zlom/notifications.log").exists());
    // notify run: jawny wrapper powiadamia mimo globalnego off,
    // zwraca status komendy i dzwoni na stderr.
    let out = zlom_home(&home, &["notify", "run", "--", "false"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stderr.contains(&0x07), "brak dzwonka: {:?}", out.stderr);
    let log = std::fs::read_to_string(home.join(".zlom/notifications.log")).unwrap();
    assert!(log.contains("notify run"), "{log}");
    // Po notify on błąd zadania kolejki też trafia do logu.
    assert_eq!(
        zlom_home(&home, &["notify", "on", "--no-desktop"])
            .status
            .code(),
        Some(0)
    );
    assert_eq!(
        zlom_home(&home, &["queue", "add", "--name", "zle", "--", "false"])
            .status
            .code(),
        Some(0)
    );
    assert_eq!(zlom_home(&home, &["queue", "run"]).status.code(), Some(1));
    let out = zlom_home(&home, &["notify", "log", "5"]);
    assert!(stdout(&out).contains("queue #1 (zle)"), "{}", stdout(&out));
    let _ = std::fs::remove_dir_all(&home);
}

#[cfg(unix)]
#[test]
fn automation_rejects_symlink_store_and_untrusted_script() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let home = automation_home("trust");
    let zlom_dir = home.join(".zlom");
    std::fs::create_dir_all(&zlom_dir).unwrap();
    std::fs::set_permissions(&zlom_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let victim = home.join("victim");
    std::fs::write(&victim, "oryginal").unwrap();
    symlink(&victim, zlom_dir.join("cron.rdza")).unwrap();
    let out = zlom_home(&home, &["cron", "list"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("symlinkiem"), "{}", stderr(&out));
    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "oryginal");
    std::fs::remove_file(zlom_dir.join("cron.rdza")).unwrap();

    // Skrypt zapisywalny dla innych = odrzucenie; 0600 = OK i działa.
    let script = home.join("zadanie.zlom");
    std::fs::write(&script, "echo ze-skryptu >> $HOME/wynik.txt\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o666)).unwrap();
    let script_arg = script.to_string_lossy().to_string();
    let out = zlom_home(&home, &["queue", "add", "--script", &script_arg]);
    assert_eq!(out.status.code(), Some(2), "stdout: {}", stdout(&out));
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o600)).unwrap();
    let out = zlom_home(&home, &["queue", "add", "--script", &script_arg]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let out = zlom_home(&home, &["queue", "run"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert_eq!(
        std::fs::read_to_string(home.join("wynik.txt")).unwrap(),
        "ze-skryptu\n"
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn cron_daemon_detach_executes_and_stops() {
    let home = automation_home("daemon");
    let out = zlom_home(
        &home,
        &[
            "cron",
            "add",
            "--every",
            "1h",
            "--",
            "echo daemon >> $HOME/wynik.txt",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    // Zadanie wymagalne od razu.
    let path = home.join(".zlom/cron.rdza");
    let text = std::fs::read_to_string(&path).unwrap();
    let start = text.find("next_run = ").unwrap() + "next_run = ".len();
    let end = text[start..].find('\n').unwrap() + start;
    std::fs::write(&path, format!("{}1{}", &text[..start], &text[end..])).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let out = zlom_home(&home, &["cron", "daemon", "--detach", "--interval", "1"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert!(
        stdout(&out).contains("daemon działa w tle"),
        "{}",
        stdout(&out)
    );
    // Czekamy na wykonanie zadania przez daemon.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        if home.join("wynik.txt").exists() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "daemon nie wykonał zadania"
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let out = zlom_home(&home, &["cron", "status"]);
    assert!(stdout(&out).contains("daemon: działa"), "{}", stdout(&out));
    let out = zlom_home(&home, &["cron", "daemon", "--stop"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let out = zlom_home(&home, &["cron", "status"]);
    assert!(
        stdout(&out).contains("daemon: nie działa"),
        "{}",
        stdout(&out)
    );
    assert_eq!(
        std::fs::read_to_string(home.join("wynik.txt")).unwrap(),
        "daemon\n"
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn queue_worker_max_jobs() {
    let home = automation_home("worker");
    for _ in 0..2 {
        let out = zlom_home(
            &home,
            &["queue", "add", "--", "echo praca >> $HOME/wynik.txt"],
        );
        assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    }
    let out = zlom_home(
        &home,
        &["queue", "worker", "--interval", "1", "--max-jobs", "2"],
    );
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert_eq!(
        std::fs::read_to_string(home.join("wynik.txt")).unwrap(),
        "praca\npraca\n"
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn watch_notify_on_error_logs() {
    let home = automation_home("watch");
    // Kanały bez pulpitu (test nie zależy od notify-send).
    assert_eq!(
        zlom_home(&home, &["notify", "on", "--no-desktop"])
            .status
            .code(),
        Some(0)
    );
    let watched = home.join("plik.txt");
    std::fs::write(&watched, "a").unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .args([
            "watch",
            watched.to_str().unwrap(),
            "--exec",
            "false",
            "--notify-on-error",
            "--polling",
            "--interval",
            "50",
            "--debounce",
            "0",
            "--max-events",
            "1",
            "--timeout",
            "10",
        ])
        .env("HOME", &home)
        .env_remove("ZLOM_AUTOMATION_DIR")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("watch");
    std::thread::sleep(std::time::Duration::from_millis(400));
    std::fs::write(&watched, "b").unwrap();
    let out = child.wait_with_output().expect("watch wait");
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let log = std::fs::read_to_string(home.join(".zlom/notifications.log")).unwrap();
    assert!(log.contains("watch"), "{log}");
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn automation_readonly_does_not_create_state() {
    let home = automation_home("readonly");
    for args in [
        vec!["cron", "list"],
        vec!["queue", "list"],
        vec!["notify", "status"],
        vec!["cron", "status"],
        vec!["queue", "status"],
    ] {
        let out = zlom_home(&home, &args);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{args:?} stderr: {}",
            stderr(&out)
        );
    }
    assert!(
        !home.join(".zlom").exists(),
        "odczyt utworzył katalog stanu"
    );
    let _ = std::fs::remove_dir_all(&home);
}

// --- Powłoka logowania: Termux woła domyślną powłokę z `-l` ---

fn zlom_args(home: &std::path::Path, args: &[&str], stdin: Option<&str>) -> Output {
    use std::io::Write;
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_zlom"));
    cmd.args(args)
        .env("HOME", home)
        .env("SWAPSRV_AUTOSTART", "0")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = cmd.spawn().expect("nie udało się uruchomić zlom");
    if let Some(input) = stdin {
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
    }
    drop(child.stdin.take());
    child.wait_with_output().expect("zlom wait")
}

#[test]
fn login_shell_flag_l() {
    let home = temp_dir("login");
    // Tak Termux uruchamia sesję: zlom -l (stdin = terminal/potok).
    let out = zlom_args(&home, &["-l"], Some("echo witaj\nexit\n"));
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert!(stdout(&out).contains("witaj"), "{}", stdout(&out));
    let out = zlom_args(&home, &["--login", "-c", "echo dziala"], None);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert_eq!(stdout(&out), "dziala\n");
    let out = zlom_args(&home, &["-l", "-c", "echo dziala"], None);
    assert_eq!(stdout(&out), "dziala\n");
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn login_interactive_combinations() {
    let home = temp_dir("login-combo");
    for args in [
        vec!["-li", "-c", "echo combo"],
        vec!["-il", "-c", "echo combo"],
        vec!["-lic", "echo combo"],
        vec!["--login", "--interactive", "-c", "echo combo"],
        vec!["-i", "-c", "echo combo"],
    ] {
        let out = zlom_args(&home, &args, None);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{args:?} stderr: {}",
            stderr(&out)
        );
        assert_eq!(stdout(&out), "combo\n", "{args:?}");
    }
    // -c z nazwą $0 i argumentami pozycyjnymi, także po -l.
    let out = zlom_args(
        &home,
        &["-lic", "echo $0 $1 $2", "nazwa", "jeden", "dwa"],
        None,
    );
    assert_eq!(stdout(&out), "nazwa jeden dwa\n");
    // -i z potokiem: tryb interaktywny bez TTY nie może paść.
    let out = zlom_args(&home, &["-i"], Some("echo inter\nexit\n"));
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert!(stdout(&out).contains("inter"), "{}", stdout(&out));
    let _ = std::fs::remove_dir_all(&home);
}

#[cfg(unix)]
#[test]
fn login_shell_argv0_dash() {
    use std::os::unix::process::CommandExt;
    let home = temp_dir("login-argv0");
    let out = Command::new(env!("CARGO_BIN_EXE_zlom"))
        .arg0("-zlom")
        .args(["-c", "echo argv0"])
        .env("HOME", &home)
        .env("SWAPSRV_AUTOSTART", "0")
        .output()
        .expect("nie udało się uruchomić zlom");
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert_eq!(stdout(&out), "argv0\n");
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn login_shell_loads_profile_then_rc() {
    let home = temp_dir("login-profile");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).unwrap();
        for (name, body) in [(".zlom_profile", "echo profil\n"), (".zlomrc", "echo rc\n")] {
            let path = home.join(name);
            std::fs::write(&path, body).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
    }
    let out = zlom_args(&home, &["-l", "-c", "echo komenda"], None);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert_eq!(stdout(&out), "profil\nrc\nkomenda\n");
    // Zwykłe -c nie wczytuje plików startowych.
    let out = zlom_args(&home, &["-c", "echo komenda"], None);
    assert_eq!(stdout(&out), "komenda\n");
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn login_shell_script_and_dashdash() {
    let home = temp_dir("login-script");
    let script = home.join("skrypt.zlom");
    std::fs::write(&script, "echo skrypt $1\n").unwrap();
    let script = script.to_str().unwrap().to_string();
    for args in [
        vec!["--", script.as_str(), "arg"],
        vec!["-l", "--", script.as_str(), "arg"],
        vec!["-l", script.as_str(), "arg"],
        vec![script.as_str(), "arg"],
    ] {
        let out = zlom_args(&home, &args, None);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{args:?} stderr: {}",
            stderr(&out)
        );
        assert_eq!(stdout(&out), "skrypt arg\n", "{args:?}");
    }
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn unknown_option_still_code_2() {
    let home = temp_dir("login-unknown");
    for args in [vec!["-x"], vec!["-lx"], vec!["--nie-ma-takiej"]] {
        let out = zlom_args(&home, &args, None);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(stderr(&out).contains("opcja"), "{args:?} {}", stderr(&out));
    }
    // -c bez komendy dalej błąd użycia.
    let out = zlom_args(&home, &["-lc"], None);
    assert_eq!(out.status.code(), Some(2));
    // Podkomendy CLI dalej działają, także po -l.
    let out = zlom_args(&home, &["-l", "--version"], None);
    assert_eq!(out.status.code(), Some(0));
    assert!(stdout(&out).starts_with("zlom "), "{}", stdout(&out));
    let _ = std::fs::remove_dir_all(&home);
}

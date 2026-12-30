//! Testy zgodności z bash: korpus typowych skryptów uruchamiany pod
//! zlom i pod bash, porównujemy stdout i kod wyjścia (stderr ma własne
//! polskie komunikaty i nie jest porównywany). Bez basha w PATH test
//! się pomija.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// (nazwa, skrypt). Skrypty działają w pustym katalogu tymczasowym,
/// stdin to /dev/null; nie wypisują pidów ani dat.
const CORPUS: &[(&str, &str)] = &[
    ("quoting", "x='a  b'; echo \"$x\" $x 'lit $x' \"q$x\""),
    (
        "expansions",
        "x=hello; echo ${x} ${#x} ${x:1:3} ${x/l/L} ${y:-def} ${x^^}",
    ),
    (
        "arrays",
        "a=(one two three); a+=(four); echo ${#a[@]} ${a[1]} ${a[@]}; unset 'a[1]'; echo ${a[@]}",
    ),
    (
        "assoc",
        "declare -A m; m[a]=1; m[b]=2; echo ${m[a]} ${m[b]} ${#m[@]}; printf '%s\\n' \"${!m[@]}\" | sort",
    ),
    (
        "functions",
        "f() { local x=inner; echo \"$x $1\"; return 3; }; x=outer; f arg; echo rc=$? x=$x",
    ),
    (
        "loops",
        "for i in 1 2 3; do echo -n \"$i \"; done; echo; i=0; while [ $i -lt 3 ]; do i=$((i+1)); done; echo $i; for ((j=0;j<3;j++)); do echo -n $j; done; echo",
    ),
    (
        "case",
        "for v in a b c; do case $v in a) echo A;; b) echo B;& c) echo C;; *) echo other;; esac; done",
    ),
    (
        "if-elif",
        "x=2; if [ $x -eq 1 ]; then echo one; elif [ $x -eq 2 ]; then echo two; else echo other; fi",
    ),
    (
        "heredoc",
        "name=world; cat <<EOF\nhello $name\nEOF\ncat <<'EOF'\nno $name here\nEOF",
    ),
    ("herestring", "read a b <<< 'x y'; echo \"$b $a\""),
    (
        "redirects",
        "echo out >f.txt; echo err 2>e.txt; cat f.txt; echo both >b.txt 2>&1; cat b.txt; echo app >>f.txt; cat f.txt",
    ),
    (
        "dup-order",
        "{ echo O; echo E >&2; } >all.txt 2>&1; cat all.txt; { echo O; echo E >&2; } 2>&1 >only-out.txt; echo ---; cat only-out.txt",
    ),
    (
        "fd-alloc",
        "exec {fd}>alloc.txt; echo via-fd >&$fd; exec {fd}>&-; cat alloc.txt; echo fd=$fd",
    ),
    (
        "fd-read",
        "printf 'l1\\nl2\\n' >in.txt; exec 3<in.txt; read -u 3 a; read b <&3; echo \"$a $b\"; exec 3<&-",
    ),
    (
        "fd-close",
        "echo hidden >&-; echo rc=$?; exec 9>&1; echo nine >&9; exec 9>&-",
    ),
    (
        "trap-exit",
        "trap 'echo cleanup' EXIT; echo work",
    ),
    (
        "trap-signal",
        "trap 'echo got-usr1' USR1; kill -USR1 $$; echo after",
    ),
    (
        "trap-ignore",
        "trap '' USR1; kill -USR1 $$; echo alive",
    ),
    (
        "trap-remove",
        "trap 'echo T' USR1; trap - USR1; trap; echo done",
    ),
    (
        "trap-listing",
        "trap 'echo e' EXIT; trap 'echo u' USR1; trap",
    ),
    (
        "trap-err",
        "trap 'echo on-error' ERR; false; echo after; true; echo end",
    ),
    (
        "trap-subshell-reset",
        "trap 'echo T' USR1; (trap; kill -USR1 $BASHPID; echo sub-alive); echo main",
    ),
    (
        "trap-subshell-to-parent",
        "trap 'echo T' USR1; (kill -USR1 $$; echo sub-alive); echo main",
    ),
    (
        "subshell-isolation",
        "x=1; (x=2; echo in=$x); echo out=$x; (exit 7); echo rc=$?",
    ),
    (
        "subshell-cwd",
        "mkdir -p sub; (cd sub; [ \"${PWD##*/}\" = sub ] && echo in-sub); [ \"${PWD##*/}\" != sub ] && echo back",
    ),
    (
        "cmdsub",
        "x=$(echo hi; echo there); echo \"[$x]\"; y=$(exit 3); echo rc=$?",
    ),
    (
        "pipeline-subshell",
        "echo abc | while read l; do x=$l; done; echo \"x=[$x]\"; false | true; echo ${PIPESTATUS[@]}",
    ),
    (
        "arithmetic",
        "echo $((2+3*4)) $((2**10)) $((17%5)); x=5; echo $((x+=2)) $x; ((x>3)) && echo big",
    ),
    (
        "cond",
        "x=abc; [[ $x == a* ]] && echo glob; [[ $x =~ ^a(b+)c$ ]] && echo \"re ${BASH_REMATCH[1]}\"; [[ 3 -gt 2 && -n $x ]] && echo ok",
    ),
    (
        "glob",
        "touch a.txt b.txt c.log; echo *.txt; echo ?.log; echo [ab].txt; echo *.md",
    ),
    (
        "brace-expansion",
        "echo {a,b,c}{1,2}; echo {1..5}; echo {a..e..2}; echo x{,.bak}",
    ),
    (
        "set-e",
        "set -e; echo before; false; echo after",
    ),
    (
        "set-u",
        "set -u; echo ${missing:-fallback}; echo ok",
    ),
    (
        "pipefail",
        "set -o pipefail; false | true; echo rc=$?; true | true; echo rc=$?",
    ),
    (
        "jobs-wait",
        "sleep 0.1 & wait $!; echo rc=$?; false & wait $!; echo rc=$?",
    ),
    (
        "shift",
        "set -- a b c; shift; echo \"$@\"; shift 5; echo rc=$?; shift; echo \"$@\"",
    ),
    (
        "positional",
        "set -- one 'two three'; echo $# \"$@\"; for a in \"$@\"; do echo \"[$a]\"; done",
    ),
    (
        "procsub",
        "diff <(echo same) <(echo same) && echo identical; cat <(echo from-procsub)",
    ),
    (
        "string-ops",
        "p=/a/b/c.txt; echo ${p##*/} ${p%/*} ${p%.txt} ${p/b/B}",
    ),
    (
        "test-builtin",
        "touch f; [ -f f ] && echo file; [ -d . ] && echo dir; [ abc = abc ] && echo eq; [ 1 -lt 2 ] && echo lt",
    ),
    (
        "and-or",
        "true && echo yes || echo no; false && echo yes || echo no; ! false && echo neg",
    ),
    (
        "group-redirect",
        "{ echo one; echo two; } >g.txt; cat g.txt; (echo three) >>g.txt; cat g.txt",
    ),
    (
        "while-read",
        "printf 'a 1\\nb 2\\n' >d.txt; while read k v; do echo \"$k=$v\"; done <d.txt",
    ),
    (
        "exit-code",
        "echo before; exit 5",
    ),
    (
        "for-empty-list",
        "for i in; do echo never; done; echo rc=$?",
    ),
    (
        "nested-functions",
        "inner() { echo inner; }; outer() { inner; echo outer; }; outer",
    ),
    (
        "export-env",
        "export ZLOM_CONF=42; sh -c 'echo $ZLOM_CONF'",
    ),
    (
        "printf-formats",
        "printf '%s-%03d-%.1f\\n' x 7 2.5; printf '%q\\n' 'a b'",
    ),
];

fn run(shell: &str, script: &str, dir: &std::path::Path) -> (String, Option<i32>) {
    let mut child = Command::new(shell)
        .arg("-c")
        .arg(script)
        .current_dir(dir)
        .env("HOME", dir)
        .env("LC_ALL", "C")
        .env("TERM", "dumb")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("nie udało się uruchomić powłoki");
    // Czytamy stdout w wątku, żeby pełny potok nie zablokował dziecka;
    // limit czasu chroni przed zawieszeniem całego korpusu.
    let mut pipe = child.stdout.take().expect("stdout");
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = pipe.read_to_end(&mut buf);
        buf
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        match child.try_wait().expect("try_wait") {
            Some(status) => break Some(status),
            None if Instant::now() > deadline => {
                let _ = child.kill();
                break child.wait().ok();
            }
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    };
    let stdout = reader.join().unwrap_or_default();
    (
        String::from_utf8_lossy(&stdout).to_string(),
        status.and_then(|s| s.code()),
    )
}

/// Normalizacja różnic, które nie są różnicami zachowania:
/// ścieżka katalogu tymczasowego, prefiks SIG w listingu trap
/// (bash: SIGUSR1, zlom: USR1) i pidy w powiadomieniach zadań.
fn normalize(text: &str, dir: &std::path::Path) -> String {
    let dir = dir.to_string_lossy().to_string();
    text.replace(&dir, "<DIR>")
        .lines()
        .map(|line| {
            let line = if line.starts_with("trap -- ") {
                line.replace(" SIG", " ")
            } else {
                line.to_string()
            };
            if line.starts_with('[') {
                // "[1] 12345" -> "[1] <PID>"
                match line.rsplit_once(' ') {
                    Some((head, tail)) if tail.chars().all(|c| c.is_ascii_digit()) => {
                        format!("{head} <PID>")
                    }
                    _ => line,
                }
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn conformance_with_bash() {
    if Command::new("bash")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_err()
    {
        eprintln!("brak bash w PATH — pomijam test zgodności");
        return;
    }
    let zlom = env!("CARGO_BIN_EXE_zlom");
    let base = std::env::temp_dir().join(format!("zlom-conformance-{}", std::process::id()));
    let mut failures = Vec::new();
    for (name, script) in CORPUS {
        let mut results = Vec::new();
        for shell in [zlom, "bash"] {
            let dir = base.join(format!(
                "{name}-{}",
                if shell == zlom { "zlom" } else { "bash" }
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("katalog tymczasowy");
            let (stdout, code) = run(shell, script, &dir);
            results.push((normalize(&stdout, &dir), code));
            let _ = std::fs::remove_dir_all(&dir);
        }
        if results[0] != results[1] {
            failures.push(format!(
                "{name}:\n  skrypt: {script}\n  zlom: {:?} rc={:?}\n  bash: {:?} rc={:?}",
                results[0].0, results[0].1, results[1].0, results[1].1
            ));
        }
    }
    let _ = std::fs::remove_dir_all(&base);
    assert!(
        failures.is_empty(),
        "rozbieżności z bash ({} z {}):\n{}",
        failures.len(),
        CORPUS.len(),
        failures.join("\n")
    );
}

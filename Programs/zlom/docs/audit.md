# Audyt bezpieczeństwa ZLOM — 2026-12-30

Zakres: `Programs/zlom` (powłoka Rust). Obszary: wstrzykiwanie
komend, obejścia strażnika destrukcyjnych komend, zaufanie do
`.zlomrc` / `config.rdza` / wtyczek, limity piaskownicy,
auto-tłumaczenie, uprawnienia historii/audytu, unsafe FFI,
panic/DoS na złośliwym wejściu, path traversal, env injection.

To jest audyt kodu z poprawkami i testami regresji, nie certyfikat.
ZLOM wykonuje kod użytkownika z jego uprawnieniami — jak każda
powłoka. Mechanizmy poniżej zmniejszają ryzyko przypadkowych
i podstawionych działań, nie robią z powłoki granicy bezpieczeństwa
klasy maszyny wirtualnej.

## Piaskownica skryptów: `--sandbox=full|limits|off`

Wybór użytkownika, trzy tryby:

    zlom --sandbox=full   [--timeout N] skrypt [argumenty]
    zlom --sandbox=limits [--timeout N] [--clean-env] skrypt
    zlom --sandbox=off    skrypt
    zlom --sandbox skrypt          # = limits

Domyślny tryb można ustawić w `~/.zlom/config.rdza`:

    sandbox {
        mode = "limits"   # full | limits | off
        timeout = 30      # sekundy, 0 = bez timeoutu
        clean_env = false
    }

albo zmienną `ZLOM_SANDBOX_MODE`. Kolejność pierwszeństwa:
CLI `--sandbox=TRYB` > `ZLOM_SANDBOX_MODE` > config > domyślny
(`--sandbox` bez trybu = `limits`, zwykłe `zlom skrypt` = `off`).
Tryb z configu/env obejmuje też zwykłe `zlom skrypt`. Nieznany
tryb z env/CLI to błąd (kod 2), nie cichy fallback. `off` połączone
z `--timeout`/`--clean-env` to jawny błąd, nie ignorowanie flag.

### `full` — namespaces + chroot + seccomp (tylko Linux x86_64/aarch64)

- `unshare`: user, mount, pid, net, ipc, uts, cgroup namespace.
  Mapowanie jednego uid/gid (skrypt jest rootem 0 w namespace,
  na hoście zwykłym użytkownikiem). Sieć: pusty net namespace,
  loopback opuszczony — brak sieci.
- Prywatne mounty, korzeń tylko do odczytu: bind ro `nosuid,nodev`
  dla `/usr`, `/lib`, `/lib64`, `/bin`, `/sbin` (te, które istnieją)
  i `/etc/ssl`; minimalne `/dev/{null,zero,full,random,urandom,tty}`;
  tmpfs 64 MiB na `/tmp` (`nosuid,nodev,noexec`); świeży `/proc`
  (gdy środowisko go blokuje, np. kontener z maskowanym /proc —
  pusty tmpfs na `/proc` z głośnym ostrzeżeniem; nic z hosta nie
  widać, tylko część programów potrzebujących /proc nie zadziała).
- Widoczny jest **tylko sam plik skryptu** jako `/work/<nazwa>`
  (bind ro). Katalog skryptu, sąsiednie pliki, HOME i reszta dysku
  nie istnieją w środku. Skrypt `source`-ujący sąsiadów w `full`
  nie zadziała — to celowe.
- `chroot` (nie pivot_root), zrzucenie capability bounding set
  i effective/permitted/inheritable, `PR_SET_NO_NEW_PRIVS`,
  `PR_SET_DUMPABLE=0`, zamknięcie fd > 2, limity zasobów jak
  w `limits`, zawsze czyste środowisko (`PATH=/usr/bin:/bin`,
  `HOME=/tmp`, `TMPDIR=/tmp`, opcjonalnie oczyszczone TERM/LANG).
- Seccomp (BPF, denylista zwracająca EPERM, domyślnie allow):
  m.in. mount/umount, chroot, pivot_root, ptrace, moduły jądra,
  bpf, keyring, unshare/setns, io_uring, process_vm_*, reboot.
  To denylista, nie allowlista — słabsza niż profil kontenerowy.
- **Brak cichego obniżenia:** gdy `full` jest niedostępne (brak
  namespace'ów, brak `/usr`, inna architektura niż x86_64/aarch64,
  system inny niż Linux, błąd mounta), skrypt **nie jest
  uruchamiany**, komunikat mówi dlaczego, kod wyjścia 126.
  Nigdy nie spada do `limits` po cichu.
- Jako host-root izolacja jest słabsza (mapowanie daje prawdziwego
  roota hosta) — ostrzeżenie na stderr. Uruchamiaj jako zwykły
  użytkownik.
- `/usr` i systemowe binarki/dane są czytelne w środku. `full`
  nie jest VM: jądro jest wspólne, błąd jądra/seccompa może
  pozwolić na ucieczkę. Do naprawdę nieufnego kodu: osobne konto,
  kontener albo VM.

### `limits` — limity zasobów, bez izolacji plików/sieci

- Timeout ścienny (domyślnie 30 s, max 86400): SIGTERM do grupy
  procesów, 1 s łaski, SIGKILL, kod 124. SIGINT/SIGTERM rodzica
  przekazywane grupie dziecka.
- `setrlimit`: CPU (timeout+5 s, bez timeoutu 60 s), rozmiar
  pliku 64 MiB, otwarte fd 256, core 0; pamięć wirtualna 512 MiB
  i liczba procesów 1024 best-effort (Android bywa kapryśny).
  Krytyczne limity muszą się udać, inaczej dziecko nie startuje.
- `--clean-env`: środowisko tylko `PATH` (oczyszczony z pustych
  i względnych wpisów), `HOME`, `TERM`, `LANG`.
- **Nie izoluje** systemu plików ani sieci: skrypt widzi cały
  dysk i sieć użytkownika. To ograniczenie szkód przypadkowych
  (pętla, fork-bomba, zalanie dysku), nie piaskownica izolacyjna.

### `off` — jawny brak piaskownicy

Osobny proces zlom bez limitów, timeoutu i czyszczenia środowiska.
Świadomy wybór użytkownika.

### Termux / Android

- `full` na Termux/Androidzie zwykle **nie zadziała**: SELinux
  i jądro Androida blokują unprivileged user/mount/pid namespace
  dla aplikacji, układ Termuxa nie ma `/usr`, a Android narzuca
  własny seccomp. `full` zgłosi wtedy jasny błąd i nic nie
  uruchomi (kod 126) — świadomie wybierz `limits` albo uruchom
  kod w osobnym koncie/kontenerze/VM poza telefonem.
- `limits` działa w Termuxie (rlimit/timeout/clean-env), z limitem
  pamięci/procesów best-effort.
- `off` działa wszędzie.

## Strażnik destrukcyjnych komend

Seatbelt, nie sandbox ani ACL. Wykrywa m.in. `rm -rf` na `/`,
`/etc`, HOME i inne drzewa systemowe (też przez `sudo`, `env`,
`command`, `exec`, `xargs`, `nice` i inne wrappery, po normalizacji
ścieżek typu `/home/../etc`), `dd`/`cp`/`tee`/`shred` na urządzenie
blokowe, `mkfs`/`wipefs`/`fdisk` na dysk, `chmod/chown -R` na drzewo
systemowe, `find / -delete`, fork-bomby. Interaktywnie pyta,
nieinteraktywnie ostrzega, `ZLOM_STRICT=1` odmawia, `ZLOM_UNSAFE=1`
i `--unsafe` wyłączają świadomie.

Limity: nie widzi wnętrza skryptów ani tego, co zrobi uruchomiony
program; nie rozwiązuje symlinków celu (symlink do `/etc` może
obejść detekcję); nieznana flaga wrappera z wartością może ukryć
komendę. Nie zastępuje kopii zapasowej ani piaskownicy.

## Pliki startowe: `.zlomrc`, `config.rdza`, wtyczki

Wykonywane tylko, gdy: zwykły plik, właściciel = bieżący
użytkownik, brak zapisu dla grupy/innych, katalog nadrzędny
należy do użytkownika (albo roota) i nie jest zapisywalny dla
grupy/innych, rozmiar ≤ 1 MiB. Odczyt z tego samego uchwytu,
który przeszedł fstat. Symlink dozwolony przy zaufanym katalogu
i celu (dotfiles w repo działają). Wtyczek max 64.
Praktycznie: `chmod 600 ~/.zlomrc ~/.zlom/config.rdza`,
`chmod 700 ~/.zlom ~/.zlom/plugins`, HOME bez zapisu dla
grupy/innych. `config init` tworzy katalog 0700 i plik 0600
przez `create_new` (nie nadpisuje istniejącego pliku/symlinka).

Config `env { ... }` nie może ustawić `LD_*`, `DYLD_*`,
`ZLOM_UNSAFE` i innych zmiennych wyłączających zabezpieczenia,
`HOME`, `RUSTC` ani niebezpiecznego `PATH` (pusty/względny wpis) —
wpis jest odrzucany z ostrzeżeniem. Aliasy i wartości mają limity
rozmiaru/liczby.

## Historia i audyt

- Historia: plik 0600, symlink odrzucany (historia jako symlink
  do synchronizowanego pliku **przestaje działać** — świadoma
  zmiana), odczyt ogona max 8 MiB, wpis max 64 KiB, `HISTSIZE`
  max 100000. Ekspansja `!!`/`!n` nie działa w pojedynczych
  cudzysłowach ani po `\!` (jak bash) — wklejone `echo '!!'`
  nie wykona poprzedniej komendy.
- Audyt: plik 0600, symlink odrzucany, znaki sterujące kodowane
  (`cat` logu nie wstrzykuje sekwencji terminala), po 16 MiB
  przestaje dopisywać (rotacja: logrotate/własna). Audyt nie jest
  odporny na edycję przez właściciela pliku. Zakres: REPL po
  ekspansji historii, `-c`, nazwa skryptu z argumentami; wnętrza
  skryptów/`source`/`eval` nie są osobnymi wpisami.

## Auto-tłumaczenie (`skrypt.py`, obcy shebang)

Wykonuje kod z uprawnieniami użytkownika — to nie piaskownica.
`skrypt.py` po samej nazwie w cwd działa świadomie (funkcja),
ale goła nazwa bez obcego rozszerzenia i bez bitu wykonywalności
nie przesłania komendy z PATH (nie-wykonywalny `ls` z shebangiem
pythona w cwd nie przechwytuje `ls`). Interpreter z shebanga ze
ścieżką musi być absolutny i wykonywalny (`#!./evil` nie działa).
`RUSTC` względny (`./evil`) odrzucany. Źródło max 4 MiB,
kompilacja rustc z timeoutem 120 s i ograniczonym stderr,
katalog tymczasowy 0700 (względny `TMPDIR` ignorowany).
Uruchomiony przetłumaczony program nie ma timeoutu — długie
programy są legalne; do nieufnego kodu użyj `--sandbox`.
Wyłączenie: `ZLOM_NO_AUTOTRANSLATE=1`.

## Inne naprawione obszary

- PATH: wyszukiwanie komend pomija każdy względny wpis PATH
  (nie tylko `.` i pusty); `source nazwa` szuka najpierw w PATH,
  potem w cwd; bundlowane `rdza`/`swapsrv` tylko gdy właściciel
  to my/root i brak zapisu dla grupy/innych.
- Terminal: cwd i gałąź git w prompcie oraz linia/duch historii
  w edytorze mają sanityzowane znaki sterujące (ESC z nazwy
  katalogu/gałęzi/historii nie wstrzykuje sekwencji).
- Panic/DoS: limity głębokości parsera shella (128), formatu
  .rdza (64), regex (grupy 64/100), brace expansion (32),
  extglob (64), `source` (64), `$(...)` (64); glob max 10000
  wyników i 64 poziomy; checked arithmetic w zakresach brace
  (`{1..i64::MAX}` nie panikuje); limity odczytu `source`,
  `$(<plik)` (16 MiB).
- FFI: bufory termios/`struct tm` z wyrównaniem 8 (libc pisze
  pola u32 — gołe `[u8; N]` to UB na ARM); odczyty ponawiają
  po EINTR; `errno` przez `__errno()` na Androidzie/bionic
  i `__errno_location()` na glibc. Handler sygnałów ustawia
  tylko `AtomicBool` (async-signal-safe). Wyścig `tcsetpgrp`
  rodzic/dziecko jest typowy dla job control.
- `exec` z argumentem zawierającym bajt NUL: jasny błąd zamiast
  `execvp("")`. Odpowiedź strażnika czytana z limitem 64 bajtów.

## Znane limity / nienaprawione

- Fork w procesie wielowątkowym (wątki potoków przy fork
  background/coproc/procsub): dziecko używa alokacji i stdio,
  teoretyczne ryzyko deadlocka na lockach malloc/stdio.
  Pełna naprawa wymaga przeprojektowania; `flush_stdio` przed
  forkiem pomaga tylko częściowo.
- `env` builtin i przypisania przed komendą mogą ustawić
  `LD_PRELOAD` dla dziecka — zamierzona semantyka powłoki,
  bezpieczna tylko przy zaufanym wejściu. Podobnie `eval`,
  aliasy, trap, `config edit` ($EDITOR dzielony na słowa,
  nie przez shell string), `translate -o` nadpisujący wskazany
  plik/symlink — jawne działania użytkownika.
- `kill` builtin przyjmuje ujemne pid (grupy) — semantyka kill(2).
- Rekurencja funkcji: limit 512 wywołań; na małym stosie
  (debug/Termux) głęboka rekurencja może wyczerpać stos przed
  limitem — nie zweryfikowano na urządzeniu.
- `full` używa chroot, nie pivot_root, i seccomp denylisty;
  świeży /proc może być niedostępny w kontenerach (pusty /proc
  z ostrzeżeniem). Zachowanie na Termuxie wymaga weryfikacji
  na urządzeniu — oczekiwany jasny błąd 126, nie fallback.

---

# Security audit summary (EN)

Scope: `Programs/zlom` (Rust shell), 2026-12-30. Command
injection, destructive-command guard bypasses, startup-file trust
(`.zlomrc`, `config.rdza`, plugins), sandbox limits,
auto-translate execution, history/audit permissions, unsafe FFI,
panic/DoS on malformed input, path traversal, env injection.
This is a code audit with fixes and regression tests, not a
certification. A shell runs the user's code with the user's
privileges; these mechanisms reduce accidental/planted-action
risk, they do not make the shell a VM-class security boundary.

## Script sandbox: `--sandbox=full|limits|off`

User choice, three modes. Default can be set in
`~/.zlom/config.rdza` (`sandbox { mode = "full|limits|off"
timeout = 30 clean_env = false }`) or `ZLOM_SANDBOX_MODE`.
Precedence: CLI > env > config > default (bare `--sandbox` =
`limits`, plain `zlom script` = `off`). A config/env mode also
applies to plain `zlom script`. Unknown mode from CLI/env is an
error (exit 2), never a silent fallback; `off` combined with
`--timeout`/`--clean-env` is an explicit error.

- `full` (Linux x86_64/aarch64 only): user/mount/pid/net/ipc/
  uts/cgroup namespaces, private mounts, read-only root
  (`/usr`, `/lib`, `/bin`, … bind ro `nosuid,nodev`, minimal
  `/dev`, 64 MiB tmpfs `/tmp`, fresh `/proc` or — where the
  environment blocks it, e.g. masked-proc containers — an empty
  `/proc` with a loud warning). Only the script file itself is
  visible, as `/work/<name>`; its directory, neighbours and HOME
  do not exist inside. Empty net namespace (no network, loopback
  down). chroot (not pivot_root), capabilities dropped,
  `PR_SET_NO_NEW_PRIVS`, fds > 2 closed, rlimits as in `limits`,
  always-clean environment, seccomp denylist (EPERM for mount,
  chroot, ptrace, kernel modules, bpf, unshare/setns, io_uring,
  …; default allow — weaker than an allowlist profile).
  **Never silently downgrades:** if `full` is unavailable (no
  namespaces, no `/usr`, other arch/OS, mount failure) the script
  is **not run**, the message says why, exit code 126. Running
  as host root weakens isolation (warning printed). `/usr` stays
  readable inside; the kernel is shared — for truly untrusted
  code use a separate account, container or VM.
- `limits`: wall-clock timeout (default 30 s, max 86400;
  SIGTERM to the process group, 1 s grace, SIGKILL, exit 124),
  `setrlimit` (CPU, file size 64 MiB, fds 256, core 0; VM 512 MiB
  and processes 1024 best-effort), optional `--clean-env`
  whitelist (`PATH` sanitized of empty/relative entries, `HOME`,
  `TERM`, `LANG`). **No filesystem or network isolation.**
- `off`: explicit no sandbox.
- Termux/Android: `full` will normally **not** work (SELinux/
  Android kernel block unprivileged namespaces for apps, Termux
  has no `/usr`, Android imposes its own seccomp) — it reports a
  clear error and runs nothing (126); consciously choose `limits`
  or run the code elsewhere. `limits` and `off` work in Termux.

## Guard, startup files, history/audit, auto-translate

- Destructive-command guard is a seatbelt, not a sandbox: it
  catches `rm -rf` on system trees also via `sudo`/`env`/
  `command`/`exec`/`xargs`/… wrappers and normalized paths,
  disk-writing `dd`/`cp`/`tee`/`shred`, `mkfs`/`fdisk` on block
  devices, recursive `chmod/chown` on system trees,
  `find / -delete`, fork bombs. Interactive = confirm,
  non-interactive = warn, `ZLOM_STRICT=1` = refuse,
  `ZLOM_UNSAFE=1`/`--unsafe` = consciously off. It does not see
  inside scripts or what a started program does, and does not
  resolve target symlinks.
- Startup files run only if regular file, owned by the user, no
  group/other write, trusted parent directory, ≤ 1 MiB, read
  from the fstat-checked handle; symlinks allowed with trusted
  parent+target. Max 64 plugins. `config init` creates the
  directory 0700 and file 0600 with `create_new` (never
  overwrites a file/symlink). Config `env` cannot set `LD_*`,
  `DYLD_*`, `ZLOM_UNSAFE`-style switches, `HOME`, `RUSTC`, or an
  unsafe `PATH`.
- History: 0600, symlink refused (symlinked history stops
  working — deliberate), 8 MiB tail read cap, 64 KiB entry cap,
  `HISTSIZE` ≤ 100000; `!!`/`!n` not expanded inside single
  quotes or after `\!`. Audit: 0600, symlink refused, control
  characters escaped, stops appending after 16 MiB; not
  tamper-proof against the file owner.
- Auto-translate runs code with user privileges (not a sandbox).
  Bare `script.py` in cwd works deliberately, but a bare
  non-executable shebang file does not shadow a PATH command;
  shebang interpreters with a path must be absolute+executable;
  relative `RUSTC` refused; source ≤ 4 MiB; rustc compile
  timeout 120 s; private 0700 temp dir (relative `TMPDIR`
  ignored). Disable: `ZLOM_NO_AUTOTRANSLATE=1`.
- Also fixed: relative PATH entries skipped in command lookup,
  `source` searches PATH before cwd, bundled `rdza`/`swapsrv`
  ownership/write checks, terminal-escape sanitization for
  prompt cwd/git branch and editor history display, depth
  limits (shell parser 128, .rdza format 64, regex 64/100,
  brace 32, extglob 64, `source`/`$(...)` 64), glob caps
  (10000 results, depth 64), checked brace-range arithmetic,
  aligned termios/`tm` FFI buffers, EINTR retries,
  Android `__errno()` vs glibc `__errno_location()`, `exec`
  NUL-argument error, capped guard-confirm answer.
- Known limits: fork in a multithreaded process (pipe threads)
  theoretical malloc/stdio lock deadlock; `env`/assignments can
  set `LD_PRELOAD` for children (intended shell semantics);
  `eval`/aliases/trap/`config edit`/`translate -o` are explicit
  user actions; function recursion limit 512 may exhaust a small
  stack first (unverified on device); `full` is chroot +
  seccomp denylist, not pivot_root/allowlist; Termux behaviour
  needs on-device verification (expected clear 126, no fallback).

## 2026-12-31 hardening (second pass) + Windows polish

- Relative PATH entries no longer execute cwd binaries on ANY
  execution path (external spawn, `exec`, `env`, editor, plugin
  python/host-exec/swapsrv, android tools, doctor tools, session
  swapsrv, translate rustc/interpreter, MOULD rustc): bare names
  resolve only through absolute PATH entries and the resolved
  path is executed. Helper binaries (adb/fastboot/doctor tools/
  swapsrv) must also be owned by the user/root and not
  group/other-writable; doctor no longer executes tools found by
  walking up from cwd.
- Mux: session-name traversal rejected everywhere; caps on
  clients/windows/panes/grid size/layout recursion; token format
  strictly validated, fail-closed randomness, private atomic
  token/layout/clipboard writes; daemon socket only shared when
  the token file parses; WINDOWS/CLIENTS/SAVE_LAYOUT/NEW_WINDOW
  require the owner uid (a guest token no longer spawns shells);
  handshake/query deadlines; stale-socket cleanup never deletes
  regular files.
- Plugins: manifest `permissions.env` validation actually runs
  (it validated the empty default before) and rejects loader/
  PATH/HOME/interpreter env; version/platform/command shapes
  validated (option/traversal injection via registry/bundle/
  fetch); host-exec allowlist bare name no longer matches an
  absolute path by basename; fs prefixes checked after
  canonicalization (symlink/`~/.` cannot reach HOME, `~/.zlom`,
  `~/.ssh`); entry containment for process/native plugins;
  host-call/write/log caps; bounded JSON-RPC queue; drained+
  capped stderr; trust flags only before plugin args; sign-key
  permissions enforced; copy/integrity streaming with O_NOFOLLOW.
  Residual: exec allowlist is per-program, not per-argument
  (e.g. `git -c core.sshCommand=...` still runs); native plugins
  are trusted code (dlopen), not a sandbox boundary.
- Android/flash: confirmation must bind to a detected/specified
  serial (arbitrary `--confirm` text no longer suffices);
  fastboot requires exactly the detected device and always
  passes `-s`; heimdall requires explicit serial+confirm (the
  wrapper cannot read the serial back — user-declared);
  usb_modeswitch config-file options rejected; logcat/install/
  push/pull/reboot/serial/plink argument shapes allowlisted;
  image inspection streams the hash and requires a regular file.
- Backup/session/tools: private atomic writes (symlink replaced,
  never followed), random staging dirs, streaming hashes, caps
  on scans/entries/bytes, session restore env filtered
  (LD_PRELOAD/PATH-relative/HOME/editor/token rejected), watch/
  sysmon numeric ranges validated, sysmon clear-errors without
  /proc instead of printing zeros.
- Resource limits: script/source/stdin/translate/MOULD inputs
  error on overflow instead of executing a truncated prefix;
  command substitution/pipeline/plugin/compiler output drained
  with caps; printf width/precision/total capped; mapfile/read
  capped; expansion field/byte caps; glob matcher memoized;
  regex repeat iterative; arithmetic recursion capped; editor
  line/completion scans capped; prompt `.git/HEAD` small regular
  file only; TUI listing capped.
- Sandbox `full`: inherited fds closed with close_range (the old
  3..1024 loop left host handles >=1024 reachable via
  /proc/self/fd); setuid/setgid/capability-drop/capset/dumpable
  failures abort with 126 instead of continuing.
- Windows: `cargo check --target x86_64-pc-windows-gnu` passes
  (compile-checked only, not hardware-tested). Mux (no ConPTY+
  named pipes), TUI (no Console/VT raw mode) and sandbox/plugin
  `limits|full` (no Job Objects/AppContainer) return clear
  errors — never a silent downgrade; explicit `off` works.
  `zlom --platform` and `doctor` state this. See
  docs/platforms.md.

# Bezpieczeństwo — granice i audyt

Pełne raporty: Programs/zlom/docs/audit.md, Programs/rdza/docs/audit.md,
Programs/swapsrv/docs/audit.md, Translations/docs/audit.md.
Mapa odpowiedzialności programów: [docs/architektura.md](docs/architektura.md).

## Granice bezpieczeństwa — co chroni, a czego NIE

| Mechanizm | Co daje | Czego NIE zapewnia |
|---|---|---|
| Strażnik destrukcyjnych komend (ZLOM) | hamulec przed pomyłką: pyta/ostrzega przy `rm -rf /`, `mkfs`, `dd of=/dev/...` i podobnych prostych komendach po ekspansji | NIE jest piaskownicą; nie widzi wnętrza skryptów ani cudzych programów; program uruchomiony z powłoki działa z uprawnieniami użytkownika i może zrobić wszystko, co użytkownik |
| `--sandbox=full` | izolacja namespace/chroot/seccomp (ZLOM własna, RDZA bubblewrap), gdy platforma pozwala; niedostępna = jasny błąd, nigdy ciche obniżenie | NIE działa zwykle w Termuxie/Androidzie (SELinux); nie chroni przed błędami samego mechanizmu namespace; dotyczy tylko skryptów/buildów objętych flagą, nie całej sesji |
| `--sandbox=limits` | rlimity zasobów, timeout, czyste środowisko na życzenie | NIE zapewnia izolacji systemowej: ten sam użytkownik, system plików i sieć; kod widzi i może zmieniać pliki użytkownika |
| `--sandbox=off` | jawny brak ograniczeń, świadomy wybór | niczego nie ogranicza |
| Pluginy ZLOM (uprawnienia w manifeście) | deklarowane fs_read/fs_write/network/exec/env, walidacja, `sandbox = "full\|limits\|off"` per plugin | plugin native `.so` z `--trust-native` działa bez izolacji w procesie powłoki; uprawnienia pluginów Python/Rust egzekwuje shim/sandbox, nie jądro, o ile nie wybrano `full` |
| Wrappery SWAPSRV | manifest, capabilities, token i zgoda na publikację, index tylko z loopback | wrapper to zwykły program użytkownika; capabilities są deklaracją i kontraktem, nie wymuszeniem jądra |
| SWAPSRV | bind localhost domyślnie, token zapisu, SHA-256 modułów, limity i rate limit | HTTP bez TLS: token czytelny w sieci lokalnej, jeśli wystawisz serwer poza localhost; indeks modułów TOFU bez podpisu kluczem zaufanym |
| zlom-ai (audyt, strażnik CX80) | offline heurystyki: werdykty OK/WARN/BLOCK, testy modułów, metadata binarek (meth), podsumowania ClamAV/auditd/Wazuh/OpenDKIM | NIE jest antywirusem, SIEM ani sandboxem; skan wzorców da się obejść; jakość zależy od narzędzi i reguł, które podsumowuje |
| `translate --run`, `cola run`, auto-tłumaczenie | prywatny katalog tymczasowy 0700, ostrzeżenie przed uruchomieniem | przetłumaczony/zbudowany kod działa z uprawnieniami użytkownika; to nie jest izolacja |

Zasada ogólna: powłoka nie potrafi odizolować programów, które
uruchamia. Izolację daje tylko `--sandbox=full` tam, gdzie
platforma na nią pozwala, i tylko dla objętego nią skryptu/builda.

## Sandbox: wybór użytkownika
`--sandbox=full|limits|off` w ZLOM-ie i RDZA/COLA (też config/env).
- full: pełna izolacja namespace/chroot/seccomp (ZLOM własna, RDZA
  bubblewrap); niedostępna = jasny błąd, skrypt nie startuje,
  NIGDY ciche obniżenie do limits. W Termuxie/Androidzie full zwykle
  niedostępne (SELinux) — świadomy wybór limits albo kod poza telefonem.
- limits: rlimity, timeout, czyste środowisko; bez izolacji FS/sieci.
- off: jawnie bez piaskownicy.

## Najważniejsze naprawy
- SWAPSRV: constant-time token, timeouty/limity połączeń, walidacja
  protokołu, traversal/symlink, wymagany SHA-256, podpis HMAC weryfikowany.
- ZLOM: obejścia guarda, trust plików startowych/wtyczek, env injection,
  historia/audyt 0600, limity parsera, FFI.
- RDZA/COLA: traversal indeksu/bundle/deb, ekstrakcja archiwów bez
  symlinków, weryfikacja podpisu indeksu też z cache, redirecty
  HTTPS→HTTP odrzucane, zgoda na skrypty maintainerów osobna.
- Translations: stack overflow na głębokim zagnieżdżeniu, wstrzykiwanie
  kodu w generowanych stringach/komentarzach, --run temp 0700, -o symlink.

## Ryzyka resztkowe
Guard to seatbelt, nie sandbox. limits nie izoluje FS/sieci. SWAPSRV
HTTP tylko localhost/Tor/TLS proxy. Unsigned index RDZA akceptowany
z ostrzeżeniem bez require_signatures. --run Translations nie jest sandboxem.

## Hardening 2026-12-31 (wszystkie aplikacje)
- ZLOM: względny PATH nie wykonuje binarek z cwd; gość mux nie spawnuje
  powłok właściciela; pluginy permissions.env naprawdę walidowane,
  host-exec bez dopasowania po basename, prefiksy FS po kanonikalizacji;
  flash --confirm powiązany z wykrytym urządzeniem, fastboot zawsze -s;
  doctor nie wykonuje narzędzi z niezaufanego repo; sandbox full zamyka
  fd >=1024 (close_range), porażki dropu uprawnień abortują; session
  restore filtruje env (LD_PRELOAD/PATH/HOME/tokeny); limity DoS zamiast
  cichego ucinania wejść.
- RDZA/COLA: natywny builder COLA respektuje sandbox (wcześniej
  --sandbox=full był cicho ignorowany), dyrektywy build.rs walidowane
  (rustc-flags tylko -l/-L, niebezpieczne rustc-env odrzucane), cache
  nie zatruwa rustc; SWAPSRV deps i moduły z obowiązkowym SHA-256;
  lockfile czytany i zapisywany atomowo bez symlinków; crates.io limity
  pobierania/rozpakowania, HTTPS-only redirecty, resolver budżet kroków;
  chimera artefakty tylko wewnątrz projektu; maltego CSV/formula
  escaping; autopsy/meth tylko zwykłe pliki, limity, escaping JSON/ANSI;
  adb activity bez shell injection. Testy chimera/autopsy/maltego.
- SWAPSRV: własność modułów (cudzy --force odrzucany), podpis wiąże
  moduł+wersję+body, brak klucza = brak akceptacji podpisu; body po
  autoryzacji; smuggling nagłówków odrzucany; loopback po adresie, nie
  prefiksie nazwy; rate limit z throttlingiem błędów auth; atomowe
  zapisy bez symlinków, audit 0600; streaming zamiast całych plików.
- MOULD: capability nie do obejścia przez default pola klasy, alias ani
  glob-import; limity importów/generyków/REPL; prywatne temp, -o bez
  symlinków, rustc tylko z bezwzględnego PATH, scrub sekretów z env.
- Translations: emit do MOULD waliduje IR (brak wstrzyknięcia przez
  identyfikatory/komentarze), capability nie jest prana z cudzych nazw,
  helpery nie są cieniowane, --run przekazuje argumenty i czyści env.
- Windows: wszystkie projekty przechodzą cargo check
  x86_64-pc-windows-gnu; mux/TUI/sandbox full|limits w ZLOM-ie i full
  w RDZA degradują jasnym błędem, nigdy cicho; 0600/O_NOFOLLOW to
  Unix-only (Windows: check przed zapisem, TOCTOU możliwe).
- .gitignore: klucze/sekrety (*.key, *.pem, .env, keys/) poza repo.
- Testy: ZLOM 331, RDZA 208, SWAPSRV 56, MOULD 40, Translations 79.
  Ryzyka resztkowe: SWAPSRV HTTP cleartext tokenu (LAN/Tor/TLS proxy),
  indeks modułów bez podpisu kluczem zaufanym (TOFU), limits to nie
  izolacja FS/sieci, cola run i --run wykonują kod z prawami usera,
  Windows compile-checked, nie testowane na sprzęcie.

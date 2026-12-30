English [SECURITY.en.md](https://github.com/ArmaniJRK/ZLOM-Rust-shell/blob/fbdcee92e2d41a32d70796c5aaa724021bac4a937fe67af67cb9274a3927d0b4/SECURITY.en.md)

# Bezpieczeństwo — audyt 2026-12-30

Pełne raporty: Programs/zlom/docs/audit.md, Programs/rdza/docs/audit.md,
Programs/swapsrv/docs/audit.md, Translations/docs/audit.md.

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

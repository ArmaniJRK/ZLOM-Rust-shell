# SWAPSRV — audyt bezpieczeństwa (2026-12-30)

Zakres: uwierzytelnianie/autoryzacja, podpisy, path traversal,
limity rozmiaru/czasu, błędy protokołu, publikowanie bibliotek.

## Znalezione i naprawione
- Token porównywany zwykłym `==` (timing) → porównanie constant-time.
- Lista modułów `GET /` publiczna mimo tokenu → wymaga tokenu, gdy ustawiony.
- Brak timeoutów (slowloris), nieograniczona liczba wątków → read/write
  timeout, deadline nagłówka i ciała, limit 64 połączeń (503).
- Body do 512 MB w pamięci → limit 64 MB (config `max_body` w kodzie),
  nagłówki 16 KB, max 64 nagłówki, linia 8 KB.
- Protokół: akceptowane dowolne metody/wersje HTTP, duplikat
  Content-Length, chunked, niekompletne body → ścisła walidacja, 400.
- Path traversal: nazwy z wiodącą kropką, `..`, zakodowane `%2e%2e`,
  `%2f` → percent-decode + walidacja; plik `module.rdza` zastrzeżony
  (nadpisanie metadata); symlinki modułu/wersji/pliku uciekające
  poza root odrzucane (canonicalize).
- Checksum przy publikacji opcjonalny → nagłówek `X-Sha256` wymagany.
- Podpis był tylko przechowywany, nigdy weryfikowany → weryfikacja
  HMAC-SHA256, gdy ustawiony `signing_key` w configu; `require_signature`
  wymusza podpis; klient podpisuje przez `SWAPSRV_SIGN_KEY`. Bez klucza
  podpis jest oznaczony `signature_verified = false` w metadata.
  Uwaga: HMAC to sekret współdzielony, nie podpis asymetryczny Ed25519.
- Zapis nieatomowy → temp + rename; metadata zawsze zapisywane
  (sha256, original_name, signature_verified), escapowanie wartości.
- Audit log: wstrzyknięcie znaków kontrolnych → sanityzacja i limit 512.
- Klient: nazwa pliku z Content-Disposition mogła zawierać ścieżkę
  → tylko basename; timeouty i limit rozmiaru odpowiedzi.
- Bind poza localhost bez tokenu → odmowa startu; krótki token → ostrzeżenie.

## Pozostałe ryzyka (świadome)
- Transport to czysty HTTP: token leci jawnie. Tylko localhost albo
  Tor onion / reverse proxy z TLS. Brak TLS wbudowanego.
- Brak rate-limitingu prób tokenu per IP (tylko limit połączeń i timeout).
- HMAC zamiast Ed25519: kto ma klucz podpisu, może podpisywać.
- Lista/pobieranie przy braku tokenu w configu jest publiczne (localhost).

## Testy regresji
`tests/integration.rs`: traversal zakodowany i zastrzeżona nazwa,
malformed protocol (metoda/wersja/duplikat CL/chunked/oversize),
podpis HMAC (brak/zły/dobry), symlink escape, auth, overwrite, checksum.

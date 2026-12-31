# opendkim-smoke — aplikacja testowa zlom-ai

Syntetyczna konfiguracja OpenDKIM (`opendkim.conf`,
`key.table`, `signing.table`, `trusted.hosts` na przykładowej
domenie example.invalid) i wiadomość `wiadomosc.eml`
z nagłówkiem DKIM-Signature do parsowania w kopii roboczej.
`zlom-ai test app opendkim-smoke` raportuje walidację configu
i nagłówka offline (bez DNS); prawdziwy opendkim, gdy
dostępny, inaczej SKIP części narzędziowej.

Uwaga: Armani napisał „OpenDKM” — rozumiemy to jako OpenDKIM
(podpisywanie i weryfikacja poczty DKIM, milter), bo OpenDKM
jako narzędzie bezpieczeństwa nie występuje. Do sprostowania,
jeśli chodziło o co innego.

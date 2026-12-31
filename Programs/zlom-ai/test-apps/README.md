# Aplikacje testowe zlom-ai

Małe aplikacje-ćwiczenia, na których zlom-ai robi testy offline
i poprawki kodu: buggy-rust, mould-ok, cx80-mix, clamav-smoke (EICAR tylko
w kopii roboczej), audit-smoke, wazuh-smoke, opendkim-smoke, meth-smoke
(syntetyczny ELF w kopii roboczej),
translations-smoke. Uruchamiane komendą `zlom-ai test app NAZWA`
zawsze w kopii roboczej w ~/.zlom-ai/test-apps-work/ — oryginały
w repo nie są zmieniane (buggy-rust ma zostać zepsuty).
Wyłączone z pakietu zlom-ai przez package.exclude w Cargo.toml.

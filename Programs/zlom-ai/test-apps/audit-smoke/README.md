# audit-smoke — aplikacja testowa zlom-ai

Sztuczne logi Linux Audit (`audit.log`, wymyślone dane, bez
prawdziwych użytkowników) do parsowania w kopii roboczej:
nieudane logowanie, exec z /tmp, zmiana /etc/passwd, ANOMALY.
`zlom-ai test app audit-smoke` parsuje je i raportuje anomalie;
prawdziwy auditd, gdy narzędzia i uprawnienia są dostępne,
inaczej SKIP. Na Termuxie bez roota auditd praktycznie
niedostępny — moduł głównie Linux/Debian.

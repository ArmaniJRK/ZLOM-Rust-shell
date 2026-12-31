# wazuh-smoke — aplikacja testowa zlom-ai

Syntetyczne alerty Wazuh (`alerts.json`, sztuczne dane: FIM,
nieudane logowanie, ClamAV, poziom krytyczny, SCA) i fragment
konfiguracji `ossec/etc/ossec.conf` do parsowania w kopii
roboczej. `zlom-ai test app wazuh-smoke` raportuje
podsumowanie i anomalie; prawdziwy Wazuh, gdy zainstalowany
lokalnie, inaczej SKIP. Bez API i bez sieci — tylko lokalne
pliki. Na Termuxie Wazuh praktycznie niedostępny.

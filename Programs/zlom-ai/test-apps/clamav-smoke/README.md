# clamav-smoke — aplikacja testowa zlom-ai

ClamAV offline: czysty plik `clean.txt` plus plik testowy EICAR
generowany dopiero w kopii roboczej `~/.zlom-ai/test-apps-work/`
z części w kodzie (gotowy EICAR nie leży w repo, żeby nie
straszyć skanerów). `zlom-ai test app clamav-smoke` skanuje
kopię: czysty plik ma być OK, EICAR wykryty, gdy clamscan
i baza sygnatur są obecne; bez clamscan jasny SKIP.
Instalacja: Termux `pkg install clamav` + raz online
`freshclam`; Debian `apt install clamav` + `freshclam`.
Sam skan działa potem offline.

#include <stdio.h>
long dodaj(long a, long b) { return a + b; }
const char *powitaj(const char *imie) {
    static char buf[128];
    snprintf(buf, sizeof buf, "witaj %s", imie);
    return buf;
}

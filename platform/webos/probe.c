#include <stdio.h>

static const char *volatile message = "[PROBE 01] Dynamic C main entered";

int main(void)
{
    if (puts(message) == EOF) return 1;
    return fflush(stdout) == 0 ? 0 : 1;
}

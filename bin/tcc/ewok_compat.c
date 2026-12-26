/* Tiny libc compatibility shims for building TinyCC on EwokOS. */
#ifdef __ewokos__
#include <math.h>
#include <stdlib.h>

float strtof(const char *nptr, char **endptr) {
    return (float)strtod(nptr, endptr);
}

long double strtold(const char *nptr, char **endptr) {
    return (long double)strtod(nptr, endptr);
}

long double ldexpl(long double x, int exp) {
    return (long double)ldexp((double)x, exp);
}
#endif

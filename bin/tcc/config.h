/* EwokOS AArch64 static ELF configuration for TinyCC (/bin/tcc). */
#ifndef TCC_EWOKOS_CONFIG_H
#define TCC_EWOKOS_CONFIG_H

#define TCC_VERSION "0.9.28rc-ewokos"
#define TCC_TARGET_ARM64 1
#define TARGETOS_EwokOS 1

#define CONFIG_TCC_STATIC 1
#define CONFIG_TCC_BACKTRACE 0
#define CONFIG_TCC_BCHECK 0
#define CONFIG_TCC_SEMLOCK 0
#define CONFIG_NEW_MACHO 0

#ifndef TCC_LIBTCC1
# define TCC_LIBTCC1 "libtcc1.a"
#endif

#ifndef CONFIG_TCCDIR
# define CONFIG_TCCDIR "/usr/lib/tcc"
#endif

#ifndef CONFIG_TCC_SYSINCLUDEPATHS
# define CONFIG_TCC_SYSINCLUDEPATHS "{B}/include:/usr/include:/usr/include/desk"
#endif

#ifndef CONFIG_TCC_LIBPATHS
# define CONFIG_TCC_LIBPATHS "{B}:/usr/lib"
#endif

#endif /* TCC_EWOKOS_CONFIG_H */

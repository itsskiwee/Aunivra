#ifndef AUNIVRA_STDIO_H
#define AUNIVRA_STDIO_H
#include <stddef.h>
#include <stdarg.h>
int getchar(void);
int putchar(int);
int puts(const char *);
int printf(const char *, ...);
int snprintf(char *, size_t, const char *, ...);
#endif

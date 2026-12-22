#ifndef AUNIVRA_STDLIB_H
#define AUNIVRA_STDLIB_H
#include <stddef.h>
void *malloc(size_t);
void *calloc(size_t, size_t);
void *realloc(void *, size_t);
void free(void *);
char *getenv(const char *);
_Noreturn void exit(int);
_Noreturn void _Exit(int);
_Noreturn void abort(void);
extern char **environ;
#endif

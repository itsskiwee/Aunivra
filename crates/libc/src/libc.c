#include <stddef.h>
#include <stdint.h>
#include <stdarg.h>
#include <string.h>
#include <stdlib.h>
#include <unistd.h>
#include <fcntl.h>
#include <stdio.h>
#include <sys/stat.h>
#include <sys/wait.h>

static unsigned long call(unsigned long n, unsigned long a, unsigned long b,
                          unsigned long c, unsigned long d) {
    register unsigned long fourth __asm__("r10") = d;
    __asm__ volatile("int $0x80" : "+a"(n), "+d"(c)
                     : "D"(a), "S"(b), "r"(fourth) : "memory", "cc");
    return n;
}

void *memcpy(void *restrict dst, const void *restrict src, size_t n) {
    unsigned char *d = dst; const unsigned char *s = src;
    for (size_t i = 0; i < n; ++i) d[i] = s[i];
    return dst;
}
void *memmove(void *dst, const void *src, size_t n) {
    unsigned char *d = dst; const unsigned char *s = src;
    if ((uintptr_t)d < (uintptr_t)s) for (size_t i = 0; i < n; ++i) d[i] = s[i];
    else for (size_t i = n; i; --i) d[i-1] = s[i-1];
    return dst;
}
void *memset(void *dst, int c, size_t n) {
    unsigned char *d = dst;
    for (size_t i = 0; i < n; ++i) d[i] = (unsigned char)c;
    return dst;
}
int memcmp(const void *a, const void *b, size_t n) {
    const unsigned char *x = a, *y = b;
    for (size_t i = 0; i < n; ++i) if (x[i] != y[i]) return (int)x[i] - y[i];
    return 0;
}
size_t strlen(const char *s) { size_t n = 0; while (s[n]) ++n; return n; }
int strncmp(const char *a, const char *b, size_t n) {
    for (size_t i = 0; i < n; ++i) {
        unsigned char x = (unsigned char)a[i], y = (unsigned char)b[i];
        if (x != y || !x) return (int)x - y;
    }
    return 0;
}
int strcmp(const char *a, const char *b) {
    while (*a && *a == *b) { ++a; ++b; }
    return (unsigned char)*a - (unsigned char)*b;
}
char *strcpy(char *restrict dst, const char *restrict src) {
    char *d = dst; do { *d++ = *src; } while (*src++); return dst;
}

ssize_t read(int fd, void *p, size_t n) { return (ssize_t)call(34, fd, (uintptr_t)p, n, 0); }
ssize_t write(int fd, const void *p, size_t n) { return (ssize_t)call(35, fd, (uintptr_t)p, n, 0); }
int close(int fd) { return (int)call(37, fd, 0, 0, 0); }
int pipe(int fd[2]) {
    unsigned long ends[2];
    if (call(36, (uintptr_t)ends, 0, 0, 0)) return -1;
    fd[0] = (int)ends[0]; fd[1] = (int)ends[1]; return 0;
}
int dup(int fd) { return (int)call(38, fd, ~0ul, 0, 0); }
int dup2(int fd, int to) { return (int)call(38, fd, to, 0, 0); }
off_t lseek(int fd, off_t offset, int whence) { return (off_t)call(42, fd, offset, whence, 0); }
int open(const char *p, int flags, ...) {
    unsigned long mode = 0;
    if (flags & O_CREAT) { va_list ap; va_start(ap, flags); mode = va_arg(ap, unsigned int); va_end(ap); }
    return (int)call(41, (uintptr_t)p, strlen(p), flags, mode);
}
int unlink(const char *p) { return (int)call(44, (uintptr_t)p, strlen(p), 0, 0); }
int rmdir(const char *p) { return (int)call(44, (uintptr_t)p, strlen(p), 1, 0); }
int mkdir(const char *p, mode_t mode) { return (int)call(43, (uintptr_t)p, strlen(p), mode, 0); }
int chmod(const char *p, mode_t mode) { return (int)call(46, (uintptr_t)p, strlen(p), mode, 0); }
int stat(const char *p, struct stat *s) {
    unsigned long raw[4];
    if (call(45, (uintptr_t)p, strlen(p), (uintptr_t)raw, 0)) return -1;
    s->st_size = raw[0]; s->st_mode = raw[1]; s->st_kind = raw[2]; s->st_uid = raw[3];
    return 0;
}
pid_t fork(void) { return (pid_t)call(33, 0, 0, 0, 0); }
pid_t getpid(void) { return (pid_t)call(16, 0, 0, 0, 0); }
pid_t getppid(void) { return (pid_t)call(16, 2, 0, 0, 0); }
pid_t waitpid(pid_t pid, int *status, int options) {
    if (pid <= 0 || options) return -1;
    unsigned long result = call(12, pid, 0, 0, 0);
    if (result == ~0ul) return -1;
    if (status) *status = (int)result;
    return pid;
}
int execve(const char *path, char *const argv[], char *const envp[]) {
    unsigned char blob[4096]; size_t at = 4; unsigned counts[2] = {0, 0};
    char *const *vectors[2] = {argv, envp};
    for (unsigned v = 0; v < 2; ++v) {
        if (!vectors[v]) continue;
        while (vectors[v][counts[v]]) {
            if (counts[v] == 16) return -1;
            size_t n = strlen(vectors[v][counts[v]]) + 1;
            if (n > sizeof(blob) - at) return -1;
            memcpy(blob + at, vectors[v][counts[v]], n); at += n; ++counts[v];
        }
    }
    blob[0] = counts[0]; blob[1] = 0; blob[2] = counts[1]; blob[3] = 0;
    call(40, (uintptr_t)path, strlen(path), (uintptr_t)blob, at);
    return -1;
}
_Noreturn void _Exit(int status) { call(0, (unsigned)status, 0, 0, 0); for (;;) {} }
_Noreturn void exit(int status) { _Exit(status); }
_Noreturn void abort(void) { _Exit(134); }
char *getenv(const char *name) {
    size_t n = strlen(name);
    if (!n || !environ) return NULL;
    for (char **p = environ; *p; ++p)
        if (!strncmp(*p, name, n) && (*p)[n] == '=') return *p + n + 1;
    return NULL;
}

struct block { size_t size; struct block *prev, *next; unsigned free; } __attribute__((aligned(16)));
struct arena { size_t size; struct arena *next; struct block *first; } __attribute__((aligned(16)));
static struct arena *arenas;
static unsigned char heap_lock;
static void lock_heap(void) {
    while (__atomic_test_and_set(&heap_lock, __ATOMIC_ACQUIRE)) call(9, 0, 0, 0, 0);
}
static void unlock_heap(void) { __atomic_clear(&heap_lock, __ATOMIC_RELEASE); }

void *malloc(size_t n) {
    if (!n) n = 1;
    if (n > SIZE_MAX - 15) return NULL;
    n = (n + 15) & ~(size_t)15;
    lock_heap();
    struct block *b = NULL;
    for (struct arena *a = arenas; a && !b; a = a->next)
        for (struct block *p = a->first; p; p = p->next)
            if (p->free && p->size >= n) { b = p; break; }
    if (!b) {
        size_t overhead = sizeof(struct arena) + sizeof(struct block);
        if (n > (1ul << 30) - overhead - 4095) { unlock_heap(); return NULL; }
        size_t size = (n + overhead + 4095) & ~(size_t)4095;
        if (size < 16384) size = 16384;
        unsigned long address = call(31, size, 1, 0, 0);
        if (address == ~0ul) { unlock_heap(); return NULL; }
        struct arena *a = (struct arena *)address;
        b = (struct block *)(a + 1);
        a->size = size; a->first = b; a->next = arenas; arenas = a;
        b->size = size - overhead; b->prev = b->next = NULL; b->free = 1;
    }
    if (b->size - n >= sizeof(struct block) + 16) {
        struct block *tail = (struct block *)((unsigned char *)(b + 1) + n);
        tail->size = b->size - n - sizeof(*b); tail->prev = b; tail->next = b->next; tail->free = 1;
        if (tail->next) tail->next->prev = tail;
        b->next = tail; b->size = n;
    }
    b->free = 0;
    unlock_heap();
    return b + 1;
}
void free(void *p) {
    if (!p) return;
    lock_heap();
    struct block *b = (struct block *)p - 1;
    b->free = 1;
    if (b->next && b->next->free) {
        struct block *next = b->next;
        b->size += sizeof(*b) + next->size; b->next = next->next;
        if (b->next) b->next->prev = b;
    }
    if (b->prev && b->prev->free) {
        struct block *prev = b->prev;
        prev->size += sizeof(*b) + b->size; prev->next = b->next;
        if (prev->next) prev->next->prev = prev;
        b = prev;
    }
    if (!b->prev && !b->next) {
        struct arena **link = &arenas;
        while (*link && (*link)->first != b) link = &(*link)->next;
        if (*link) {
            struct arena *a = *link; size_t size = a->size;
            *link = a->next; call(32, (uintptr_t)a, size, 0, 0);
        }
    }
    unlock_heap();
}
void *calloc(size_t count, size_t size) {
    if (size && count > SIZE_MAX / size) return NULL;
    size_t n = count * size; void *p = malloc(n);
    if (p) memset(p, 0, n);
    return p;
}
void *realloc(void *p, size_t n) {
    if (!p) return malloc(n);
    if (!n) { free(p); return NULL; }
    size_t old = ((struct block *)p - 1)->size;
    if (n <= old) return p;
    void *q = malloc(n);
    if (q) { memcpy(q, p, old); free(p); }
    return q;
}

int getchar(void) { unsigned char c; return read(0, &c, 1) == 1 ? c : -1; }
int putchar(int c) { unsigned char b = (unsigned char)c; return write(1, &b, 1) == 1 ? b : -1; }
int puts(const char *s) {
    size_t n = strlen(s), at = 0;
    while (at < n) { ssize_t k = write(1, s + at, n - at); if (k <= 0) return -1; at += (size_t)k; }
    return putchar('\n') < 0 ? -1 : 0;
}

struct sink { char *out; size_t cap, count, used; int fd, failed; char buffer[256]; };
static void emit(struct sink *s, char c) {
    if (s->fd >= 0) {
        s->buffer[s->used++] = c;
        if (s->used == sizeof(s->buffer)) {
            if (write(s->fd, s->buffer, s->used) != (ssize_t)s->used) s->failed = 1;
            s->used = 0;
        }
    } else if (s->cap && s->count < s->cap - 1) s->out[s->count] = c;
    ++s->count;
}
static void number(struct sink *s, unsigned long value, unsigned base) {
    char digits[32]; size_t n = 0;
    do { digits[n++] = "0123456789abcdef"[value % base]; value /= base; } while (value);
    while (n) emit(s, digits[--n]);
}
static int format(struct sink *s, const char *fmt, va_list ap) {
    while (*fmt) {
        if (*fmt != '%') { emit(s, *fmt++); continue; }
        ++fmt;
        if (*fmt == '%') { emit(s, *fmt++); continue; }
        int wide = *fmt == 'l'; if (wide) ++fmt;
        char spec = *fmt; if (!spec) break; ++fmt;
        if (spec == 's') {
            const char *p = va_arg(ap, const char *); if (!p) p = "(null)";
            while (*p) emit(s, *p++);
        } else if (spec == 'c') emit(s, (char)va_arg(ap, int));
        else if (spec == 'd' || spec == 'i') {
            long v = wide ? va_arg(ap, long) : va_arg(ap, int);
            if (v < 0) { emit(s, '-'); number(s, 0ul - (unsigned long)v, 10); }
            else number(s, (unsigned long)v, 10);
        } else if (spec == 'u' || spec == 'x') {
            unsigned long v = wide ? va_arg(ap, unsigned long) : va_arg(ap, unsigned int);
            number(s, v, spec == 'x' ? 16 : 10);
        } else if (spec == 'p') {
            emit(s, '0'); emit(s, 'x'); number(s, (uintptr_t)va_arg(ap, void *), 16);
        } else { emit(s, '%'); emit(s, spec); }
    }
    if (s->fd >= 0 && s->used && write(s->fd, s->buffer, s->used) != (ssize_t)s->used) s->failed = 1;
    if (s->fd < 0 && s->cap) s->out[s->count < s->cap ? s->count : s->cap - 1] = 0;
    return s->failed || s->count > 2147483647 ? -1 : (int)s->count;
}
int printf(const char *fmt, ...) {
    struct sink s = { .fd = 1 }; va_list ap; va_start(ap, fmt);
    int result = format(&s, fmt, ap); va_end(ap); return result;
}
int snprintf(char *out, size_t cap, const char *fmt, ...) {
    struct sink s = { .out = out, .cap = cap, .fd = -1 }; va_list ap; va_start(ap, fmt);
    int result = format(&s, fmt, ap); va_end(ap); return result;
}

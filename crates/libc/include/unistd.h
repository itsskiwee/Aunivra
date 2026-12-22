#ifndef AUNIVRA_UNISTD_H
#define AUNIVRA_UNISTD_H
#include <stddef.h>
typedef long ssize_t;
typedef long off_t;
typedef long pid_t;
#define SEEK_SET 0
#define SEEK_CUR 1
#define SEEK_END 2
ssize_t read(int, void *, size_t);
ssize_t write(int, const void *, size_t);
int close(int);
int pipe(int [2]);
int dup(int);
int dup2(int, int);
off_t lseek(int, off_t, int);
int unlink(const char *);
int rmdir(const char *);
pid_t fork(void);
pid_t getpid(void);
pid_t getppid(void);
int execve(const char *, char *const [], char *const []);
#endif

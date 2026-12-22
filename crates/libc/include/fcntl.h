#ifndef AUNIVRA_FCNTL_H
#define AUNIVRA_FCNTL_H
#define O_RDONLY 1
#define O_WRONLY 2
#define O_RDWR 3
#define O_CREAT 4
#define O_TRUNC 8
#define O_EXCL 16
int open(const char *, int, ...);
#endif

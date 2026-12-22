#ifndef AUNIVRA_STAT_H
#define AUNIVRA_STAT_H
typedef unsigned int mode_t;
struct stat { unsigned long st_size; mode_t st_mode; unsigned int st_kind; unsigned long st_uid; };
#define S_IFREG 1
#define S_IFDIR 2
int stat(const char *, struct stat *);
int mkdir(const char *, mode_t);
int chmod(const char *, mode_t);
#endif

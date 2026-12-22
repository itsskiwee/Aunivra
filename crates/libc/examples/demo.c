#include <assert.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <unistd.h>

extern uintptr_t __stack_chk_guard;

__attribute__((noinline)) static void change_stack_guard(void) {
    volatile char local[32];
    local[0] = 1;
    __asm__ volatile("" : : "r"(local) : "memory");
    __stack_chk_guard ^= 0x100;
}

int main(int argc, char **argv, char **envp) {
    (void)envp;
    if (argc == 2 && !strcmp(argv[1], "canary")) {
        change_stack_guard();
        return 1;
    }
    if (argc) {
        assert(argc == 2 && !strcmp(argv[1], "child"));
        assert(getenv("MODE") && !strcmp(getenv("MODE"), "test"));
        printf("C_CHILD:%s:%d\n", "hello", 42);
        return 37;
    }
    char *p = calloc(8, 1);
    assert(p && !p[0]);
    strcpy(p, "abc");
    p = realloc(p, 20000);
    assert(p && !strcmp(p, "abc"));
    memmove(p + 1, p, 4);
    assert(!strcmp(p, "aabc"));
    free(p);
    char formatted[32];
    assert(snprintf(formatted, sizeof(formatted), "%ld %x", -17l, 42u) == 6);
    assert(!strcmp(formatted, "-17 2a"));
    int fd = open("/tmp/c-demo", O_RDWR | O_CREAT | O_TRUNC, 0600);
    assert(fd >= 0 && write(fd, "abc", 3) == 3);
    assert(lseek(fd, -2, SEEK_END) == 1);
    char bytes[32] = {0};
    assert(read(fd, bytes, 2) == 2 && !memcmp(bytes, "bc", 2));
    struct stat st;
    assert(!stat("/tmp/c-demo", &st) && st.st_size == 3 && st.st_kind == S_IFREG);
    assert(!close(fd) && !unlink("/tmp/c-demo"));
    int ends[2]; assert(!pipe(ends));
    pid_t child = fork(); assert(child >= 0);
    if (!child) {
        close(ends[0]); assert(dup2(ends[1], 1) == 1); close(ends[1]);
        char *args[] = {"c-demo", "child", NULL};
        char *env[] = {"MODE=test", NULL};
        execve("/AUNIVRA/CDEMO.ELF", args, env);
        return 1;
    }
    close(ends[1]);
    ssize_t n = read(ends[0], bytes, sizeof(bytes));
    assert(n == 17 && !memcmp(bytes, "C_CHILD:hello:42\n", 17));
    assert(read(ends[0], bytes, sizeof(bytes)) == 0); close(ends[0]);
    int status; assert(waitpid(child, &status, 0) == child && status == 37);
    child = fork(); assert(child >= 0);
    if (!child) {
        char *args[] = {"c-demo", "canary", NULL};
        execve("/AUNIVRA/CDEMO.ELF", args, NULL);
        return 1;
    }
    assert(waitpid(child, &status, 0) == child && status == 134);
    puts("C_LIBC_PASS");
    return 0;
}

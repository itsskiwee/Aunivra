#include <stdlib.h>
#include <stddef.h>

char **environ;
extern int main(int, char **, char **);
extern void __aunivra_init_stack_guard(void);

_Noreturn void _start(size_t argc, char **argv, char **envp) {
    __aunivra_init_stack_guard();
    environ = envp;
    exit(main((int)argc, argv, envp));
}

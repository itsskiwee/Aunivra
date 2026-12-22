#include <stdint.h>

// The compiler uses this global guard on the freestanding x86-64 target.
uintptr_t __stack_chk_guard = 0x6a09e667f3bcc900ul;

// Called before any protected C function. Prefer the kernel's hardware source.
void __aunivra_init_stack_guard(void) {
    uintptr_t value = 0;
    unsigned long result = 58;
    __asm__ volatile("int $0x80" : "+a"(result)
                     : "D"(&value), "S"(sizeof(value)), "d"(0ul), "r"(0ul)
                     : "memory", "cc");
    if (result != 0) {
        // A weak fallback for machines without a hardware random source.
        unsigned lo, hi;
        __asm__ volatile("rdtsc" : "=a"(lo), "=d"(hi));
        value = ((uintptr_t)hi << 32) ^ lo ^ (uintptr_t)&value;
    }
    value &= ~(uintptr_t)0xff;
    if (!value) value = 0x6a09e667f3bcc900ul;
    __stack_chk_guard = value;
}

_Noreturn void __stack_chk_fail(void) {
    unsigned long result = 0;
    __asm__ volatile("int $0x80" : "+a"(result)
                     : "D"(134ul) : "memory", "cc");
    for (;;) {}
}

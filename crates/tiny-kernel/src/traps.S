.section .text
.code32
.extern tiny_exception
.extern TINY_TICKS
.global tiny_exception_table
.global tiny_timer_irq

.macro ISR_NOERR n
.global tiny_isr_\n
tiny_isr_\n:
    pushl $0
    pushl $\n
    jmp tiny_exception_common
.endm

.macro ISR_ERR n
.global tiny_isr_\n
tiny_isr_\n:
    pushl $\n
    jmp tiny_exception_common
.endm

ISR_NOERR 0
ISR_NOERR 1
ISR_NOERR 2
ISR_NOERR 3
ISR_NOERR 4
ISR_NOERR 5
ISR_NOERR 6
ISR_NOERR 7
ISR_ERR 8
ISR_NOERR 9
ISR_ERR 10
ISR_ERR 11
ISR_ERR 12
ISR_ERR 13
ISR_ERR 14
ISR_NOERR 15
ISR_NOERR 16
ISR_ERR 17
ISR_NOERR 18
ISR_NOERR 19
ISR_NOERR 20
ISR_ERR 21
ISR_NOERR 22
ISR_NOERR 23
ISR_NOERR 24
ISR_NOERR 25
ISR_NOERR 26
ISR_NOERR 27
ISR_NOERR 28
ISR_ERR 29
ISR_ERR 30
ISR_NOERR 31

tiny_exception_common:
.if {programs}
    testb $3, 12(%esp) /* vector, error, eip, cs */
    jnz task_fault
.endif
    cld
    popl %eax
    popl %edx
    andl $-16, %esp
    subl $8, %esp
    pushl %edx
    pushl %eax
    call tiny_exception
1:
    cli
    hlt
    jmp 1b

.section .rodata
.align 4
tiny_exception_table:
/* The linker keeps every handler below 0x7000. */
.word tiny_isr_0, tiny_isr_1, tiny_isr_2, tiny_isr_3
.word tiny_isr_4, tiny_isr_5, tiny_isr_6, tiny_isr_7
.word tiny_isr_8, tiny_isr_9, tiny_isr_10, tiny_isr_11
.word tiny_isr_12, tiny_isr_13, tiny_isr_14, tiny_isr_15
.word tiny_isr_16, tiny_isr_17, tiny_isr_18, tiny_isr_19
.word tiny_isr_20, tiny_isr_21, tiny_isr_22, tiny_isr_23
.word tiny_isr_24, tiny_isr_25, tiny_isr_26, tiny_isr_27
.word tiny_isr_28, tiny_isr_29, tiny_isr_30, tiny_isr_31

.section .text
tiny_timer_irq:
    pushl %eax
    incl %ss:TINY_TICKS
    movb $0x20, %al
    outb %al, $0x20
    popl %eax
.if {programs}
    testb $3, 4(%esp)
    jnz task_tick
.endif
    .global tiny_spurious
tiny_spurious:
    iretl

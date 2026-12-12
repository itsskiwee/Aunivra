/* A ring-3 trap resumes the foreground Rust loop on its original stack.
   No kernel code ever runs on a user-provided stack. */
.section .bss
.align 4
tss: .zero 104
kernel_sp: .zero 4
kernel_cr0: .zero 4

.section .data
.align 8
task_gdt:
    .quad 0, 0x00cf9a000000ffff, 0x00cf92000000ffff
    .quad 0x00cffa000000ffff, 0x00cff2000000ffff
    .word 103, tss
    .byte 0, 0x89, 0, 0
task_gdtr:
    .word 47
    .long task_gdt

.section .text
.code32
.global task_setup, task_resume, task_syscall
task_setup:
    movw $0x10, tss+8
    movw $104, tss+102 /* deny user I/O */
    lgdt task_gdtr
    movw $0x28, %ax
    ltr %ax
    movl %cr0, %eax
    movl %eax, kernel_cr0
    movl $0x9000, %eax
    movl %eax, %cr3
    ret

task_resume:
    pushfl
    cli
    pushal
    movl %esp, kernel_sp
    movl 40(%esp), %edi        /* &mut Frame */
    leal 52(%edi), %eax        /* hardware iret frame + pushal */
    movl %eax, tss+4
    movl kernel_cr0, %eax
    orl $0x80010004, %eax      /* paging, write protect, trap FP */
    movl %eax, %cr0
    movw $0x23, %ax
    movw %ax, %ds
    movw %ax, %es
    movw %ax, %fs
    movw %ax, %gs
    movl %edi, %esp
    popal
    iretl

task_syscall:
    pushal
    xorl %eax, %eax
    jmp kernel_return

task_tick:
    pushal
    movl $1, %eax
    jmp kernel_return

task_fault:
    movl (%esp), %eax          /* normalized exception vector */
    addl $0x100, %eax

kernel_return:
    cld
    movw $0x10, %cx
    movw %cx, %ds
    movw %cx, %es
    movw %cx, %fs
    movw %cx, %gs
    movl kernel_cr0, %ecx
    movl %ecx, %cr0
    movl kernel_sp, %esp
    movl %eax, 28(%esp)        /* kernel return value */
    popal
    popfl
    ret

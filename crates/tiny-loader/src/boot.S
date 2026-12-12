.section .boot,"ax"
.code16
.global boot_start
boot_start:
    cli
    cld
    xorw %ax, %ax
    movw %ax, %ds
    movw %ax, %es
    movw %ax, %ss
    movw $0x7c00, %sp
    movw $disk_packet, %si
    movb $0x42, %ah
    int $0x13
    jc disk_error
    movw $3, %ax
    int $0x10
    /* BIOS conventional memory excludes the EBDA. Only accept an E820
       usable high extent starting at 1 MiB. */
    int $0x12
    movzwl %ax, %ebp
    shll $10, %ebp
    xorl %ebx,%ebx
1:
    xorw %ax,%ax
    movw %ax,%es
    movw $0x7000,%di
    movl $0xe820,%eax
    movl $0x534d4150,%edx
    movl $20,%ecx
    int $0x15
    jc 2f
    cmpl $0x534d4150,%eax
    jne 2f
    cmpl $20,%ecx
    jb 2f
    cmpl $1,%es:16(%di)
    jne 3f
    cmpl $0x100000,%es:(%di)
    jne 3f
    cmpl $0,%es:4(%di)
    jne 3f
    movl %es:8(%di),%edx
    addl $0x100000,%edx
    jc 2f
    /* BIOS fast A20 gate. */
    inb $0x92,%al
    andb $0xfe,%al
    orb $2,%al
    outb %al,$0x92
    jmp 4f
3:
    testl %ebx,%ebx
    jnz 1b
2:
    movl %ebp,%edx
4:
    movl $1,%ebx
    jmp enter

rom_memory:
    /* QEMU fw_cfg RAM_SIZE (little-endian). */
    movw $0x510,%dx
    xorw %ax,%ax
    outw %ax,%dx
    incw %dx
    movw $4,%cx
1:
    inb %dx,%al
    rorl $8,%eax
    loop 1b
    cmpl $0x554d4551,%eax /* "QEMU" */
    jne 3f
    decw %dx
    movw $3,%ax
    outw %ax,%dx
    incw %dx
    movw $4,%cx
1:
    inb %dx,%al
    rorl $8,%eax
    loop 1b
    movl %eax,%ebx
    movw $4,%cx
1:
    inb %dx,%al
    testb %al,%al
    jnz 2f
    loop 1b
    jmp 4f
2:
    movl $0x80000000,%ebx
    jmp 4f
3:
    xorl %ebx,%ebx /* Unknown memory size, leave the pool disabled. */
4:
    movl %ebx,%edx
    movl $0xa0000,%ebp
    xorl %ebx,%ebx

enter:
    cli
    cld
    xorw %ax, %ax
    movw %ax, %ds
    movb $0xff, %al
    outb %al, $0x21
    outb %al, $0xa1
    lgdt gdt_descriptor
    movl %cr0, %eax
    andl $0x9fffffff, %eax /* clear reset CD/NW */
    orl $1, %eax
    movl %eax, %cr0
    ljmpl $0x08, $protected_entry

disk_error:
    movw $0x0e45, %ax
    int $0x10
1:
    hlt
    jmp 1b

.code32
protected_entry:
    movw $0x10, %ax
    movw %ax, %ds
    movw %ax, %es
    movw %ax, %ss
    movw %ax, %fs
    movw %ax, %gs
    /* Fill the stack below the boot sector for high-water measurement. */
    movl $0x7400, %edi
    movl $512, %ecx
    movl $0xa5a5a5a5, %eax
    rep stosl
    movl %edi, %esp
    subl $4, %esp
    pushl %ebp
    pushl %edx
    pushl %ebx
    movl $0x00001000, %eax
    call *%eax
    ud2

.code16
.align 4
disk_packet:
    .byte 0x10, 0
    .word 0x4b53 /* Patched to the kernel's sector count. */
    .word 0
    .word 0x0100 /* Physical load address 0x1000. */
    .quad 1

.align 8
gdt:
    .quad 0
    .quad 0x00cf9a000000ffff
    .quad 0x00cf92000000ffff
gdt_end:
gdt_descriptor:
    .word gdt_end - gdt - 1
    .long gdt

.org 510
    .word 0xaa55

/* The reset ROM needs no BIOS calls, IVT, disk controller or RAM scratch.
   The packer puts the patched sector at +512 and its payload at +1024. */
.section .rom,"ax"
.code16
    cli
    cld
    movw %cs, %ax
    movw %ax, %ds
    xorw %ax, %ax
    movw %ax, %es
    movw $512, %si
    movw $0x7c00, %di
    movw $256, %cx
    rep movsw
    movw $0x1000, %di
    movw %es:disk_packet+2, %cx
    shlw $8, %cx
    rep movsw
    ljmp $0, $rom_memory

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
    movb %dl, boot_drive
    movw $disk_packet, %si
    movb boot_drive, %dl
    movb $0x42, %ah
    int $0x13
    jc disk_error

    /* No paging or high memory: keep the complete system below 32 KiB. */
    movb $0xff, %al
    outb %al, $0x21
    outb %al, $0xa1
    lgdt gdt_descriptor
    movl %cr0, %eax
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
    movl $0x7ff0, %esp
    xorl %ebp, %ebp
    movl $0x00001000, %eax
    jmp *%eax

.code16
.align 4
boot_drive:
    .byte 0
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

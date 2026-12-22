.section .boot,"ax"
.code16
.global boot_start
boot_start:
    cli
    xorw %ax, %ax
    movw %ax, %ds
    movw %ax, %es
    movw %ax, %ss
    movw $0x7c00, %sp
    movb %dl, 0x4ff4
    call serial_init16
    sti
    movw $boot_dap, %si
    movb $0x42, %ah
    movb 0x4ff4, %dl
    int $0x13
    jc boot_error
    ljmp $0, $0x8000
boot_error:
    movw $boot_disk_error, %si
    call serial_print16
    movw $0x0e45, %ax
    int $0x10
1:  hlt
    jmp 1b
/* NS16550A LSR bit 5 is THRE. Remember failure within the BIOS stage. */
.equ UART_WAIT_LIMIT, 10000
serial_init16:
    movb $0, serial_failed
    movw $0x3f9, %dx
    xorb %al, %al
    outb %al, %dx
    movw $0x3fb, %dx
    movb $0x80, %al
    outb %al, %dx
    movw $0x3f8, %dx
    movb $1, %al
    outb %al, %dx
    movw $0x3f9, %dx
    xorb %al, %al
    outb %al, %dx
    movw $0x3fb, %dx
    movb $3, %al
    outb %al, %dx
    movw $0x3fa, %dx
    movb $0xc7, %al
    outb %al, %dx
    movw $0x3fc, %dx
    movb $0x0b, %al
    outb %al, %dx
    ret
serial_print16:
    cmpb $0, serial_failed
    jne 2f
    lodsb
    testb %al, %al
    jz 2f
    pushw %ax
    movw $0x3fd, %dx
    movw $UART_WAIT_LIMIT, %cx
3:  inb %dx, %al
    cmpb $0xff, %al
    je 4f
    testb $0x20, %al
    jnz 5f
    loop 3b
4:  movb $1, serial_failed
    popw %ax
    ret
5:  popw %ax
    movw $0x3f8, %dx
    outb %al, %dx
    jmp serial_print16
2:  ret
serial_failed: .byte 0
boot_disk_error:
    .asciz "AUNIVRA: BIOS_ERROR=0xB001 DISK_STAGE2\r\n"
boot_dap:
    .byte 0x10, 0
    .word 16
    .word 0x8000, 0
    .quad 1
    .org 440
    .fill 70, 1, 0
    .word 0xaa55

.section .stage2,"ax"
.equ BIOS_X64_PAGE_TABLE_BYTES, 0x10000
.equ BIOS_I686_PAGE_TABLE_BYTES, 0x7000
.equ BIOS_BOOT_INFO_BYTES, 0x1000
.equ BIOS_MEMORY_MAP_BYTES, 512 * 24
.code16
.global stage2_start
stage2_start:
    cli
    xorw %ax, %ax
    movw %ax, %ds
    movw %ax, %es
    movw %ax, %ss
    movw $0x7c00, %sp
    cld
    call serial_init16
    call setup_vbe
    cmpl $0, bios_fb_enabled
    je 38f
    movw $vbe_ready_message, %si
    call serial_print16
    jmp 37f
38: movw $vbe_unavailable_message, %si
    call serial_print16
37:
    movl $0, bios_use64
    movl $0x80000000, %eax
    cpuid
    cmpl $0x80000001, %eax
    jb cpu_mode_selected
    movl $0x80000001, %eax
    cpuid
    btl $29, %edx
    jnc cpu_mode_selected
    movl $1, bios_use64
cpu_mode_selected:
    movl $0, 0x4ff0
    movl $0x5000, %edi
    xorl %ebx, %ebx
/* ACPI 6.5, 15.1: EBX zero or carry on the following call ends the list.
 * Keep one probe record beyond the 64 retained slots for carry termination.
 */
.equ E820_CAPACITY, 64
.equ E820_RECORD_BYTES, 24
e820_next:
    movl $1, 20(%edi)
    movl $0xe820, %eax
    movl $0x534d4150, %edx
    movl $E820_RECORD_BYTES, %ecx
    .if TEST_E820_RECORDS
    call e820_fixture
    .else
    int $0x15
    .endif
    jc e820_done
    cmpl $0x534d4150, %eax
    jne e820_bad_signature
    cmpl $20, %ecx
    je e820_keep
    cmpl $E820_RECORD_BYTES, %ecx
    jne e820_bad_length
    testl $1, 20(%edi)
    jz e820_continue
e820_keep:
    cmpl $E820_CAPACITY, 0x4ff0
    jae e820_capacity
    incl 0x4ff0
    addl $E820_RECORD_BYTES, %edi
e820_continue:
    testl %ebx, %ebx
    jnz e820_next
e820_done:
    cmpl $0, 0x4ff0
    je e820_failure
    cmpl $0, bios_use64
    je load_kernel32
    movw $kernel64_dap, %si
    jmp load_selected_kernel
load_kernel32:
    movw $kernel32_dap, %si
load_selected_kernel:
    /* Read at most 32 KiB per EDD call without crossing a 64 KiB boundary.
     * The packers bound the entire staging range to 0x10000..0x80000.
     */
    movw 2(%si), %cx
load_kernel_chunk:
    movw $64, %bx
    cmpw %bx, %cx
    jae kernel_chunk_ready
    movw %cx, %bx
kernel_chunk_ready:
    movw %bx, 2(%si)
    pusha
    movb 0x4ff4, %dl
    movb $0x42, %ah
    int $0x13
    popa
    jc stage2_error
    cmpw %bx, 2(%si)
    jne stage2_error
    subw %bx, %cx
    jz kernel_loaded
    movzwl %bx, %eax
    addl %eax, 8(%si)
    adcl $0, 12(%si)
    addw $0x800, 6(%si)
    jmp load_kernel_chunk
kernel_loaded:
    inb $0x92, %al
    orb $2, %al
    andb $0xfe, %al
    outb %al, $0x92
    lgdt gdt_descriptor
    movl %cr0, %eax
    orl $1, %eax
    movl %eax, %cr0
    ljmpl $0x08, $protected_entry
/* Test the production collector with a legacy record and carry termination.
 * The synthetic 64 KiB regions include all loader/kernel allocations above
 * 1 MiB. The overflow build differs only by one successful response.
 */
.if TEST_E820_RECORDS
e820_fixture:
    cmpl $TEST_E820_RECORDS, %ebx
    jae 1f
    movl %ebx, %eax
    shll $16, %eax
    addl $0x100000, %eax
    movl %eax, 0(%edi)
    movl $0, 4(%edi)
    movl $0x10000, 8(%edi)
    movl $0, 12(%edi)
    movl $1, 16(%edi)
    incl %ebx
    movl $20, %ecx
    movl $0x534d4150, %eax
    clc
    ret
1:  stc
    ret
.endif
e820_bad_signature:
    movw $e820_signature_error, %si
    jmp e820_report
e820_bad_length:
    movw $e820_length_error, %si
    jmp e820_report
e820_capacity:
    movw $e820_capacity_error, %si
    jmp e820_report
e820_failure:
    movw $e820_error, %si
e820_report:
    call serial_print16
    jmp 3f
stage2_error:
    movw $kernel_disk_error, %si
    call serial_print16
    movw $0x0e4b, %ax
    int $0x10
3:  hlt
    jmp 3b
setup_vbe:
    /* 1024x768x24 VBE linear framebuffer, RGB masks red=16 green=8 blue=0. */
    xorw %ax, %ax
    movw %ax, %es
    movw $0x6100, %di
    movw $128, %cx
    rep stosw
    movw $0x4f01, %ax
    movw $0x0118, %cx
    movw $0x6100, %di
    int $0x10
    cmpw $0x004f, %ax
    jne 39f
    movw 0x6100, %ax
    andw $0x0091, %ax
    cmpw $0x0091, %ax
    jne 39f
    cmpw $1024, 0x6112
    jne 39f
    cmpw $768, 0x6114
    jne 39f
    cmpb $24, 0x6119
    jne 39f
    cmpb $6, 0x611b
    jne 39f
    cmpb $8, 0x611f
    jne 39f
    cmpb $16, 0x6120
    jne 39f
    cmpb $8, 0x6121
    jne 39f
    cmpb $8, 0x6122
    jne 39f
    cmpb $8, 0x6123
    jne 39f
    cmpb $0, 0x6124
    jne 39f
    movzwl 0x6110, %eax
    movl %eax, bios_fb_pitch
    imull $768, %eax, %eax
    movl %eax, bios_fb_size
    movl 0x6128, %eax
    movl %eax, bios_fb_base
    testl %eax, %eax
    jz 39f
    movw $0x4f02, %ax
    movw $0x4118, %bx
    int $0x10
    cmpw $0x004f, %ax
    jne 39f
    movl $1024, bios_fb_width
    movl $768, bios_fb_height
    movl $4, bios_fb_format
    movl $1, bios_fb_enabled
39: ret
vbe_ready_message:
    .asciz "AUNIVRA: BIOS_VBE_READY\r\n"
vbe_unavailable_message:
    .asciz "AUNIVRA: BIOS_VBE_UNAVAILABLE\r\n"
e820_signature_error:
    .asciz "AUNIVRA: BIOS_ERROR=0xB006 E820_SIGNATURE\r\n"
e820_length_error:
    .asciz "AUNIVRA: BIOS_ERROR=0xB007 E820_RECORD_LENGTH\r\n"
e820_capacity_error:
    .asciz "AUNIVRA: BIOS_ERROR=0xB004 E820_MAP_CAPACITY\r\n"
e820_error:
    .asciz "AUNIVRA: BIOS_ERROR=0xB002 E820_UNAVAILABLE\r\n"
kernel_disk_error:
    .asciz "AUNIVRA: BIOS_ERROR=0xB003 KERNEL_READ\r\n"
.align 8
kernel64_dap:
    .byte 0x10, 0
kernel64_sectors:
    .word 0x5343
    .word 0, 0x1000
kernel64_lba:
    .quad 0x36344c42414e5541
kernel64_size:
    .long 0x4b53495a
kernel64_entry:
    .quad 0x4b454e5452594241
.align 8
kernel32_dap:
    .byte 0x10, 0
kernel32_sectors:
    .word 0x5333
    .word 0, 0x1000
kernel32_lba:
    .quad 0x33324c42414e5541
kernel32_size:
    .long 0x3332534b
kernel32_entry:
    .quad 0x3332544e45525941
bios_use64:
    .long 0
bios_fb_enabled:
    .long 0
bios_fb_base:
    .long 0
bios_fb_size:
    .long 0
bios_fb_width:
    .long 0
bios_fb_height:
    .long 0
bios_fb_pitch:
    .long 0
bios_fb_format:
    .long 0
.align 8
gdt:
    .quad 0
    .quad 0x00cf9a000000ffff
    .quad 0x00cf92000000ffff
    .quad 0x00af9a000000ffff
gdt_end:
gdt_descriptor:
    .word gdt_end - gdt - 1
    .long gdt
.code32
protected_entry:
    movw $0x10, %ax
    movw %ax, %ds
    movw %ax, %es
    movw %ax, %ss
    movl $0x90000, %esp
    cld
    cmpl $0, bios_use64
    je protected_entry32
    movl $0x10000, %esi
    movl $0x200000, %edi
    movl kernel64_size, %ecx
    rep movsb
    call convert_memory_map
    jc protected_map_error
    call normalize_memory_map
    jc protected_map_error
    call fill_boot_info
    call build_page_tables
    movl $0x100000, %eax
    movl %eax, %cr3
    movl %cr4, %eax
    orl $0x20, %eax
    movl %eax, %cr4
    movl $0xc0000080, %ecx
    rdmsr
    orl $0x100, %eax             /* EFER.LME */
    pushl %edx
    /* NXE is optional even on a long-mode CPU. */
    movl %eax, %esi
    movl $0x80000001, %eax
    cpuid
    btl $20, %edx
    movl %esi, %eax
    jnc 184f
    orl $0x800, %eax             /* EFER.NXE */
184:
    /* CPUID clobbers ECX and EDX. Restore the EFER index and high word. */
    movl $0xc0000080, %ecx
    popl %edx
    movl $0xc0000080, %ecx       /* CPUID also overwrites ECX. */
    wrmsr
    movl %cr0, %eax
    orl $0x80000000, %eax
    movl %eax, %cr0
    ljmpl $0x18, $long_mode_entry

protected_entry32:
    movl $0x10000, %esi
    movl $0x200000, %edi
    movl kernel32_size, %ecx
    rep movsb
    call convert_memory_map
    jc protected_map_error
    call normalize_memory_map
    jc protected_map_error
    call fill_boot_info
    call build_page_tables32
    movl $0x100000, %eax
    movl %eax, %cr3
    movl %cr0, %eax
    orl $0x80000000, %eax
    movl %eax, %cr0
    movl $0xc0400000, %esp
    pushl $0xA000
    pushl $0
    movl kernel32_entry, %edx
    jmp *%edx

convert_memory_map:
    movl $0x5000, %esi
    movl 0x4ff0, %ecx
    movl $0, 0xaff0
    movl $0, map_error_code
4:
    testl %ecx, %ecx
    jz 9f
    movl 0(%esi), %eax
    movl 8(%esi), %edx
    addl %edx, %eax
    movl 4(%esi), %edx
    adcl 12(%esi), %edx
    jc map_range_error
    movl 8(%esi), %eax
    orl 12(%esi), %eax
    jz 8f
    movl 16(%esi), %eax
    cmpl $1, %eax
    jne 5f
    cmpl $0, 4(%esi)
    jne 40f
    cmpl $0x00100000, 0(%esi)
    jb 5f
40:
    call split_usable_region
    jc map_capacity_error
    jmp 8f
5:
    movl 0(%esi), %eax
    movl %eax, map_base_lo
    movl 4(%esi), %eax
    movl %eax, map_base_hi
    movl 8(%esi), %eax
    movl %eax, map_length_lo
    movl 12(%esi), %eax
    movl %eax, map_length_hi
    movl 16(%esi), %eax
    cmpl $3, %eax
    je 6f
    cmpl $4, %eax
    je 7f
    cmpl $5, %eax
    je 10f
    movl $2, %eax
    jmp 11f
6:  movl $3, %eax
    jmp 11f
7:  movl $4, %eax
    jmp 11f
10: movl $10, %eax
11:
    cmpl $0, map_base_hi
    jne 12f
    cmpl $0x00100000, map_base_lo
    jae 12f
    movl $2, %eax
12:
    movl %eax, map_kind
    movl 20(%esi), %eax
    movl %eax, map_attributes
    call emit_map_record
    jc map_capacity_error
8:  addl $24, %esi
    decl %ecx
    jmp 4b
9:  clc
    ret

split_usable_region:
    movl 0(%esi), %eax
    movl %eax, map_cursor_lo
    movl 4(%esi), %eax
    movl %eax, map_cursor_hi
    movl 0(%esi), %eax
    addl 8(%esi), %eax
    movl %eax, map_end_lo
    movl 4(%esi), %eax
    adcl 12(%esi), %eax
    jc map_range_error
    movl %eax, map_end_hi
    movl 20(%esi), %eax
    movl %eax, map_attributes

    movl $0x00100000, map_res_start
    movl $0, map_res_start_hi
    movl $0x00110000, map_res_end
    movl $0, map_res_end_hi
    movl $2, map_res_kind
    call split_at_reservation
    jc 29f

    movl $0x00181000, map_res_start
    movl $0, map_res_start_hi
    movl $0x00189000, map_res_end
    movl $0, map_res_end_hi
    movl $6, map_res_kind
    call split_at_reservation
    jc 29f

    movl $0x00200000, map_res_start
    movl $0, map_res_start_hi
    movl kernel64_size, %eax
    cmpl $0, bios_use64
    jne 22f
    movl kernel32_size, %eax
22: addl $0xfff, %eax
    andl $0xfffff000, %eax
    addl $0x00200000, %eax
    jc map_range_error
    movl %eax, map_res_end
    movl $0, map_res_end_hi
    movl $5, map_res_kind
    call split_at_reservation
    jc 29f

    movl map_end_lo, %eax
    movl %eax, map_target_lo
    movl map_end_hi, %eax
    movl %eax, map_target_hi
    movl $1, map_kind
    call emit_cursor_to_target
29: ret

split_at_reservation:
    cmpl $0, map_cursor_hi
    jne 28f
    cmpl $0, map_end_hi
    jne 23f
    movl map_end_lo, %eax
    cmpl map_res_start, %eax
    jbe 28f
23: cmpl $0, map_cursor_hi
    jne 28f
    movl map_cursor_lo, %eax
    cmpl map_res_end, %eax
    jae 28f
    movl map_cursor_lo, %eax
    cmpl map_res_start, %eax
    jae 24f
    movl map_res_start, %eax
    movl %eax, map_target_lo
    movl $0, map_target_hi
    cmpl $0, map_end_hi
    jne 231f
    movl map_end_lo, %edx
    cmpl map_target_lo, %edx
    jae 231f
    movl %edx, map_target_lo
231:
    movl $1, map_kind
    call emit_cursor_to_target
    jc 30f
    movl map_target_lo, %eax
    movl %eax, map_cursor_lo
    movl map_target_hi, %eax
    movl %eax, map_cursor_hi
    cmpl $0, map_end_hi
    jne 24f
    movl map_cursor_lo, %eax
    cmpl map_end_lo, %eax
    jae 28f
24: cmpl $0, map_cursor_hi
    jne 28f
    movl map_res_end, %eax
    movl %eax, map_target_lo
    movl $0, map_target_hi
    cmpl $0, map_end_hi
    jne 25f
    movl map_end_lo, %edx
    cmpl map_target_lo, %edx
    jae 25f
    movl %edx, map_target_lo
25: movl map_res_kind, %eax
    movl %eax, map_kind
    call emit_cursor_to_target
    jc 30f
    movl map_target_lo, %eax
    movl %eax, map_cursor_lo
    movl map_target_hi, %eax
    movl %eax, map_cursor_hi
28: clc
30: ret

emit_cursor_to_target:
    movl map_cursor_lo, %eax
    movl %eax, map_base_lo
    movl map_cursor_hi, %eax
    movl %eax, map_base_hi
    movl map_target_lo, %eax
    subl map_cursor_lo, %eax
    movl %eax, map_length_lo
    movl map_target_hi, %eax
    sbbl map_cursor_hi, %eax
    movl %eax, map_length_hi
    movl map_length_lo, %eax
    orl map_length_hi, %eax
    jz 26f
    call emit_map_record
    ret
26: clc
    ret

emit_map_record:
    movl 0xaff0, %eax
    cmpl $512, %eax
    jae 27f
    imull $24, %eax, %eax
    addl $0xb000, %eax
    movl map_base_lo, %edx
    movl %edx, 0(%eax)
    movl map_base_hi, %edx
    movl %edx, 4(%eax)
    movl map_length_lo, %edx
    movl %edx, 8(%eax)
    movl map_length_hi, %edx
    movl %edx, 12(%eax)
    movl map_kind, %edx
    movl %edx, 16(%eax)
    movl map_attributes, %edx
    movl %edx, 20(%eax)
    incl 0xaff0
    clc
    ret
27: stc
    ret

map_capacity_error:
    cmpl $5, map_error_code
    je 14f
    movl $4, map_error_code
14:
    stc
    ret
map_range_error:
    movl $5, map_error_code
    stc
    ret

normalize_memory_map:
    movl 0xaff0, %eax
    movl %eax, map_original_count
    testl %eax, %eax
    jz map_overlap_error
    movl $1, map_sort_i
30: movl map_sort_i, %eax
    cmpl map_original_count, %eax
    jae 36f
    imull $24, %eax, %eax
    addl $0xb000, %eax
    movl %eax, %esi
    movl $map_sort_temp, %edi
    movl $6, %ecx
    rep movsl
    movl map_sort_i, %eax
    movl %eax, map_sort_j
31: cmpl $0, map_sort_j
    je 34f
    movl map_sort_j, %eax
    decl %eax
    imull $24, %eax, %eax
    addl $0xb000, %eax
    movl %eax, %esi
    movl 4(%esi), %eax
    cmpl map_sort_temp+4, %eax
    ja 32f
    jb 34f
    movl 0(%esi), %eax
    cmpl map_sort_temp, %eax
    jbe 34f
32: movl map_sort_j, %eax
    imull $24, %eax, %eax
    addl $0xb000, %eax
    movl %eax, %edi
    movl $6, %ecx
    rep movsl
    decl map_sort_j
    jmp 31b
34: movl map_sort_j, %eax
    imull $24, %eax, %eax
    addl $0xb000, %eax
    movl %eax, %edi
    movl $map_sort_temp, %esi
    movl $6, %ecx
    rep movsl
    incl map_sort_i
    jmp 30b
36:
    movl $0xb000, map_norm_read
    addl $24, map_norm_read
    movl $0xb000, map_norm_write
    movl $1, map_norm_write_count
    movl map_original_count, %eax
    decl %eax
    movl %eax, map_norm_remaining
37: cmpl $0, map_norm_remaining
    jz 45f
    movl map_norm_write, %esi
    movl 0(%esi), %eax
    addl 8(%esi), %eax
    movl %eax, map_prev_end_lo
    movl 4(%esi), %eax
    adcl 12(%esi), %eax
    jc map_overlap_error
    movl %eax, map_prev_end_hi
    movl map_norm_read, %edi
    movl 4(%edi), %eax
    cmpl map_prev_end_hi, %eax
    jb map_overlap_error
    ja 39f
    movl 0(%edi), %eax
    cmpl map_prev_end_lo, %eax
    jb map_overlap_error
    ja 39f
    movl 16(%esi), %eax
    cmpl 16(%edi), %eax
    jne 39f
    movl 20(%esi), %eax
    cmpl 20(%edi), %eax
    jne 39f
    movl 8(%esi), %eax
    addl 8(%edi), %eax
    movl %eax, 8(%esi)
    movl 12(%esi), %eax
    adcl 12(%edi), %eax
    jc map_overlap_error
    movl %eax, 12(%esi)
    jmp 42f
39: movl map_norm_write, %edi
    addl $24, %edi
    movl map_norm_read, %esi
    movl $6, %ecx
    pushl %ecx
    rep movsl
    popl %ecx
    addl $24, map_norm_write
    incl map_norm_write_count
42: addl $24, map_norm_read
    decl map_norm_remaining
    jmp 37b
45: movl map_norm_write, %esi
    subl $24, %esi
    movl 0(%esi), %eax
    addl 8(%esi), %eax
    movl 4(%esi), %edx
    adcl 12(%esi), %edx
    jc map_overlap_error
    movl map_norm_write_count, %eax
    movl %eax, 0xaff0
    clc
    ret
map_overlap_error:
    movl $5, map_error_code
    stc
    ret

protected_map_error:
    cmpl $4, map_error_code
    jne 46f
    movl $e820_capacity_error, %esi
    jmp 47f
46: movl $map_overlap_error_text, %esi
47: call serial_print32
48: cli
    hlt
    jmp 48b

serial_print32:
    cmpb $0, serial_failed
    jne 49f
    lodsb
    testb %al, %al
    jz 49f
    pushl %eax
    movw $0x3fd, %dx
    movl $UART_WAIT_LIMIT, %ecx
50: inb %dx, %al
    cmpb $0xff, %al
    je 51f
    testb $0x20, %al
    jnz 52f
    loop 50b
51: movb $1, serial_failed
    popl %eax
    ret
52: popl %eax
    movw $0x3f8, %dx
    outb %al, %dx
    jmp serial_print32
49: ret

map_overlap_error_text:
    .asciz "AUNIVRA: BIOS_ERROR=0xB005 E820_MAP_OVERLAP_OR_RANGE\r\n"

/* ACPI 6.5 §5.2.5: scan the first KiB of the EBDA, then the BIOS ROM.
 * Paging is still off and the protected-mode segments are flat.
 */
find_rsdp:
    movzwl 0x40e, %esi
    shll $4, %esi
    cmpl $0x80000, %esi
    jb rsdp_rom
    cmpl $0x9fc00, %esi
    ja rsdp_rom
    leal 1024(%esi), %edx
    call scan_rsdp
    testl %eax, %eax
    jnz rsdp_return
rsdp_rom:
    movl $0xe0000, %esi
    movl $0x100000, %edx
scan_rsdp:
    leal 20(%esi), %eax
    cmpl %edx, %eax
    ja rsdp_missing
    cmpl $0x20445352, (%esi)
    jne rsdp_next
    cmpl $0x20525450, 4(%esi)
    jne rsdp_next
    movl %esi, %edi
    movl $20, %ecx
    xorl %eax, %eax
rsdp_checksum:
    addb (%edi), %al
    incl %edi
    loop rsdp_checksum
    testb %al, %al
    jnz rsdp_next
    movl %esi, %eax
rsdp_return:
    ret
rsdp_next:
    addl $16, %esi
    jmp scan_rsdp
rsdp_missing:
    xorl %eax, %eax
    ret

fill_boot_info:
    movl $0, 0xA000
    movl $0, 0xA004
    movl $0, 0xA008
    movl $0, 0xA00c
    movl $0x494e5541, 0xA000
    movl $0x00415256, 0xA004
    movl $2, 0xA008
    movl $168, 0xA00c
    movl $0x0000B000, 0xA010
    movl $0, 0xA014
    movl 0xaff0, %eax
    movl %eax, 0xA018
    movl $0, 0xA01c
    movl $0x00200000, 0xA020
    movl $0, 0xA024
    cmpl $0, bios_use64
    je 17f
    movl $0x80000000, 0xA028
    movl $0xffffffff, 0xA02c
    movl kernel64_size, %eax
    movl %eax, 0xA030
    movl $0, 0xA034
    movl $0x7fff8000, 0xA038
    movl $0xffffffff, 0xA03c
    jmp 18f
17:
    movl $0xc0000000, 0xA028
    movl $0, 0xA02c
    movl kernel32_size, %eax
    movl %eax, 0xA030
    movl $0, 0xA034
    movl $0xc03f8000, 0xA038
    movl $0, 0xA03c
18:
    movl $0x8000, 0xA040
    movl $0, 0xA044
    call find_rsdp
    movl %eax, 0xA048
    movl $0, 0xA04c
    movl bios_fb_base, %eax
    movl %eax, 0xA050
    movl $0, 0xA054
    movl bios_fb_size, %eax
    movl %eax, 0xA058
    movl $0, 0xA05c
    movl bios_fb_width, %eax
    movl %eax, 0xA060
    movl bios_fb_height, %eax
    movl %eax, 0xA064
    movl bios_fb_pitch, %eax
    movl %eax, 0xA068
    movl bios_fb_format, %eax
    movl %eax, 0xA06c
    movl $0x00100000, 0xA070
    movl $0, 0xA074
    movl $0, 0xA078
    movl $0, 0xA07c
    cmpl $0, bios_fb_enabled
    je 181f
    movl bios_fb_base, %eax
    andl $0xfff, %eax
    cmpl $0, bios_use64
    je 182f
    addl $0xc0000000, %eax
    movl %eax, 0xA078
    movl $0xffffffff, 0xA07c
    jmp 181f
182:
    addl $0xc0400000, %eax
    movl %eax, 0xA078
181:
    movl $BIOS_X64_PAGE_TABLE_BYTES, 0xA080
    movl $0, 0xA084
    cmpl $0, bios_use64
    jne 183f
    movl $BIOS_I686_PAGE_TABLE_BYTES, 0xA080
183:
    movl $BIOS_BOOT_INFO_BYTES, 0xA088
    movl $0, 0xA08c
    movl $BIOS_MEMORY_MAP_BYTES, 0xA090
    movl $0, 0xA094
    movl $0, 0xA098
    movl $0, 0xA09c
    movl $0, 0xA0a0
    movl $0, 0xA0a4
    ret

build_page_tables32:
    movl $0x00100000, %edi
    xorl %eax, %eax
    movl $7168, %ecx
    rep stosl
    movl $0x00101003, 0x00100000
    movl $0x00102003, 0x00100c00
    cmpl $0, bios_fb_enabled
    je 211f
    movl $0x00103003, 0x00100c04
    movl $0x00104003, 0x00100c08
    movl $0x00105003, 0x00100c0c
    movl $0x00106003, 0x00100c10
    movl bios_fb_base, %eax
    andl $0xfffff000, %eax
    movl bios_fb_size, %ecx
    movl bios_fb_base, %edx
    andl $0xfff, %edx
    addl %edx, %ecx
    addl $0xfff, %ecx
    shrl $12, %ecx
    movl $0x00103000, %edi
    xorl %ebx, %ebx
212:
    testl %ecx, %ecx
    jz 211f
    movl %eax, %edx
    orl $0x1b, %edx
    movl %edx, (%edi,%ebx,4)
    addl $0x1000, %eax
    incl %ebx
    decl %ecx
    jmp 212b
211:
    movl $0, %ebx
    movl $0x00101000, %edi
    movl $1024, %ecx
19:
    movl %ebx, %eax
    orl $3, %eax
    movl %eax, 0(%edi)
    addl $0x1000, %ebx
    addl $4, %edi
    loop 19b
    movl $0x00200000, %eax
    movl $0x00102000, %edi
    movl kernel32_size, %ecx
    addl $0xfff, %ecx
    shrl $12, %ecx
20:
    testl %ecx, %ecx
    jz 21f
    movl %eax, 0(%edi)
    orl $1, 0(%edi)
    addl $0x1000, %eax
    addl $4, %edi
    decl %ecx
    jmp 20b
21:
    movl $0x00181003, 0x00102fe0
    movl $0x00182003, 0x00102fe4
    movl $0x00183003, 0x00102fe8
    movl $0x00184003, 0x00102fec
    movl $0x00185003, 0x00102ff0
    movl $0x00186003, 0x00102ff4
    movl $0x00187003, 0x00102ff8
    movl $0x00188003, 0x00102ffc
    ret

build_page_tables:
    movl $0x00100000, %edi
    xorl %eax, %eax
    movl $16384, %ecx
    rep stosl
    movl $0x00101003, 0x00100000
    movl $0x00106003, 0x00100ff8
    movl $0x00102003, 0x00101000
    movl $0x00103003, 0x00101008
    movl $0x00104003, 0x00101010
    movl $0x00105003, 0x00101018
    movl $0x00107003, 0x00106ff0
    movl $0x0010a003, 0x00106fe8
    movl $0, %ebx
    movl $0x00102000, %edi
    movl $4, %esi
13:
    movl $512, %ecx
14:
    movl %ebx, %eax
    orl $0x83, %eax
    movl %eax, 0(%edi)
    movl $0, 4(%edi)
    addl $8, %edi
    addl $0x200000, %ebx
    loop 14b
    decl %esi
    jnz 13b
    /* High kernel window at PML4[511], PDP[510]. */
    movl $0x00200083, 0x00107000
    movl $0x00109003, 0x00107000
    movl $0x00108003, 0x0010aff8
    cmpl $0, bios_fb_enabled
    je 161f
    movl $0x0010b003, 0x00106ff8
    movl $0x0010c003, 0x0010b000
    movl $0x0010d003, 0x0010b008
    movl $0x0010e003, 0x0010b010
    movl $0x0010f003, 0x0010b018
    movl bios_fb_base, %eax
    andl $0xfffff000, %eax
    movl bios_fb_size, %ecx
    movl bios_fb_base, %edx
    andl $0xfff, %edx
    addl %edx, %ecx
    addl $0xfff, %ecx
    shrl $12, %ecx
    movl $0x0010c000, %edi
    xorl %ebx, %ebx
162:
    testl %ecx, %ecx
    jz 161f
    movl %eax, %edx
    orl $0x1b, %edx
    movl %edx, (%edi,%ebx,8)
    movl $0, 4(%edi,%ebx,8)
    addl $0x1000, %eax
    incl %ebx
    decl %ecx
    jmp 162b
161:
    /* Kernel pages are read-only; the stack has its own writable mapping. */
    movl $0x200000, %eax
    movl $0x00109000, %edi
    movl kernel64_size, %ecx
    addl $0xfff, %ecx
    shrl $12, %ecx
15:
    testl %ecx, %ecx
    jz 16f
    movl %eax, %edx
    orl $1, %edx
    movl %edx, 0(%edi)
    movl $0, 4(%edi)
    addl $0x1000, %eax
    addl $8, %edi
    decl %ecx
    jmp 15b
16:
    movl $0x181003, 0x00108fc0
    movl $0x182003, 0x00108fc8
    movl $0x183003, 0x00108fd0
    movl $0x184003, 0x00108fd8
    movl $0x185003, 0x00108fe0
    movl $0x186003, 0x00108fe8
    movl $0x187003, 0x00108ff0
    movl $0x188003, 0x00108ff8
    ret

.code64
long_mode_entry:
    movw $0x10, %ax
    movw %ax, %ds
    movw %ax, %es
    movw %ax, %ss
    movabsq $0xffffffff80000000, %rsp
    subq $8, %rsp
    movq $0, (%rsp)
    movq $0xA000, %rdi
    movabsq kernel64_entry, %rax
    jmp *%rax

.align 4
map_error_code: .long 0
map_base_lo: .long 0
map_base_hi: .long 0
map_length_lo: .long 0
map_length_hi: .long 0
map_attributes: .long 0
map_kind: .long 0
map_cursor_lo: .long 0
map_cursor_hi: .long 0
map_end_lo: .long 0
map_end_hi: .long 0
map_target_lo: .long 0
map_target_hi: .long 0
map_res_start: .long 0
map_res_start_hi: .long 0
map_res_end: .long 0
map_res_end_hi: .long 0
map_res_kind: .long 0
map_original_count: .long 0
map_sort_i: .long 0
map_sort_j: .long 0
map_norm_read: .long 0
map_norm_write: .long 0
map_norm_write_count: .long 0
map_norm_remaining: .long 0
map_prev_end_lo: .long 0
map_prev_end_hi: .long 0
map_sort_temp: .space 24, 0

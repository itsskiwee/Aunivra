ENTRY(_start)
KERNEL_BASE = 0xffffffff80000000;
KERNEL_PHYSICAL_BASE = 0x00200000;

PHDRS
{
    text PT_LOAD FLAGS(5);   /* read + execute */
    rodata PT_LOAD FLAGS(4); /* read only */
    data PT_LOAD FLAGS(6);   /* read + write */
}

SECTIONS
{
    .text KERNEL_BASE : AT(KERNEL_PHYSICAL_BASE) { __text_start = .; *(.text .text.*) } :text
    .rodata ALIGN(4096) : AT(KERNEL_PHYSICAL_BASE + (ADDR(.rodata) - KERNEL_BASE)) { __rodata_start = .; *(.rodata .rodata.*) } :rodata
    .ro_after_init ALIGN(4096) : AT(KERNEL_PHYSICAL_BASE + (ADDR(.ro_after_init) - KERNEL_BASE)) { __ro_after_init_start = .; *(.ro_after_init) } :data
    .data ALIGN(4096) : AT(KERNEL_PHYSICAL_BASE + (ADDR(.data) - KERNEL_BASE)) { __data_start = .; *(.data .data.*) *(.got .got.*) } :data
    .bss ALIGN(4096) : AT(KERNEL_PHYSICAL_BASE + (ADDR(.bss) - KERNEL_BASE)) { *(COMMON) *(.bss .bss.*) } :data
    __kernel_end = ALIGN(4096);
    /DISCARD/ : { *(.eh_frame .eh_frame_hdr) }
}

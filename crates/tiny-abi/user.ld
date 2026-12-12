OUTPUT_FORMAT(elf32-i386)
ENTRY(_start)
PHDRS
{
    text PT_LOAD FLAGS(5);
    data PT_LOAD FLAGS(6);
}
SECTIONS
{
    . = 0xc000;
    .text : { KEEP(*(.text._start)) *(.text .text.*) } :text
    .rodata : { *(.rodata .rodata.*) } :text
    ASSERT(. <= 0x10000, "app text exceeds 16 KiB")

    . = 0x10000;
    .data : { *(.data .data.*) *(.got .got.*) } :data
    .bss : { *(.bss .bss.*) *(COMMON) } :data
    ASSERT(. <= 0x18000, "app data exceeds 32 KiB")
    /DISCARD/ : { *(.eh_frame* .note.* .comment) }
}

OUTPUT_FORMAT(elf64-x86-64)
ENTRY(boot_start)
SECTIONS
{
    . = 0x7c00;
    .boot : { KEEP(*(.boot)) }
    /DISCARD/ : { *(.text .text.*) *(.rodata .rodata.*) *(.data .data.*) *(.bss .bss.*) *(.eh_frame*) }
}

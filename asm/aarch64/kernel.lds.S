#define LOADER_KERN_BASE 0xffff000000000000
#define LOADER_PHYS_BASE 0x40080000

OUTPUT_FORMAT("elf64-littleaarch64")
OUTPUT_ARCH(aarch64)
ENTRY(_start)

SECTIONS
{
	. = LOADER_KERN_BASE + LOADER_PHYS_BASE;

	PROVIDE(start = .);

	.text : AT(LOADER_PHYS_BASE) {
		KEEP(*(.entry))
		*(.text .text.* .stub .gnu.linkonce.t.*)
	}

	.rodata : AT(ADDR(.rodata) - LOADER_KERN_BASE) {
		*(.rodata .rodata.* .gnu.linkonce.r.*)
	}

	. = ALIGN(0x1000);
	PROVIDE(_end_kernel_text = .);

	.data : AT(ADDR(.data) - LOADER_KERN_BASE) {
		*(.data .data.* .sdata .sdata.*)
	}

	. = ALIGN(0x1000);
	PROVIDE(_start_bss = .);
	.bss (NOLOAD) : AT(ADDR(.bss) - LOADER_KERN_BASE) {
		*(.bss .bss.* .sbss .sbss.* COMMON)
	}
	PROVIDE(_end_bss = .);

	/* Boot page tables and initial 4 KB thread stack live outside
	   [_start_bss, _end_bss) so bss_init() never zeroes the active
	   boot stack or boot page tables. */
	. = ALIGN(0x1000);
	.boot_pages (NOLOAD) : AT(ADDR(.boot_pages) - LOADER_KERN_BASE) {
		KEEP(*(.boot_pages))
	}

	. = ALIGN(0x1000);
	PROVIDE(_end = .);

	/DISCARD/ : {
		*(.eh_frame .eh_frame_hdr .note.GNU-stack .note.* .stab .stabstr .comment)
	}
}

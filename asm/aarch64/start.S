/* AArch64 early bootstrap for pintos_rs on QEMU `virt`.
 *
 * Entered at physical address 0x40080000 (LMA) with MMU off.
 * Steps:
 *   1. Drop from EL2 to EL1h if QEMU started us in EL2.
 *   2. Enable FP/SIMD in CPACR_EL1 so compiler-emitted NEON never traps.
 *   3. Build minimal 1 GB-block boot page tables in TTBR0 (identity) and
 *      TTBR1 (high half at 0xffff_0000_0000_0000 + pa).
 *   4. Enable the MMU and branch to the high virtual address `entry_hi`.
 *   5. Zero the boot stack page, set SP inside it (16-byte aligned), and
 *      call Rust `main()`.
 */

#define LOADER_KERN_BASE 0xffff000000000000

.section .entry, "ax"

.globl _start
_start = bootstrap - LOADER_KERN_BASE

.globl bootstrap
.type bootstrap, @function
bootstrap:
	/* Mask all interrupts (DAIF). */
	msr daifset, #0xf

	/* Save DTB physical address passed by QEMU in x0. */
	mov x19, x0

	/* Check CurrentEL (bits [3:2]). If EL2 (2 << 2 = 8), drop to EL1h. */
	mrs x0, CurrentEL
	lsr x0, x0, #2
	cmp x0, #2
	b.ne el1_entry

	/* Configure EL2 -> EL1 transition:
	   HCR_EL2.RW (bit 31) = 1: EL1 executes in AArch64. */
	mov x0, #(1 << 31)
	msr hcr_el2, x0

	/* Allow EL1/EL0 access to physical counter & physical timer. */
	mrs x0, cnthctl_el2
	orr x0, x0, #3
	msr cnthctl_el2, x0
	msr cntvoff_el2, xzr

	/* Set SPSR_EL2 = EL1h (0x5) with DAIF masked (0x3c0) = 0x3c5. */
	mov x0, #0x3c5
	msr spsr_el2, x0

	adr x0, el1_entry
	msr elr_el2, x0
	eret

el1_entry:
	/* Enable FP/SIMD at EL1 and EL0 (CPACR_EL1.FPEN = 0b11 at bits 21:20). */
	mov x0, #(3 << 20)
	msr cpacr_el1, x0
	isb

	/* Zero the 4 boot page-table pages (4 * 4096 = 16384 bytes). */
	adrp x0, boot_l0_ttbr0
	add x0, x0, :lo12:boot_l0_ttbr0
	mov x1, #(4 * 4096 / 16)
1:
	stp xzr, xzr, [x0], #16
	subs x1, x1, #1
	b.ne 1b

	/* Link L0[0] -> L1 for both TTBR0 and TTBR1 (table descriptor: | 0x3). */
	adrp x0, boot_l0_ttbr0
	add x0, x0, :lo12:boot_l0_ttbr0
	adrp x1, boot_l1_ttbr0
	add x1, x1, :lo12:boot_l1_ttbr0
	orr x2, x1, #0x3
	str x2, [x0]

	adrp x0, boot_l0_ttbr1
	add x0, x0, :lo12:boot_l0_ttbr1
	adrp x3, boot_l1_ttbr1
	add x3, x3, :lo12:boot_l1_ttbr1
	orr x2, x3, #0x3
	str x2, [x0]

	/* Populate L1[0] (0x0000_0000..0x3fff_ffff): 1 GB Device-nGnRnE block.
	   AttrIndx=1 (bit 2), AF=1 (bit 10), PXN|UXN (bits 54:53), Block (0x1). */
	ldr x4, =0x0060000000000405
	str x4, [x1, #0]
	str x4, [x3, #0]

	/* Populate L1[1] (0x4000_0000..0x7fff_ffff): 1 GB Normal WB RAM block.
	   PA=0x40000000, AttrIndx=0, SH=Inner(3<<8), AF=1 (1<<10), UXN (1<<54), Block (0x1). */
	ldr x4, =0x0040000040000701
	str x4, [x1, #8]
	str x4, [x3, #8]

	/* Configure MAIR_EL1: Attr0 = 0xFF (Normal WB RWA), Attr1 = 0x00 (Device-nGnRnE). */
	mov x0, #0x00ff
	msr mair_el1, x0

	/* Configure TCR_EL1: 48-bit VA (T0SZ=T1SZ=16), 4KB granule, Inner Shareable WB, IPS=40-bit. */
	ldr x0, =0x00000002b5103510
	msr tcr_el1, x0

	/* Load TTBR0_EL1 and TTBR1_EL1 with physical addresses of L0 tables. */
	adrp x0, boot_l0_ttbr0
	add x0, x0, :lo12:boot_l0_ttbr0
	msr ttbr0_el1, x0

	adrp x0, boot_l0_ttbr1
	add x0, x0, :lo12:boot_l0_ttbr1
	msr ttbr1_el1, x0

	dsb ishst
	tlbi vmalle1
	dsb ish
	isb

	/* Enable MMU (M=bit 0), D-cache (C=bit 2), I-cache (I=bit 12); clear A (bit 1) & WXN (bit 19). */
	mrs x0, sctlr_el1
	bic x0, x0, #(1 << 1)
	bic x0, x0, #(1 << 19)
	orr x0, x0, #(1 << 0)
	orr x0, x0, #(1 << 2)
	orr x0, x0, #(1 << 12)
	msr sctlr_el1, x0
	isb

	/* Jump to high virtual address (TTBR1 space). */
	ldr x0, =entry_hi
	br x0

.section .text
.globl entry_hi
.type entry_hi, @function
entry_hi:
	/* Zero the 4 KB boot stack page (which becomes INITIAL_THREAD's page). */
	ldr x0, =_boot_stack_bottom
	mov x1, #(4096 / 16)
2:
	stp xzr, xzr, [x0], #16
	subs x1, x1, #1
	b.ne 2b

	/* Set SP to _boot_stack_top - 16 (16-byte aligned and strictly inside
	   the boot stack page so pg_round_down(sp) == _boot_stack_bottom). */
	ldr x0, =_boot_stack_top
	sub x0, x0, #16
	mov sp, x0

	/* Terminate backtrace frame-pointer chain. */
	mov x29, xzr

	/* Enter Rust kernel main(). */
	bl main

3:
	wfi
	b 3b

.section .boot_pages, "aw", @nobits
.balign 4096
.globl boot_l0_ttbr0
boot_l0_ttbr0:
	.space 4096
.globl boot_l1_ttbr0
boot_l1_ttbr0:
	.space 4096
.globl boot_l0_ttbr1
boot_l0_ttbr1:
	.space 4096
.globl boot_l1_ttbr1
boot_l1_ttbr1:
	.space 4096

.balign 4096
.globl _boot_stack_bottom
_boot_stack_bottom:
	.space 4096
.globl _boot_stack_top
_boot_stack_top:

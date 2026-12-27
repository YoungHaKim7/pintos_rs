/* AArch64 exception vector table and thread context-switch routines.
 *
 * IntrFrame layout (304 bytes, 16-byte aligned):
 *   0..248:  x0..x30 (31 * 8 bytes)
 *   248:     sp      (saved SP_EL0 for EL0, or kernel SP before trap for EL1)
 *   256:     elr     (ELR_EL1)
 *   264:     spsr    (SPSR_EL1)
 *   272:     esr     (ESR_EL1)
 *   280:     far     (FAR_EL1)
 *   288:     vec_no  (vector slot index / IRQ INTID filled by handler)
 *   296:     _pad    (padding to 304 bytes)
 */

#define FRAME_SIZE 304

.macro SAVE_FRAME vec_id, from_el0
	sub sp, sp, #FRAME_SIZE
	stp x0,  x1,  [sp, #0]
	stp x2,  x3,  [sp, #16]
	stp x4,  x5,  [sp, #32]
	stp x6,  x7,  [sp, #48]
	stp x8,  x9,  [sp, #64]
	stp x10, x11, [sp, #80]
	stp x12, x13, [sp, #96]
	stp x14, x15, [sp, #112]
	stp x16, x17, [sp, #128]
	stp x18, x19, [sp, #144]
	stp x20, x21, [sp, #160]
	stp x22, x23, [sp, #176]
	stp x24, x25, [sp, #192]
	stp x26, x27, [sp, #208]
	stp x28, x29, [sp, #224]
	str x30,      [sp, #240]

	.if \from_el0
		mrs x0, sp_el0
	.else
		add x0, sp, #FRAME_SIZE
	.endif
	mrs x1, elr_el1
	mrs x2, spsr_el1
	mrs x3, esr_el1
	mrs x4, far_el1
	mov x5, #\vec_id

	stp x0, x1, [sp, #248]
	stp x2, x3, [sp, #264]
	stp x4, x5, [sp, #280]
.endm

.macro RESTORE_FRAME from_el0
	/* Ensure interrupts are masked while restoring ELR_EL1 / SPSR_EL1. */
	msr daifset, #0xf

	ldp x0, x1, [sp, #248]
	ldr x2,     [sp, #264]
	.if \from_el0
		msr sp_el0, x0
	.endif
	msr elr_el1, x1
	msr spsr_el1, x2

	ldp x0,  x1,  [sp, #0]
	ldp x2,  x3,  [sp, #16]
	ldp x4,  x5,  [sp, #32]
	ldp x6,  x7,  [sp, #48]
	ldp x8,  x9,  [sp, #64]
	ldp x10, x11, [sp, #80]
	ldp x12, x13, [sp, #96]
	ldp x14, x15, [sp, #112]
	ldp x16, x17, [sp, #128]
	ldp x18, x19, [sp, #144]
	ldp x20, x21, [sp, #160]
	ldp x22, x23, [sp, #176]
	ldp x24, x25, [sp, #192]
	ldp x26, x27, [sp, #208]
	ldp x28, x29, [sp, #224]
	ldr x30,      [sp, #240]
	add sp, sp, #FRAME_SIZE
	eret
.endm

.section .text
.balign 0x800
.globl exception_vector_table
exception_vector_table:
	/* Current EL with SP_EL0 (unused; kernel uses SP_EL1) */
	.balign 0x80
	b vec_el1t_sync
	.balign 0x80
	b vec_el1t_irq
	.balign 0x80
	b vec_el1t_fiq
	.balign 0x80
	b vec_el1t_serr

	/* Current EL with SP_ELx (kernel mode EL1h) */
	.balign 0x80
	b vec_el1h_sync
	.balign 0x80
	b vec_el1h_irq
	.balign 0x80
	b vec_el1h_fiq
	.balign 0x80
	b vec_el1h_serr

	/* Lower EL using AArch64 (user mode EL0t) */
	.balign 0x80
	b vec_el0_sync
	.balign 0x80
	b vec_el0_irq
	.balign 0x80
	b vec_el0_fiq
	.balign 0x80
	b vec_el0_serr

	/* Lower EL using AArch32 (unused) */
	.balign 0x80
	b vec_el0_32_sync
	.balign 0x80
	b vec_el0_32_irq
	.balign 0x80
	b vec_el0_32_fiq
	.balign 0x80
	b vec_el0_32_serr

vec_el1t_sync:
	SAVE_FRAME 0, 0
	mov x0, sp
	bl aarch64_sync_handler
	RESTORE_FRAME 0

vec_el1t_irq:
	SAVE_FRAME 1, 0
	mov x0, sp
	bl aarch64_irq_handler
	RESTORE_FRAME 0

vec_el1t_fiq:
	SAVE_FRAME 2, 0
	mov x0, sp
	bl aarch64_sync_handler
	RESTORE_FRAME 0

vec_el1t_serr:
	SAVE_FRAME 3, 0
	mov x0, sp
	bl aarch64_sync_handler
	RESTORE_FRAME 0

vec_el1h_sync:
	SAVE_FRAME 4, 0
	mov x0, sp
	bl aarch64_sync_handler
	RESTORE_FRAME 0

vec_el1h_irq:
	SAVE_FRAME 5, 0
	mov x0, sp
	bl aarch64_irq_handler
	RESTORE_FRAME 0

vec_el1h_fiq:
	SAVE_FRAME 6, 0
	mov x0, sp
	bl aarch64_sync_handler
	RESTORE_FRAME 0

vec_el1h_serr:
	SAVE_FRAME 7, 0
	mov x0, sp
	bl aarch64_sync_handler
	RESTORE_FRAME 0

vec_el0_sync:
	SAVE_FRAME 8, 1
	mov x0, sp
	bl aarch64_sync_handler
	RESTORE_FRAME 1

vec_el0_irq:
	SAVE_FRAME 9, 1
	mov x0, sp
	bl aarch64_irq_handler
	RESTORE_FRAME 1

vec_el0_fiq:
	SAVE_FRAME 10, 1
	mov x0, sp
	bl aarch64_sync_handler
	RESTORE_FRAME 1

vec_el0_serr:
	SAVE_FRAME 11, 1
	mov x0, sp
	bl aarch64_sync_handler
	RESTORE_FRAME 1

vec_el0_32_sync:
	SAVE_FRAME 12, 1
	mov x0, sp
	bl aarch64_sync_handler
	RESTORE_FRAME 1

vec_el0_32_irq:
	SAVE_FRAME 13, 1
	mov x0, sp
	bl aarch64_irq_handler
	RESTORE_FRAME 1

vec_el0_32_fiq:
	SAVE_FRAME 14, 1
	mov x0, sp
	bl aarch64_sync_handler
	RESTORE_FRAME 1

vec_el0_32_serr:
	SAVE_FRAME 15, 1
	mov x0, sp
	bl aarch64_sync_handler
	RESTORE_FRAME 1

/* ---------------------------------------------------------------------
 * Context-switch assembly: __do_iret_asm(tf) and __thread_launch_asm(tf_cur, tf_next).
 * --------------------------------------------------------------------- */

.globl __do_iret_asm
.type __do_iret_asm, @function
__do_iret_asm:
	/* Mask interrupts while programming ELR_EL1, SPSR_EL1, SP, and GPRs. */
	msr daifset, #0xf

	ldr x1, [x0, #256]      /* elr */
	ldr x2, [x0, #264]      /* spsr */
	msr elr_el1, x1
	msr spsr_el1, x2

	ldr x1, [x0, #248]      /* saved sp */
	tst x2, #0xf            /* M[3:0] == 0 means EL0t (user mode) */
	b.ne .Ldo_iret_el1

	/* Returning to EL0t: set SP_EL0 to user stack, reset SP_EL1 to top
	   of current thread's 4 KB kernel stack page. */
	msr sp_el0, x1
	mov x2, sp
	and x2, x2, #~0xfff
	add x2, x2, #0x1000
	mov sp, x2
	b .Ldo_iret_regs

.Ldo_iret_el1:
	/* Returning to EL1h: switch SP_EL1 to target kernel stack. */
	mov sp, x1

.Ldo_iret_regs:
	ldp x2,  x3,  [x0, #16]
	ldp x4,  x5,  [x0, #32]
	ldp x6,  x7,  [x0, #48]
	ldp x8,  x9,  [x0, #64]
	ldp x10, x11, [x0, #80]
	ldp x12, x13, [x0, #96]
	ldp x14, x15, [x0, #112]
	ldp x16, x17, [x0, #128]
	ldp x18, x19, [x0, #144]
	ldp x20, x21, [x0, #160]
	ldp x22, x23, [x0, #176]
	ldp x24, x25, [x0, #192]
	ldp x26, x27, [x0, #208]
	ldp x28, x29, [x0, #224]
	ldr x30,      [x0, #240]
	ldp x0,  x1,  [x0, #0]
	eret

.globl __thread_launch_asm
.type __thread_launch_asm, @function
__thread_launch_asm:
	/* x0 = tf_cur, x1 = tf_next */
	stp x0,  x1,  [x0, #0]
	stp x2,  x3,  [x0, #16]
	stp x4,  x5,  [x0, #32]
	stp x6,  x7,  [x0, #48]
	stp x8,  x9,  [x0, #64]
	stp x10, x11, [x0, #80]
	stp x12, x13, [x0, #96]
	stp x14, x15, [x0, #112]
	stp x16, x17, [x0, #128]
	stp x18, x19, [x0, #144]
	stp x20, x21, [x0, #160]
	stp x22, x23, [x0, #176]
	stp x24, x25, [x0, #192]
	stp x26, x27, [x0, #208]
	stp x28, x29, [x0, #224]
	str x30,      [x0, #240]

	/* Save current kernel SP, resume PC (.Lout_eret), and SPSR (DAIF | EL1h). */
	mov x2, sp
	adr x3, .Lout_eret
	mrs x4, daif
	mov x5, #0x5
	orr x4, x4, x5          /* M = EL1h */
	str x2, [x0, #248]      /* sp */
	str x3, [x0, #256]      /* elr */
	str x4, [x0, #264]      /* spsr */

	/* Launch next thread: x0 = tf_next. */
	mov x0, x1
	b __do_iret_asm

.Lout_eret:
	ret

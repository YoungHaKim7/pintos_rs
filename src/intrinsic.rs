//! Hardware intrinsics for both `x86_64` and `aarch64`.
//!
//! On `x86_64`, provides I/O ports, CR2/CR3, GDT/IDT/TSS/MSR instructions,
//! and raw register reads (port of `include/threads/io.h` & `intrinsic.h`).
//! On `aarch64`, provides system register access, DAIF interrupt masking,
//! TLB/barrier operations, generic timer registers, MMIO helpers, and PSCI.

#![allow(dead_code)]

use core::arch::asm;

/// Physical-address width type.
pub type PAddr = u64;

/* ========================================================================= */
/*                                  x86_64                                   */
/* ========================================================================= */

#[cfg(target_arch = "x86_64")]
mod arch {
    use core::arch::asm;

    /* ------------------------------ I/O ports ---------------------------- */

    #[inline]
    pub unsafe fn inb(port: u16) -> u8 {
        let data: u8;
        unsafe { asm!("in al, dx", lateout("al") data, in("dx") port, options(nomem, nostack)) };
        data
    }

    #[inline]
    pub unsafe fn insb(port: u16, addr: *mut u8, cnt: usize) {
        unsafe {
            asm!(
                "cld; rep insb",
                inlateout("rdi") addr => _,
                inlateout("rcx") cnt => _,
                in("dx") port,
                options(nostack)
            );
        }
    }

    #[inline]
    pub unsafe fn inw(port: u16) -> u16 {
        let data: u16;
        unsafe { asm!("in ax, dx", lateout("ax") data, in("dx") port, options(nomem, nostack)) };
        data
    }

    #[inline]
    pub unsafe fn insw(port: u16, addr: *mut u16, cnt: usize) {
        unsafe {
            asm!(
                "cld; rep insw",
                inlateout("rdi") addr => _,
                inlateout("rcx") cnt => _,
                in("dx") port,
                options(nostack)
            );
        }
    }

    #[inline]
    pub unsafe fn inl(port: u16) -> u32 {
        let data: u32;
        unsafe { asm!("in eax, dx", lateout("eax") data, in("dx") port, options(nomem, nostack)) };
        data
    }

    #[inline]
    pub unsafe fn outb(port: u16, data: u8) {
        unsafe { asm!("out dx, al", in("al") data, in("dx") port, options(nomem, nostack)) };
    }

    #[inline]
    pub unsafe fn outsb(port: u16, addr: *const u8, cnt: usize) {
        unsafe {
            asm!(
                "cld; rep outsb",
                inlateout("rsi") addr => _,
                inlateout("rcx") cnt => _,
                in("dx") port,
                options(nostack)
            );
        }
    }

    #[inline]
    pub unsafe fn outw(port: u16, data: u16) {
        unsafe { asm!("out dx, ax", in("ax") data, in("dx") port, options(nomem, nostack)) };
    }

    #[inline]
    pub unsafe fn outsw(port: u16, addr: *const u16, cnt: usize) {
        unsafe {
            asm!(
                "cld; rep outsw",
                inlateout("rsi") addr => _,
                inlateout("rcx") cnt => _,
                in("dx") port,
                options(nostack)
            );
        }
    }

    #[inline]
    pub unsafe fn outl(port: u16, data: u32) {
        unsafe { asm!("out dx, eax", in("eax") data, in("dx") port, options(nomem, nostack)) };
    }

    /* ------------------------- Interrupt control ------------------------- */

    #[inline]
    pub unsafe fn cli() {
        unsafe { asm!("cli", options(nomem, nostack, preserves_flags)) };
    }

    #[inline]
    pub unsafe fn sti() {
        unsafe { asm!("sti", options(nomem, nostack, preserves_flags)) };
    }

    #[inline]
    pub unsafe fn hlt() {
        unsafe { asm!("hlt", options(nomem, nostack, preserves_flags)) };
    }

    /* ------------------------- Control registers ------------------------- */

    #[inline]
    pub unsafe fn lcr3(val: u64) {
        unsafe { asm!("mov cr3, {0}", in(reg) val, options(nomem, nostack, preserves_flags)) };
    }

    #[inline]
    pub unsafe fn rcr3() -> u64 {
        let val: u64;
        unsafe { asm!("mov {0}, cr3", out(reg) val, options(nomem, nostack, preserves_flags)) };
        val
    }

    #[inline]
    pub unsafe fn rcr2() -> u64 {
        let val: u64;
        unsafe { asm!("mov {0}, cr2", out(reg) val, options(nomem, nostack, preserves_flags)) };
        val
    }

    #[inline]
    pub unsafe fn invlpg(addr: u64) {
        unsafe { asm!("invlpg [{0}]", in(reg) addr, options(nostack, preserves_flags)) };
    }

    /* --------------------------- System registers ------------------------ */

    #[repr(C, packed)]
    pub struct DescPtr {
        pub size: u16,
        pub address: u64,
    }

    #[inline]
    pub unsafe fn lgdt(dtr: *const DescPtr) {
        unsafe { asm!("lgdt [{0}]", in(reg) dtr, options(nostack)) };
    }

    #[inline]
    pub unsafe fn lidt(dtr: *const DescPtr) {
        unsafe { asm!("lidt [{0}]", in(reg) dtr, options(nostack)) };
    }

    #[inline]
    pub unsafe fn lldt(sel: u16) {
        unsafe { asm!("lldt {0:x}", in(reg) sel, options(nomem, nostack)) };
    }

    #[inline]
    pub unsafe fn ltr(sel: u16) {
        unsafe { asm!("ltr {0:x}", in(reg) sel, options(nomem, nostack)) };
    }

    #[inline]
    pub unsafe fn read_eflags() -> u64 {
        let rflags: u64;
        unsafe { asm!("pushfq; pop {0}", out(reg) rflags, options(preserves_flags)) };
        rflags
    }

    #[inline]
    pub unsafe fn write_msr(ecx: u32, val: u64) {
        let eax = val as u32;
        let edx = (val >> 32) as u32;
        unsafe {
            asm!(
                "wrmsr",
                in("ecx") ecx,
                in("edx") edx,
                in("eax") eax,
                options(nomem, nostack, preserves_flags)
            )
        };
    }

    /* --------------------------- Raw register reads ---------------------- */

    #[inline]
    pub unsafe fn rrax() -> u64 {
        let val: u64;
        unsafe { asm!("mov {0}, rax", out(reg) val, options(nomem, nostack, preserves_flags)) };
        val
    }

    #[inline]
    pub unsafe fn rrdi() -> u64 {
        let val: u64;
        unsafe { asm!("mov {0}, rdi", out(reg) val, options(nomem, nostack, preserves_flags)) };
        val
    }

    #[inline]
    pub unsafe fn rrsi() -> u64 {
        let val: u64;
        unsafe { asm!("mov {0}, rsi", out(reg) val, options(nomem, nostack, preserves_flags)) };
        val
    }

    #[inline]
    pub unsafe fn rrdx() -> u64 {
        let val: u64;
        unsafe { asm!("mov {0}, rdx", out(reg) val, options(nomem, nostack, preserves_flags)) };
        val
    }

    #[inline]
    pub unsafe fn rrcx() -> u64 {
        let val: u64;
        unsafe { asm!("mov {0}, rcx", out(reg) val, options(nomem, nostack, preserves_flags)) };
        val
    }

    #[inline]
    pub unsafe fn rr8() -> u64 {
        let val: u64;
        unsafe { asm!("mov {0}, r8", out(reg) val, options(nomem, nostack, preserves_flags)) };
        val
    }

    #[inline]
    pub unsafe fn rr9() -> u64 {
        let val: u64;
        unsafe { asm!("mov {0}, r9", out(reg) val, options(nomem, nostack, preserves_flags)) };
        val
    }

    #[inline]
    pub unsafe fn rr10() -> u64 {
        let val: u64;
        unsafe { asm!("mov {0}, r10", out(reg) val, options(nomem, nostack, preserves_flags)) };
        val
    }

    #[inline]
    pub unsafe fn rrsp() -> u64 {
        let val: u64;
        unsafe { asm!("mov {0}, rsp", out(reg) val, options(nomem, nostack, preserves_flags)) };
        val
    }

    #[inline]
    pub unsafe fn current_sp() -> u64 {
        unsafe { rrsp() }
    }
}

/* ========================================================================= */
/*                                 aarch64                                   */
/* ========================================================================= */

#[cfg(target_arch = "aarch64")]
mod arch {
    use core::arch::asm;

    /* ------------------------- Interrupt control ------------------------- */

    /// Mask IRQ (DAIF.I = 1).
    #[inline]
    pub unsafe fn cli() {
        unsafe { asm!("msr daifset, #2", options(nomem, nostack, preserves_flags)) };
    }

    /// Unmask IRQ (DAIF.I = 0).
    #[inline]
    pub unsafe fn sti() {
        unsafe { asm!("msr daifclr, #2", options(nomem, nostack, preserves_flags)) };
    }

    /// Wait for interrupt.
    #[inline]
    pub unsafe fn hlt() {
        unsafe { asm!("wfi", options(nomem, nostack, preserves_flags)) };
    }

    /// Read DAIF register.
    #[inline]
    pub unsafe fn read_daif() -> u64 {
        let val: u64;
        unsafe { asm!("mrs {0}, daif", out(reg) val, options(nomem, nostack, preserves_flags)) };
        val
    }

    /* ------------------------- Stack & Frame ptrs ------------------------ */

    #[inline]
    pub unsafe fn current_sp() -> u64 {
        let val: u64;
        unsafe { asm!("mov {0}, sp", out(reg) val, options(nomem, nostack, preserves_flags)) };
        val
    }

    #[inline]
    pub unsafe fn current_fp() -> u64 {
        let val: u64;
        unsafe { asm!("mov {0}, x29", out(reg) val, options(nomem, nostack, preserves_flags)) };
        val
    }

    /* ------------------------- MMU & Barriers ---------------------------- */

    #[inline]
    pub unsafe fn read_ttbr0() -> u64 {
        let val: u64;
        unsafe {
            asm!("mrs {0}, ttbr0_el1", out(reg) val, options(nomem, nostack, preserves_flags))
        };
        val
    }

    #[inline]
    pub unsafe fn write_ttbr0(val: u64) {
        unsafe {
            asm!(
                "msr ttbr0_el1, {0}",
                "isb",
                in(reg) val,
                options(nomem, nostack, preserves_flags)
            );
        }
    }

    #[inline]
    pub unsafe fn read_ttbr1() -> u64 {
        let val: u64;
        unsafe {
            asm!("mrs {0}, ttbr1_el1", out(reg) val, options(nomem, nostack, preserves_flags))
        };
        val
    }

    #[inline]
    pub unsafe fn write_ttbr1(val: u64) {
        unsafe {
            asm!(
                "msr ttbr1_el1, {0}",
                "isb",
                in(reg) val,
                options(nomem, nostack, preserves_flags)
            );
        }
    }

    #[inline]
    pub unsafe fn tlbi_vmalle1() {
        unsafe {
            asm!(
                "dsb ishst",
                "tlbi vmalle1",
                "dsb ish",
                "isb",
                options(nomem, nostack, preserves_flags)
            );
        }
    }

    #[inline]
    pub unsafe fn tlbi_vae1(va: u64) {
        let page = (va >> 12) & 0x0000_0fff_ffff_ffff;
        unsafe {
            asm!(
                "dsb ishst",
                "tlbi vaae1is, {0}",
                "dsb ish",
                "isb",
                in(reg) page,
                options(nomem, nostack, preserves_flags)
            );
        }
    }

    #[inline]
    pub unsafe fn dsb_sy() {
        unsafe { asm!("dsb sy", options(nostack, preserves_flags)) };
    }

    #[inline]
    pub unsafe fn dmb_sy() {
        unsafe { asm!("dmb sy", options(nostack, preserves_flags)) };
    }

    #[inline]
    pub unsafe fn isb() {
        unsafe { asm!("isb", options(nomem, nostack, preserves_flags)) };
    }

    /* ------------------------- Vector Table ------------------------------ */

    #[inline]
    pub unsafe fn write_vbar_el1(addr: u64) {
        unsafe {
            asm!(
                "msr vbar_el1, {0}",
                "isb",
                in(reg) addr,
                options(nomem, nostack, preserves_flags)
            );
        }
    }

    /* ------------------------- Generic Timer ----------------------------- */

    #[inline]
    pub unsafe fn read_cntfrq() -> u64 {
        let val: u64;
        unsafe {
            asm!("mrs {0}, cntfrq_el0", out(reg) val, options(nomem, nostack, preserves_flags))
        };
        val
    }

    #[inline]
    pub unsafe fn read_cntpct() -> u64 {
        let val: u64;
        unsafe {
            asm!("mrs {0}, cntpct_el0", out(reg) val, options(nomem, nostack, preserves_flags))
        };
        val
    }

    #[inline]
    pub unsafe fn write_cntp_tval(val: u64) {
        unsafe {
            asm!("msr cntp_tval_el0, {0}", in(reg) val, options(nomem, nostack, preserves_flags))
        };
    }

    #[inline]
    pub unsafe fn write_cntp_ctl(val: u64) {
        unsafe {
            asm!(
                "msr cntp_ctl_el0, {0}",
                "isb",
                in(reg) val,
                options(nomem, nostack, preserves_flags)
            );
        }
    }

    /* ------------------------- PSCI Power Off ---------------------------- */

    /// Power off QEMU `virt` via PSCI SYSTEM_OFF (0x8400_0008).
    #[inline]
    pub unsafe fn psci_system_off() -> ! {
        unsafe {
            asm!(
                "hvc #0",
                in("x0") 0x8400_0008u64,
                options(noreturn)
            );
        }
    }

    /* ------------------------- MMIO Helpers ------------------------------ */

    #[inline]
    pub unsafe fn mmio_read8(addr: u64) -> u8 {
        unsafe { core::ptr::read_volatile(addr as *const u8) }
    }

    #[inline]
    pub unsafe fn mmio_write8(addr: u64, val: u8) {
        unsafe { core::ptr::write_volatile(addr as *mut u8, val) }
    }

    #[inline]
    pub unsafe fn mmio_read16(addr: u64) -> u16 {
        unsafe { core::ptr::read_volatile(addr as *const u16) }
    }

    #[inline]
    pub unsafe fn mmio_write16(addr: u64, val: u16) {
        unsafe { core::ptr::write_volatile(addr as *mut u16, val) }
    }

    #[inline]
    pub unsafe fn mmio_read32(addr: u64) -> u32 {
        unsafe { core::ptr::read_volatile(addr as *const u32) }
    }

    #[inline]
    pub unsafe fn mmio_write32(addr: u64, val: u32) {
        unsafe { core::ptr::write_volatile(addr as *mut u32, val) }
    }

    #[inline]
    pub unsafe fn mmio_read64(addr: u64) -> u64 {
        unsafe { core::ptr::read_volatile(addr as *const u64) }
    }

    #[inline]
    pub unsafe fn mmio_write64(addr: u64, val: u64) {
        unsafe { core::ptr::write_volatile(addr as *mut u64, val) }
    }
}

pub use arch::*;

#[allow(unused_imports)]
use asm as _;

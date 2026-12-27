//! Global Descriptor Table (`x86_64`) and no-op stub (`aarch64`).

#[cfg(target_arch = "x86_64")]
mod arch {
    use core::arch::asm;

    use crate::intrinsic::{DescPtr, lgdt, lldt};
    use crate::threads::loader::{SEL_CNT, SEL_KCSEG, SEL_KDSEG, SEL_TSS, SEL_UCSEG, SEL_UDSEG};
    use crate::userprog::tss::{TaskState, tss_get};

    const fn seg64(type_: u32, base: u64, lim: u64, dpl: u32) -> u64 {
        ((lim >> 12) & 0xffff) as u64
            | ((base & 0xffff) << 16)
            | (((base >> 16) & 0xff) << 32)
            | (((type_ as u64) & 0xf) << 40)
            | (1u64 << 44)
            | (((dpl as u64) & 0x3) << 45)
            | (1u64 << 47)
            | (((lim >> 28) & 0xf) << 48)
            | (1u64 << 53)
            | (1u64 << 55)
            | (((base >> 24) & 0xff) << 56)
    }

    static mut GDT: [u64; SEL_CNT as usize] = [
        0,
        seg64(0xa, 0x0, 0xffffffff, 0),
        seg64(0x2, 0x0, 0xffffffff, 0),
        seg64(0x2, 0x0, 0xffffffff, 3),
        seg64(0xa, 0x0, 0xffffffff, 3),
        0,
        0,
        0,
    ];

    static mut GDT_DS: DescPtr = DescPtr {
        size: (core::mem::size_of::<[u64; 8]>() - 1) as u16,
        address: 0,
    };

    pub unsafe fn gdt_init() {
        unsafe {
            let tss = tss_get();
            let tss_addr = tss as u64;
            let size = core::mem::size_of::<TaskState>() as u64;

            let low: u64 = (size & 0xffff)
                | ((tss_addr & 0xffff) << 16)
                | (((tss_addr >> 16) & 0xff) << 32)
                | (0x9u64 << 40)
                | (0u64 << 44)
                | (0u64 << 45)
                | (1u64 << 47)
                | (((size >> 16) & 0xf) << 48);
            let high: u64 = (tss_addr >> 32) & 0xffffffff;

            GDT[(SEL_TSS >> 3) as usize] = low;
            GDT[((SEL_TSS >> 3) as usize) + 1] = high;

            GDT_DS.address = GDT.as_ptr() as u64;
            lgdt(&GDT_DS);

            asm!("mov gs, ax", in("ax") SEL_UDSEG, options(nomem, nostack, preserves_flags));
            asm!("mov fs, ax", in("ax") 0u16, options(nomem, nostack, preserves_flags));
            asm!("mov es, ax", in("ax") SEL_KDSEG, options(nomem, nostack, preserves_flags));
            asm!("mov ds, ax", in("ax") SEL_KDSEG, options(nomem, nostack, preserves_flags));
            asm!("mov ss, ax", in("ax") SEL_KDSEG, options(nomem, nostack, preserves_flags));

            asm!(
                "xor eax, eax",
                "mov ax, {0:x}",
                "push rax",
                "lea rax, [rip + 2f]",
                "push rax",
                "retfq",
                "2:",
                in(reg) SEL_KCSEG,
                out("rax") _,
            );

            lldt(0);
        }
    }
}

#[cfg(target_arch = "aarch64")]
mod arch {
    /// AArch64 does not use segmentation or a GDT.
    pub unsafe fn gdt_init() {}
}

pub use arch::*;

//! Boot-protocol and platform address constants for `x86_64` and `aarch64`.

#![allow(dead_code)]

/* ========================================================================= */
/*                                  x86_64                                   */
/* ========================================================================= */

#[cfg(target_arch = "x86_64")]
mod arch {
    /* Constants fixed by the PC BIOS. */
    pub const LOADER_BASE: u64 = 0x7c00; /* Physical address of loader's base. */
    pub const LOADER_END: u64 = 0x7e00; /* Physical address of end of loader. */

    /* Virtual address of kernel base: 0x8004000000 = 512GB + 64MB,
    i.e. pml4[1], pdpt[0], pde[32] — exactly the region start.S's boot
    page tables map. */
    pub const LOADER_KERN_BASE: u64 = 0x80_0400_0000;

    /* Physical address where the loader loads the kernel. */
    pub const LOADER_PHYS_BASE: u64 = 0x200000;

    /* Multiboot info block written by the loader at boot. */
    pub const MULTIBOOT_INFO: u64 = 0x7000;
    pub const MULTIBOOT_FLAG: u64 = MULTIBOOT_INFO;
    pub const MULTIBOOT_MMAP_LEN: u64 = MULTIBOOT_INFO + 44;
    pub const MULTIBOOT_MMAP_ADDR: u64 = MULTIBOOT_INFO + 48;

    pub const E820_MAP: u64 = MULTIBOOT_INFO + 52;
    pub const E820_MAP4: u64 = MULTIBOOT_INFO + 56;

    /* Important loader physical addresses. */
    pub const LOADER_SIG_LEN: u64 = 2;
    pub const LOADER_ARGS_LEN: u64 = 128;
    pub const LOADER_ARG_CNT_LEN: u64 = 4;
    pub const LOADER_SIG: u64 = LOADER_END - LOADER_SIG_LEN; /* 0xaa55 BIOS signature. */
    pub const LOADER_ARGS: u64 = LOADER_SIG - LOADER_ARGS_LEN;
    pub const LOADER_ARG_CNT: u64 = LOADER_ARGS - LOADER_ARG_CNT_LEN;

    /* GDT selectors defined by the loader. */
    pub const SEL_NULL: u16 = 0x00; /* Null selector. */
    pub const SEL_KCSEG: u16 = 0x08; /* Kernel code selector. */
    pub const SEL_KDSEG: u16 = 0x10; /* Kernel data selector. */
    pub const SEL_UDSEG: u16 = 0x1b; /* User data selector. */
    pub const SEL_UCSEG: u16 = 0x23; /* User code selector. */
    pub const SEL_TSS: u16 = 0x28; /* Task-state segment. */
    pub const SEL_CNT: u64 = 8; /* Number of segments. */
}

/* ========================================================================= */
/*                                 aarch64                                   */
/* ========================================================================= */

#[cfg(target_arch = "aarch64")]
mod arch {
    /* Kernel virtual base (TTBR1_EL1 48-bit upper half). */
    pub const LOADER_KERN_BASE: u64 = 0xffff_0000_0000_0000;

    /* QEMU `virt` machine physical memory layout. */
    pub const RAM_PHYS_BASE: u64 = 0x4000_0000;
    pub const RAM_PHYS_SIZE: u64 = 128 * 1024 * 1024; /* 128 MB (-m 128M) */
    pub const LOADER_PHYS_BASE: u64 = 0x4008_0000;

    /* 512-byte boot-args block loaded by pintos.py at 0x4007_f000 via
    `-device loader,file=args.bin,addr=0x4007f000` using the exact same
    layout as the x86_64 boot sector (argc at +0x17a, args at +0x17e,
    0xaa55 signature at +0x1fe). */
    pub const BOOT_ARGS_PHYS: u64 = 0x4007_f000;
    pub const LOADER_SIG_LEN: u64 = 2;
    pub const LOADER_ARGS_LEN: u64 = 128;
    pub const LOADER_ARG_CNT_LEN: u64 = 4;
    pub const LOADER_SIG: u64 = BOOT_ARGS_PHYS + 0x1fe;
    pub const LOADER_ARGS: u64 = BOOT_ARGS_PHYS + 0x17e;
    pub const LOADER_ARG_CNT: u64 = BOOT_ARGS_PHYS + 0x17a;

    /* QEMU `virt` MMIO physical base addresses (mapped at KERN_BASE + pa). */
    pub const GICD_PHYS: u64 = 0x0800_0000; /* GICv2 Distributor */
    pub const GICC_PHYS: u64 = 0x0801_0000; /* GICv2 CPU Interface */
    pub const PL011_PHYS: u64 = 0x0900_0000; /* PL011 UART0 */
    pub const VIRTIO_MMIO_BASE: u64 = 0x0a00_0000; /* 32 slots, stride 0x200 */
    pub const VIRTIO_MMIO_STRIDE: u64 = 0x200;
    pub const VIRTIO_MMIO_COUNT: usize = 32;

    /* GICv2 interrupt IDs on QEMU `virt`. */
    pub const IRQ_TIMER: u32 = 30; /* EL1 Physical Timer (PPI 14) */
    pub const IRQ_UART0: u32 = 33; /* PL011 UART0 (SPI 1) */
    pub const IRQ_VIRTIO_BASE: u32 = 48; /* VirtIO-MMIO slot 0..31 (SPI 16..47) */
}

pub use arch::*;

/// Kernel virtual address of the command-line argument count.
#[inline]
pub fn ptov_arg_cnt() -> u64 {
    crate::threads::vaddr::ptov(LOADER_ARG_CNT)
}

/// Kernel virtual address of the command-line argument strings.
#[inline]
pub fn ptov_args() -> u64 {
    crate::threads::vaddr::ptov(LOADER_ARGS)
}

/// Kernel virtual address of the 0xaa55 boot-args signature.
#[inline]
pub fn ptov_boot_sig() -> u64 {
    crate::threads::vaddr::ptov(LOADER_SIG)
}

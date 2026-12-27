//! Hardware page-table entry definitions for `x86_64` and `aarch64` (4 KB granule).

#![allow(dead_code)]

/* Both x86-64 (4-level PML4) and AArch64 (4-level 48-bit 4 KB granule)
use identical 9-bit page-table level indices at shifts 39, 30, 21, 12. */
pub const PML4SHIFT: u64 = 39;
pub const PDPESHIFT: u64 = 30;
pub const PDXSHIFT: u64 = 21;
pub const PTXSHIFT: u64 = 12;

#[inline]
pub fn pml4(la: u64) -> u64 {
    (la >> PML4SHIFT) & 0x1FF
}
#[inline]
pub fn pdpe(la: u64) -> u64 {
    (la >> PDPESHIFT) & 0x1FF
}
#[inline]
pub fn pdx(la: u64) -> u64 {
    (la >> PDXSHIFT) & 0x1FF
}
#[inline]
pub fn ptx(la: u64) -> u64 {
    (la >> PTXSHIFT) & 0x1FF
}

#[cfg(target_arch = "x86_64")]
mod arch {
    /* Flag bits. A PDE/PTE of 0 means "not present". */
    pub const PTE_FLAGS: u64 = 0x0000_0000_0000_0fff;
    pub const PTE_ADDR_MASK: u64 = 0xffff_ffff_ffff_f000;
    pub const PTE_AVL: u64 = 0x0000_0e00;
    pub const PTE_P: u64 = 0x1;
    pub const PTE_W: u64 = 0x2;
    pub const PTE_U: u64 = 0x4;
    pub const PTE_A: u64 = 0x20;
    pub const PTE_D: u64 = 0x40;

    /// Physical address part of a PTE.
    #[inline]
    pub fn pte_addr(pte: u64) -> u64 {
        pte & !0xFFF
    }
}

#[cfg(target_arch = "aarch64")]
mod arch {
    /* AArch64 VMSAv8-64 4 KB granule descriptors.
    Table descriptor (L0/L1/L2): bits [1:0] = 0b11.
    Page  descriptor (L3):       bits [1:0] = 0b11, AF = bit 10. */
    pub const PTE_ADDR_MASK: u64 = 0x0000_ffff_ffff_f000;

    pub const PTE_VALID: u64 = 0x1;
    pub const PTE_TABLE: u64 = 0x3; /* L0/L1/L2 table descriptor */
    pub const PTE_PAGE: u64 = 0x3; /* L3 4KB page descriptor */
    pub const PTE_BLOCK: u64 = 0x1; /* L1/L2 block descriptor */

    pub const PTE_ATTR_NORMAL: u64 = 0 << 2; /* MAIR index 0: Normal WB */
    pub const PTE_ATTR_DEVICE: u64 = 1 << 2; /* MAIR index 1: Device-nGnRnE */

    /* AP[2:1] at bits [7:6]:
    bit 6 (AP[1]): 0 = EL1 only, 1 = EL1 + EL0 (user accessible)
    bit 7 (AP[2]): 0 = Read/Write, 1 = Read-Only */
    pub const PTE_U: u64 = 1 << 6; /* EL0 accessible */
    pub const PTE_RO: u64 = 1 << 7; /* Read-Only */

    pub const PTE_SH_INNER: u64 = 3 << 8; /* Inner Shareable */
    pub const PTE_AF: u64 = 1 << 10; /* Access Flag (must be 1) */

    pub const PTE_PXN: u64 = 1 << 53; /* Privileged Execute Never */
    pub const PTE_UXN: u64 = 1 << 54; /* Unprivileged Execute Never */

    /* Software-defined dirty/accessed bits in bits [58:55]. */
    pub const PTE_D: u64 = 1 << 55;
    pub const PTE_A: u64 = 1 << 56;

    /* Compatibility aliases for shared code (`PTE_P` = valid/present bit). */
    pub const PTE_P: u64 = PTE_VALID;
    /* Logical writable flag used only by arch-specific callers if needed. */
    pub const PTE_W: u64 = 0;

    /* Convenience masks for L3 Normal pages. */
    pub const PTE_KERN_RW: u64 = PTE_PAGE | PTE_ATTR_NORMAL | PTE_SH_INNER | PTE_AF | PTE_UXN;
    pub const PTE_KERN_RO: u64 =
        PTE_PAGE | PTE_ATTR_NORMAL | PTE_SH_INNER | PTE_AF | PTE_RO | PTE_UXN;
    pub const PTE_USER_RW: u64 =
        PTE_PAGE | PTE_ATTR_NORMAL | PTE_SH_INNER | PTE_AF | PTE_U | PTE_PXN;
    pub const PTE_USER_RO: u64 =
        PTE_PAGE | PTE_ATTR_NORMAL | PTE_SH_INNER | PTE_AF | PTE_U | PTE_RO | PTE_PXN;

    /* L1 1 GB Device-nGnRnE block descriptor (for MMIO 0x0000_0000..0x3fff_ffff). */
    pub const PTE_L1_DEVICE_BLOCK: u64 = PTE_BLOCK | PTE_ATTR_DEVICE | PTE_AF | PTE_PXN | PTE_UXN;

    /// Physical address part of a descriptor.
    #[inline]
    pub fn pte_addr(pte: u64) -> u64 {
        pte & PTE_ADDR_MASK
    }
}

pub use arch::*;

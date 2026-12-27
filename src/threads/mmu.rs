//! 4-level page tables for `x86_64` (PML4) and `aarch64` (4 KB granule TTBR0/TTBR1).
//!
//! Exposes a unified Pintos-compatible API (`pml4e_walk`, `pml4_create`,
//! `pml4_destroy`, `pml4_activate`, `pml4_get_page`, `pml4_set_page`,
//! `pml4_clear_page`, dirty/accessed helpers) across both architectures.

use crate::threads::vaddr::PGSIZE;

/* Number of entries in one page-table page: PGSIZE / sizeof(u64). */
const PGENT_CNT: u64 = PGSIZE / 8;

/* Callback applied to each present pte by pml4_for_each. */
pub type PteForEachFunc = fn(pte: *mut u64, va: *mut u8, aux: *mut u8) -> bool;

/* ========================================================================= */
/*                                  x86_64                                   */
/* ========================================================================= */

#[cfg(target_arch = "x86_64")]
mod arch {
    use super::{PGENT_CNT, PteForEachFunc};
    use crate::{
        intrinsic::{invlpg, lcr3, rcr3},
        lib::string::memcpy,
        threads::{
            init::BASE_PML4,
            palloc::{PAL_ZERO, palloc_free_page, palloc_get_page},
            pte::{
                PDPESHIFT, PDXSHIFT, PML4SHIFT, PTE_A, PTE_D, PTE_P, PTE_U, PTE_W, PTXSHIFT, pdx,
                pml4, pte_addr, ptx,
            },
            vaddr::{PGSIZE, is_user_vaddr, pg_ofs, pg_round_down, ptov, vtop},
        },
    };

    unsafe fn pgdir_walk(pdp: *mut u64, va: u64, create: bool) -> *mut u64 {
        unsafe {
            let idx = pdx(va);
            if !pdp.is_null() {
                let pte = *pdp.add(idx as usize);
                if pte & PTE_P == 0 {
                    if create {
                        let new_page = palloc_get_page(PAL_ZERO);
                        if !new_page.is_null() {
                            *pdp.add(idx as usize) = vtop(new_page as u64) | PTE_U | PTE_W | PTE_P;
                        } else {
                            return core::ptr::null_mut();
                        }
                    } else {
                        return core::ptr::null_mut();
                    }
                }
                return ptov(pte_addr(*pdp.add(idx as usize)) + 8 * ptx(va)) as *mut u64;
            }
            core::ptr::null_mut()
        }
    }

    unsafe fn pdpe_walk(pdpe: *mut u64, va: u64, create: bool) -> *mut u64 {
        unsafe {
            let mut pte: *mut u64 = core::ptr::null_mut();
            let idx = crate::threads::pte::pdpe(va);
            let mut allocated = false;
            if !pdpe.is_null() {
                let pde = *pdpe.add(idx as usize);
                if pde & PTE_P == 0 {
                    if create {
                        let new_page = palloc_get_page(PAL_ZERO);
                        if !new_page.is_null() {
                            *pdpe.add(idx as usize) = vtop(new_page as u64) | PTE_U | PTE_W | PTE_P;
                            allocated = true;
                        } else {
                            return core::ptr::null_mut();
                        }
                    } else {
                        return core::ptr::null_mut();
                    }
                }
                pte = pgdir_walk(
                    ptov(pte_addr(*pdpe.add(idx as usize))) as *mut u64,
                    va,
                    create,
                );
            }
            if pte.is_null() && allocated {
                palloc_free_page(ptov(pte_addr(*pdpe.add(idx as usize))) as *mut u8);
                *pdpe.add(idx as usize) = 0;
            }
            pte
        }
    }

    pub unsafe fn pml4e_walk(pml4e: *mut u64, va: u64, create: bool) -> *mut u64 {
        unsafe {
            let mut pte: *mut u64 = core::ptr::null_mut();
            let idx = pml4(va);
            let mut allocated = false;
            if !pml4e.is_null() {
                let pdpe = *pml4e.add(idx as usize);
                if pdpe & PTE_P == 0 {
                    if create {
                        let new_page = palloc_get_page(PAL_ZERO);
                        if !new_page.is_null() {
                            *pml4e.add(idx as usize) =
                                vtop(new_page as u64) | PTE_U | PTE_W | PTE_P;
                            allocated = true;
                        } else {
                            return core::ptr::null_mut();
                        }
                    } else {
                        return core::ptr::null_mut();
                    }
                }
                pte = pdpe_walk(
                    ptov(pte_addr(*pml4e.add(idx as usize))) as *mut u64,
                    va,
                    create,
                );
            }
            if pte.is_null() && allocated {
                palloc_free_page(ptov(pte_addr(*pml4e.add(idx as usize))) as *mut u8);
                *pml4e.add(idx as usize) = 0;
            }
            pte
        }
    }

    pub unsafe fn pml4_create() -> *mut u64 {
        unsafe {
            let pml4 = palloc_get_page(0);
            if !pml4.is_null() {
                memcpy(pml4, BASE_PML4 as *const u8, PGSIZE as usize);
            }
            pml4 as *mut u64
        }
    }

    unsafe fn pt_for_each(
        pt: *mut u64,
        func: PteForEachFunc,
        aux: *mut u8,
        pml4_index: u32,
        pdp_index: u32,
        pdx_index: u32,
    ) -> bool {
        unsafe {
            for i in 0..PGENT_CNT as u32 {
                let pte = pt.add(i as usize);
                if (*pte) & PTE_P != 0 {
                    let va = (((pml4_index as u64) << PML4SHIFT)
                        | ((pdp_index as u64) << PDPESHIFT)
                        | ((pdx_index as u64) << PDXSHIFT)
                        | ((i as u64) << PTXSHIFT)) as *mut u8;
                    if !func(pte, va, aux) {
                        return false;
                    }
                }
            }
            true
        }
    }

    unsafe fn pgdir_for_each(
        pdp: *mut u64,
        func: PteForEachFunc,
        aux: *mut u8,
        pml4_index: u32,
        pdp_index: u32,
    ) -> bool {
        unsafe {
            for i in 0..PGENT_CNT as u32 {
                let pte = ptov(*pdp.add(i as usize));
                if pte & PTE_P != 0 {
                    if !pt_for_each(
                        pte_addr(pte) as *mut u64,
                        func,
                        aux,
                        pml4_index,
                        pdp_index,
                        i,
                    ) {
                        return false;
                    }
                }
            }
            true
        }
    }

    unsafe fn pdp_for_each(
        pdp: *mut u64,
        func: PteForEachFunc,
        aux: *mut u8,
        pml4_index: u32,
    ) -> bool {
        unsafe {
            for i in 0..PGENT_CNT as u32 {
                let pde = ptov(*pdp.add(i as usize));
                if pde & PTE_P != 0 {
                    if !pgdir_for_each(pte_addr(pde) as *mut u64, func, aux, pml4_index, i) {
                        return false;
                    }
                }
            }
            true
        }
    }

    pub unsafe fn pml4_for_each(pml4: *mut u64, func: PteForEachFunc, aux: *mut u8) -> bool {
        unsafe {
            for i in 0..PGENT_CNT as u32 {
                let pdpe = ptov(*pml4.add(i as usize));
                if pdpe & PTE_P != 0 {
                    if !pdp_for_each(pte_addr(pdpe) as *mut u64, func, aux, i) {
                        return false;
                    }
                }
            }
            true
        }
    }

    unsafe fn pt_destroy(pt: *mut u64) {
        unsafe {
            for i in 0..PGENT_CNT as u32 {
                let pte = ptov(*pt.add(i as usize));
                if pte & PTE_P != 0 {
                    palloc_free_page(pte_addr(pte) as *mut u8);
                }
            }
            palloc_free_page(pt as *mut u8);
        }
    }

    unsafe fn pgdir_destroy(pdp: *mut u64) {
        unsafe {
            for i in 0..PGENT_CNT as u32 {
                let pte = ptov(*pdp.add(i as usize));
                if pte & PTE_P != 0 {
                    pt_destroy(pte_addr(pte) as *mut u64);
                }
            }
            palloc_free_page(pdp as *mut u8);
        }
    }

    unsafe fn pdpe_destroy(pdpe: *mut u64) {
        unsafe {
            for i in 0..PGENT_CNT as u32 {
                let pde = ptov(*pdpe.add(i as usize));
                if pde & PTE_P != 0 {
                    pgdir_destroy(pte_addr(pde) as *mut u64);
                }
            }
            palloc_free_page(pdpe as *mut u8);
        }
    }

    pub unsafe fn pml4_destroy(pml4: *mut u64) {
        unsafe {
            if pml4.is_null() {
                return;
            }
            crate::ASSERT!(pml4 != BASE_PML4);

            let pdpe = ptov(*pml4.add(0));
            if pdpe & PTE_P != 0 {
                pdpe_destroy(pte_addr(pdpe) as *mut u64);
            }
            palloc_free_page(pml4 as *mut u8);
        }
    }

    pub unsafe fn pml4_activate(pml4: *mut u64) {
        unsafe {
            lcr3(vtop(if !pml4.is_null() {
                pml4 as u64
            } else {
                BASE_PML4 as u64
            }));
        }
    }

    pub unsafe fn pml4_get_page(pml4: *mut u64, uaddr: *const u8) -> *mut u8 {
        unsafe {
            crate::ASSERT!(is_user_vaddr(uaddr as u64));

            let pte = pml4e_walk(pml4, uaddr as u64, false);

            if !pte.is_null() && (*pte & PTE_P) != 0 {
                return (ptov(pte_addr(*pte)) + pg_ofs(uaddr as u64)) as *mut u8;
            }
            core::ptr::null_mut()
        }
    }

    pub unsafe fn pml4_set_page(pml4: *mut u64, upage: *mut u8, kpage: *mut u8, rw: bool) -> bool {
        unsafe {
            crate::ASSERT!(pg_ofs(upage as u64) == 0);
            crate::ASSERT!(pg_ofs(kpage as u64) == 0);
            crate::ASSERT!(is_user_vaddr(upage as u64));
            crate::ASSERT!(pml4 != BASE_PML4);

            let pte = pml4e_walk(pml4, upage as u64, true);

            if !pte.is_null() {
                *pte = vtop(kpage as u64) | PTE_P | if rw { PTE_W } else { 0 } | PTE_U;
            }
            !pte.is_null()
        }
    }

    pub unsafe fn pml4_clear_page(pml4: *mut u64, upage: *mut u8) {
        unsafe {
            crate::ASSERT!(pg_ofs(upage as u64) == 0);
            crate::ASSERT!(is_user_vaddr(upage as u64));

            let pte = pml4e_walk(pml4, upage as u64, false);

            if !pte.is_null() && (*pte & PTE_P) != 0 {
                *pte &= !PTE_P;
                if rcr3() == vtop(pml4 as u64) {
                    invlpg(upage as u64);
                }
            }
        }
    }

    pub unsafe fn pml4_is_dirty(pml4: *mut u64, vpage: *const u8) -> bool {
        unsafe {
            let pte = pml4e_walk(pml4, vpage as u64, false);
            !pte.is_null() && (*pte & PTE_D) != 0
        }
    }

    pub unsafe fn pml4_set_dirty(pml4: *mut u64, vpage: *const u8, dirty: bool) {
        unsafe {
            let pte = pml4e_walk(pml4, vpage as u64, false);
            if !pte.is_null() {
                if dirty {
                    *pte |= PTE_D;
                } else {
                    *pte &= (!(PTE_D as u32)) as u64;
                }

                if rcr3() == vtop(pml4 as u64) {
                    invlpg(vpage as u64);
                }
            }
        }
    }

    pub unsafe fn pml4_is_accessed(pml4: *mut u64, vpage: *const u8) -> bool {
        unsafe {
            let pte = pml4e_walk(pml4, vpage as u64, false);
            !pte.is_null() && (*pte & PTE_A) != 0
        }
    }

    pub unsafe fn pml4_set_accessed(pml4: *mut u64, vpage: *const u8, accessed: bool) {
        unsafe {
            let pte = pml4e_walk(pml4, vpage as u64, false);
            if !pte.is_null() {
                if accessed {
                    *pte |= PTE_A;
                } else {
                    *pte &= (!(PTE_A as u32)) as u64;
                }

                if rcr3() == vtop(pml4 as u64) {
                    invlpg(vpage as u64);
                }
            }
        }
    }

    #[inline]
    pub unsafe fn is_writable(pte: *const u64) -> bool {
        unsafe { (*pte & PTE_W) != 0 }
    }

    #[inline]
    pub unsafe fn is_user_pte(pte: *const u64) -> bool {
        unsafe { (*pte & PTE_U) != 0 }
    }

    #[inline]
    pub unsafe fn is_kern_pte(pte: *const u64) -> bool {
        unsafe { !is_user_pte(pte) }
    }

    #[inline]
    pub unsafe fn pte_get_paddr(pte: *const u64) -> u64 {
        unsafe { pg_round_down(*pte) }
    }
}

/* ========================================================================= */
/*                                 aarch64                                   */
/* ========================================================================= */

#[cfg(target_arch = "aarch64")]
mod arch {
    use super::{PGENT_CNT, PteForEachFunc};
    use crate::{
        intrinsic::{read_ttbr0, tlbi_vae1, tlbi_vmalle1, write_ttbr0, write_ttbr1},
        threads::{
            init::BASE_PML4,
            palloc::{PAL_ASSERT, PAL_ZERO, palloc_free_page, palloc_get_page},
            pte::{
                PDPESHIFT, PDXSHIFT, PML4SHIFT, PTE_A, PTE_D, PTE_P, PTE_RO, PTE_TABLE, PTE_U,
                PTE_USER_RO, PTE_USER_RW, PTXSHIFT, pdx, pml4, pte_addr, ptx,
            },
            vaddr::{is_user_vaddr, pg_ofs, ptov, vtop},
        },
    };

    /* Empty zeroed L0 table loaded into TTBR0_EL1 for kernel-only threads
    so unmapped user virtual addresses always fault cleanly. */
    static mut EMPTY_TTBR0: *mut u64 = core::ptr::null_mut();

    unsafe fn l2_walk(l2: *mut u64, va: u64, create: bool) -> *mut u64 {
        unsafe {
            let idx = pdx(va) as usize;
            if l2.is_null() {
                return core::ptr::null_mut();
            }
            let entry = *l2.add(idx);
            if entry & PTE_P == 0 {
                if !create {
                    return core::ptr::null_mut();
                }
                let new_page = palloc_get_page(PAL_ZERO);
                if new_page.is_null() {
                    return core::ptr::null_mut();
                }
                *l2.add(idx) = vtop(new_page as u64) | PTE_TABLE;
            }
            let l3_base = ptov(pte_addr(*l2.add(idx)));
            (l3_base + 8 * ptx(va)) as *mut u64
        }
    }

    unsafe fn l1_walk(l1: *mut u64, va: u64, create: bool) -> *mut u64 {
        unsafe {
            let idx = crate::threads::pte::pdpe(va) as usize;
            if l1.is_null() {
                return core::ptr::null_mut();
            }
            let mut allocated = false;
            let entry = *l1.add(idx);
            if entry & PTE_P == 0 {
                if !create {
                    return core::ptr::null_mut();
                }
                let new_page = palloc_get_page(PAL_ZERO);
                if new_page.is_null() {
                    return core::ptr::null_mut();
                }
                *l1.add(idx) = vtop(new_page as u64) | PTE_TABLE;
                allocated = true;
            }
            let l2 = ptov(pte_addr(*l1.add(idx))) as *mut u64;
            let pte = l2_walk(l2, va, create);
            if pte.is_null() && allocated {
                palloc_free_page(l2 as *mut u8);
                *l1.add(idx) = 0;
            }
            pte
        }
    }

    /// Walks the 4-level AArch64 page table rooted at `l0` for virtual address `va`.
    pub unsafe fn pml4e_walk(l0: *mut u64, va: u64, create: bool) -> *mut u64 {
        unsafe {
            let idx = pml4(va) as usize;
            if l0.is_null() {
                return core::ptr::null_mut();
            }
            let mut allocated = false;
            let entry = *l0.add(idx);
            if entry & PTE_P == 0 {
                if !create {
                    return core::ptr::null_mut();
                }
                let new_page = palloc_get_page(PAL_ZERO);
                if new_page.is_null() {
                    return core::ptr::null_mut();
                }
                *l0.add(idx) = vtop(new_page as u64) | PTE_TABLE;
                allocated = true;
            }
            let l1 = ptov(pte_addr(*l0.add(idx))) as *mut u64;
            let pte = l1_walk(l1, va, create);
            if pte.is_null() && allocated {
                palloc_free_page(l1 as *mut u8);
                *l0.add(idx) = 0;
            }
            pte
        }
    }

    /// Creates a new empty user L0 page table (for `TTBR0_EL1`).
    /// Kernel mappings live permanently in `TTBR1_EL1` (`BASE_PML4`).
    pub unsafe fn pml4_create() -> *mut u64 {
        unsafe { palloc_get_page(PAL_ZERO) as *mut u64 }
    }

    unsafe fn l3_for_each(
        l3: *mut u64,
        func: PteForEachFunc,
        aux: *mut u8,
        l0_idx: u32,
        l1_idx: u32,
        l2_idx: u32,
    ) -> bool {
        unsafe {
            for i in 0..PGENT_CNT as u32 {
                let pte = l3.add(i as usize);
                if (*pte) & PTE_P != 0 {
                    let va = (((l0_idx as u64) << PML4SHIFT)
                        | ((l1_idx as u64) << PDPESHIFT)
                        | ((l2_idx as u64) << PDXSHIFT)
                        | ((i as u64) << PTXSHIFT)) as *mut u8;
                    if !func(pte, va, aux) {
                        return false;
                    }
                }
            }
            true
        }
    }

    unsafe fn l2_for_each(
        l2: *mut u64,
        func: PteForEachFunc,
        aux: *mut u8,
        l0_idx: u32,
        l1_idx: u32,
    ) -> bool {
        unsafe {
            for i in 0..PGENT_CNT as u32 {
                let entry = *l2.add(i as usize);
                if (entry & PTE_TABLE) == PTE_TABLE {
                    let l3 = ptov(pte_addr(entry)) as *mut u64;
                    if !l3_for_each(l3, func, aux, l0_idx, l1_idx, i) {
                        return false;
                    }
                }
            }
            true
        }
    }

    unsafe fn l1_for_each(l1: *mut u64, func: PteForEachFunc, aux: *mut u8, l0_idx: u32) -> bool {
        unsafe {
            for i in 0..PGENT_CNT as u32 {
                let entry = *l1.add(i as usize);
                if (entry & PTE_TABLE) == PTE_TABLE {
                    let l2 = ptov(pte_addr(entry)) as *mut u64;
                    if !l2_for_each(l2, func, aux, l0_idx, i) {
                        return false;
                    }
                }
            }
            true
        }
    }

    pub unsafe fn pml4_for_each(l0: *mut u64, func: PteForEachFunc, aux: *mut u8) -> bool {
        unsafe {
            for i in 0..PGENT_CNT as u32 {
                let entry = *l0.add(i as usize);
                if (entry & PTE_TABLE) == PTE_TABLE {
                    let l1 = ptov(pte_addr(entry)) as *mut u64;
                    if !l1_for_each(l1, func, aux, i) {
                        return false;
                    }
                }
            }
            true
        }
    }

    unsafe fn l3_destroy(l3: *mut u64) {
        unsafe {
            for i in 0..PGENT_CNT as u32 {
                let entry = *l3.add(i as usize);
                if entry & PTE_P != 0 {
                    palloc_free_page(ptov(pte_addr(entry)) as *mut u8);
                }
            }
            palloc_free_page(l3 as *mut u8);
        }
    }

    unsafe fn l2_destroy(l2: *mut u64) {
        unsafe {
            for i in 0..PGENT_CNT as u32 {
                let entry = *l2.add(i as usize);
                if (entry & PTE_TABLE) == PTE_TABLE {
                    l3_destroy(ptov(pte_addr(entry)) as *mut u64);
                }
            }
            palloc_free_page(l2 as *mut u8);
        }
    }

    unsafe fn l1_destroy(l1: *mut u64) {
        unsafe {
            for i in 0..PGENT_CNT as u32 {
                let entry = *l1.add(i as usize);
                if (entry & PTE_TABLE) == PTE_TABLE {
                    l2_destroy(ptov(pte_addr(entry)) as *mut u64);
                }
            }
            palloc_free_page(l1 as *mut u8);
        }
    }

    pub unsafe fn pml4_destroy(l0: *mut u64) {
        unsafe {
            if l0.is_null() {
                return;
            }
            crate::ASSERT!(l0 != BASE_PML4);

            for i in 0..PGENT_CNT as u32 {
                let entry = *l0.add(i as usize);
                if (entry & PTE_TABLE) == PTE_TABLE {
                    l1_destroy(ptov(pte_addr(entry)) as *mut u64);
                }
            }
            palloc_free_page(l0 as *mut u8);
        }
    }

    /// Installs the kernel `BASE_PML4` into `TTBR1_EL1` and initializes the
    /// empty `TTBR0_EL1` table (called once during `paging_init`).
    pub unsafe fn aarch64_activate_kernel_tables() {
        unsafe {
            if EMPTY_TTBR0.is_null() {
                EMPTY_TTBR0 = palloc_get_page(PAL_ASSERT | PAL_ZERO) as *mut u64;
            }
            write_ttbr1(vtop(BASE_PML4 as u64));
            write_ttbr0(vtop(EMPTY_TTBR0 as u64));
            tlbi_vmalle1();
        }
    }

    /// Activates user page table `pml4` in `TTBR0_EL1`, or clears user
    /// mappings (switches `TTBR0_EL1` to `EMPTY_TTBR0`) if `pml4` is null
    /// or `BASE_PML4`.
    pub unsafe fn pml4_activate(pml4: *mut u64) {
        unsafe {
            let target = if !pml4.is_null() && pml4 != BASE_PML4 {
                vtop(pml4 as u64)
            } else {
                if EMPTY_TTBR0.is_null() {
                    return;
                }
                vtop(EMPTY_TTBR0 as u64)
            };
            if read_ttbr0() != target {
                write_ttbr0(target);
                tlbi_vmalle1();
            }
        }
    }

    pub unsafe fn pml4_get_page(pml4: *mut u64, uaddr: *const u8) -> *mut u8 {
        unsafe {
            crate::ASSERT!(is_user_vaddr(uaddr as u64));

            let pte = pml4e_walk(pml4, uaddr as u64, false);
            if !pte.is_null() && (*pte & PTE_P) != 0 {
                return (ptov(pte_addr(*pte)) + pg_ofs(uaddr as u64)) as *mut u8;
            }
            core::ptr::null_mut()
        }
    }

    pub unsafe fn pml4_set_page(pml4: *mut u64, upage: *mut u8, kpage: *mut u8, rw: bool) -> bool {
        unsafe {
            crate::ASSERT!(pg_ofs(upage as u64) == 0);
            crate::ASSERT!(pg_ofs(kpage as u64) == 0);
            crate::ASSERT!(is_user_vaddr(upage as u64));
            crate::ASSERT!(pml4 != BASE_PML4);

            let pte = pml4e_walk(pml4, upage as u64, true);
            if !pte.is_null() {
                let flags = if rw { PTE_USER_RW } else { PTE_USER_RO };
                *pte = vtop(kpage as u64) | flags;
                if read_ttbr0() == vtop(pml4 as u64) {
                    tlbi_vae1(upage as u64);
                }
            }
            !pte.is_null()
        }
    }

    pub unsafe fn pml4_clear_page(pml4: *mut u64, upage: *mut u8) {
        unsafe {
            crate::ASSERT!(pg_ofs(upage as u64) == 0);
            crate::ASSERT!(is_user_vaddr(upage as u64));

            let pte = pml4e_walk(pml4, upage as u64, false);
            if !pte.is_null() && (*pte & PTE_P) != 0 {
                *pte &= !PTE_P;
                if read_ttbr0() == vtop(pml4 as u64) {
                    tlbi_vae1(upage as u64);
                }
            }
        }
    }

    pub unsafe fn pml4_is_dirty(pml4: *mut u64, vpage: *const u8) -> bool {
        unsafe {
            let pte = pml4e_walk(pml4, vpage as u64, false);
            !pte.is_null() && (*pte & PTE_D) != 0
        }
    }

    pub unsafe fn pml4_set_dirty(pml4: *mut u64, vpage: *const u8, dirty: bool) {
        unsafe {
            let pte = pml4e_walk(pml4, vpage as u64, false);
            if !pte.is_null() {
                if dirty {
                    *pte |= PTE_D;
                } else {
                    *pte &= !PTE_D;
                }
                if read_ttbr0() == vtop(pml4 as u64) {
                    tlbi_vae1(vpage as u64);
                }
            }
        }
    }

    pub unsafe fn pml4_is_accessed(pml4: *mut u64, vpage: *const u8) -> bool {
        unsafe {
            let pte = pml4e_walk(pml4, vpage as u64, false);
            !pte.is_null() && (*pte & PTE_A) != 0
        }
    }

    pub unsafe fn pml4_set_accessed(pml4: *mut u64, vpage: *const u8, accessed: bool) {
        unsafe {
            let pte = pml4e_walk(pml4, vpage as u64, false);
            if !pte.is_null() {
                if accessed {
                    *pte |= PTE_A;
                } else {
                    *pte &= !PTE_A;
                }
                if read_ttbr0() == vtop(pml4 as u64) {
                    tlbi_vae1(vpage as u64);
                }
            }
        }
    }

    #[inline]
    pub unsafe fn is_writable(pte: *const u64) -> bool {
        unsafe { (*pte & PTE_RO) == 0 }
    }

    #[inline]
    pub unsafe fn is_user_pte(pte: *const u64) -> bool {
        unsafe { (*pte & PTE_U) != 0 }
    }

    #[inline]
    pub unsafe fn is_kern_pte(pte: *const u64) -> bool {
        unsafe { !is_user_pte(pte) }
    }

    #[inline]
    pub unsafe fn pte_get_paddr(pte: *const u64) -> u64 {
        unsafe { pte_addr(*pte) }
    }
}

pub use arch::*;

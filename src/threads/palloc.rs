//! Port of `threads/palloc.c` — the page allocator (x86_64 & aarch64).
//!
//! Hands out memory in page-size (and page-multiple) runs from two pools,
//! one for kernel pages and one for user pages.

use crate::{
    PANIC,
    lib::{
        kernel::bitmap::{
            BITMAP_ERROR, bitmap_all, bitmap_create_in_buf, bitmap_scan_and_flip, bitmap_set_all,
            bitmap_set_multiple, bitmap_size,
        },
        kernel::list,
        string::memset,
    },
    printf,
    threads::{
        synch::{Lock, lock_acquire, lock_init, lock_release},
        vaddr::{PGSIZE, pg_no, pg_ofs, pg_round_up, ptov},
    },
};

/* Page allocator flags. */
pub type PallocFlags = u16;
pub const PAL_ASSERT: u16 = 1; /* Panic on failure. */
pub const PAL_ZERO: u16 = 2; /* Zero page contents. */
pub const PAL_USER: u16 = 4; /* User page. */

/* A memory pool. */
#[repr(C)]
struct Pool {
    lock: Lock,
    used_map: *mut crate::lib::kernel::bitmap::Bitmap,
    base: *mut u8,
}

static mut KERNEL_POOL: Pool = Pool {
    lock: Lock::EMPTY,
    used_map: core::ptr::null_mut(),
    base: core::ptr::null_mut(),
};
static mut USER_POOL: Pool = Pool {
    lock: Lock::EMPTY,
    used_map: core::ptr::null_mut(),
    base: core::ptr::null_mut(),
};

/* Maximum number of pages to put in user pool. */
pub static mut USER_PAGE_LIMIT: usize = usize::MAX;

#[inline]
fn div_round_up(a: u64, b: u64) -> u64 {
    (a + b - 1) / b
}

/* ========================================================================= */
/*                       x86_64 E820 pool initialization                     */
/* ========================================================================= */

#[cfg(target_arch = "x86_64")]
mod init_arch {
    use super::*;
    use crate::threads::loader::MULTIBOOT_INFO;

    #[repr(C)]
    struct MultibootInfo {
        flags: u32,
        mem_low: u32,
        mem_high: u32,
        __unused: [u32; 8],
        mmap_len: u32,
        mmap_base: u32,
    }

    #[repr(C)]
    struct E820Entry {
        size: u32,
        mem_lo: u32,
        mem_hi: u32,
        len_lo: u32,
        len_hi: u32,
        type_: u32,
    }

    struct Area {
        start: u64,
        end: u64,
        size: u64,
    }

    const BASE_MEM_THRESHOLD: u64 = 0x100000;
    const ACPI_RECLAIMABLE: u32 = 3;
    const USABLE: u32 = 1;

    #[inline]
    fn append_hilo(hi: u32, lo: u32) -> u64 {
        ((hi as u64) << 32) + (lo as u64)
    }

    fn mb_info() -> *mut MultibootInfo {
        ptov(MULTIBOOT_INFO) as *mut MultibootInfo
    }

    fn mmap_entries() -> *mut E820Entry {
        unsafe {
            ptov(core::ptr::read_unaligned(&raw const (*mb_info()).mmap_base) as u64)
                as *mut E820Entry
        }
    }

    fn mmap_len() -> u32 {
        unsafe { core::ptr::read_unaligned(&raw const (*mb_info()).mmap_len) }
    }

    unsafe fn resolve_area_info(base_mem: &mut Area, ext_mem: &mut Area) {
        unsafe {
            let entries = mmap_entries();
            let cnt = mmap_len() as usize / core::mem::size_of::<E820Entry>();

            for i in 0..cnt {
                let entry = &mut *entries.add(i);
                let ty = core::ptr::read_unaligned(&raw const entry.type_);
                if ty == ACPI_RECLAIMABLE || ty == USABLE {
                    let start = append_hilo(
                        core::ptr::read_unaligned(&raw const entry.mem_hi),
                        core::ptr::read_unaligned(&raw const entry.mem_lo),
                    );
                    let size = append_hilo(
                        core::ptr::read_unaligned(&raw const entry.len_hi),
                        core::ptr::read_unaligned(&raw const entry.len_lo),
                    );
                    let end = start + size;
                    printf!("%llx ~ %llx %d\n", start, end, ty);

                    let area: &mut Area = if start < BASE_MEM_THRESHOLD {
                        base_mem
                    } else {
                        ext_mem
                    };

                    if area.size == 0 {
                        area.start = start;
                        area.end = end;
                        area.size = size;
                    } else {
                        if area.start > start {
                            area.start = start;
                        }
                        if area.end < end {
                            area.end = end;
                        }
                        area.size += size;
                    }
                }
            }
        }
    }

    unsafe fn populate_pools(base_mem: &Area, ext_mem: &Area) {
        unsafe {
            unsafe extern "C" {
                static _end: u8;
            }
            let mut free_start = pg_round_up(core::ptr::addr_of!(_end) as u64);

            let total_pages = (base_mem.size + ext_mem.size) / PGSIZE;
            let half = total_pages / 2;
            let user_pages = if half > USER_PAGE_LIMIT as u64 {
                USER_PAGE_LIMIT as u64
            } else {
                half
            };
            let kern_pages = total_pages - user_pages;

            #[derive(PartialEq)]
            enum State {
                KernStart,
                Kern,
                UserStart,
                User,
            }
            let mut state = State::KernStart;
            let mut rem = kern_pages;
            let mut region_start: u64 = 0;
            let mut end: u64 = 0;

            let entries = mmap_entries();
            let cnt = mmap_len() as usize / core::mem::size_of::<E820Entry>();

            for i in 0..cnt {
                let entry = &mut *entries.add(i);
                let ty = core::ptr::read_unaligned(&raw const entry.type_);
                if ty == ACPI_RECLAIMABLE || ty == USABLE {
                    let start = ptov(append_hilo(
                        core::ptr::read_unaligned(&raw const entry.mem_hi),
                        core::ptr::read_unaligned(&raw const entry.mem_lo),
                    ));
                    let size = append_hilo(
                        core::ptr::read_unaligned(&raw const entry.len_hi),
                        core::ptr::read_unaligned(&raw const entry.len_lo),
                    );
                    end = start + size;
                    let size_in_pg = size / PGSIZE;

                    if state == State::KernStart {
                        region_start = start;
                        state = State::Kern;
                    }

                    match state {
                        State::Kern => {
                            if rem > size_in_pg {
                                rem -= size_in_pg;
                                continue;
                            }
                            init_pool(
                                &raw mut KERNEL_POOL,
                                &mut free_start,
                                region_start,
                                start + rem * PGSIZE,
                            );
                            if rem == size_in_pg {
                                rem = user_pages;
                                state = State::UserStart;
                            } else {
                                region_start = start + rem * PGSIZE;
                                rem = user_pages.wrapping_sub(size_in_pg).wrapping_add(rem);
                                state = State::User;
                            }
                        }
                        State::UserStart => {
                            region_start = start;
                            state = State::User;
                        }
                        State::User => {
                            if rem > size_in_pg {
                                rem -= size_in_pg;
                            } else {
                                crate::ASSERT!(rem == size);
                            }
                        }
                        State::KernStart => unreachable!(),
                    }
                }
            }

            init_pool(&raw mut USER_POOL, &mut free_start, region_start, end);

            let usable_bound = free_start;

            for i in 0..cnt {
                let entry = &mut *entries.add(i);
                let ty = core::ptr::read_unaligned(&raw const entry.type_);
                if ty == ACPI_RECLAIMABLE || ty == USABLE {
                    let mut start = ptov(append_hilo(
                        core::ptr::read_unaligned(&raw const entry.mem_hi),
                        core::ptr::read_unaligned(&raw const entry.mem_lo),
                    ));
                    let size = append_hilo(
                        core::ptr::read_unaligned(&raw const entry.len_hi),
                        core::ptr::read_unaligned(&raw const entry.len_lo),
                    );
                    let end = start + size;

                    if end < usable_bound {
                        continue;
                    }

                    start = pg_round_up(if start >= usable_bound {
                        start
                    } else {
                        usable_bound
                    });

                    loop {
                        let pool = if page_from_pool(&KERNEL_POOL, start as *mut u8) {
                            &raw mut KERNEL_POOL
                        } else if page_from_pool(&USER_POOL, start as *mut u8) {
                            &raw mut USER_POOL
                        } else {
                            crate::ASSERT!(false);
                            unreachable!()
                        };

                        let pool_end =
                            (*pool).base as u64 + bitmap_size((*pool).used_map) as u64 * PGSIZE;
                        let page_idx = (pg_no(start) - pg_no((*pool).base as u64)) as usize;
                        if pool_end < end {
                            let page_cnt = ((pool_end - start) / PGSIZE) as usize;
                            bitmap_set_multiple((*pool).used_map, page_idx, page_cnt, false);
                            start = pool_end;
                        } else {
                            let page_cnt = ((end - start) / PGSIZE) as usize;
                            bitmap_set_multiple((*pool).used_map, page_idx, page_cnt, false);
                            break;
                        }
                    }
                }
            }
        }
    }

    pub unsafe fn palloc_init() -> u64 {
        unsafe {
            let mut base_mem = Area {
                start: 0,
                end: 0,
                size: 0,
            };
            let mut ext_mem = Area {
                start: 0,
                end: 0,
                size: 0,
            };

            resolve_area_info(&mut base_mem, &mut ext_mem);
            printf!("Pintos booting with: \n");
            printf!(
                "\tbase_mem: 0x%llx ~ 0x%llx (Usable: %'llu kB)\n",
                base_mem.start,
                base_mem.end,
                base_mem.size / 1024
            );
            printf!(
                "\text_mem: 0x%llx ~ 0x%llx (Usable: %'llu kB)\n",
                ext_mem.start,
                ext_mem.end,
                ext_mem.size / 1024
            );
            populate_pools(&base_mem, &ext_mem);
            ext_mem.end
        }
    }
}

/* ========================================================================= */
/*                    aarch64 contiguous RAM pool init                       */
/* ========================================================================= */

#[cfg(target_arch = "aarch64")]
mod init_arch {
    use super::*;
    use crate::threads::loader::{RAM_PHYS_BASE, RAM_PHYS_SIZE};

    pub unsafe fn palloc_init() -> u64 {
        unsafe {
            unsafe extern "C" {
                static _end: u8;
            }

            let ram_start = RAM_PHYS_BASE;
            let ram_end = RAM_PHYS_BASE + RAM_PHYS_SIZE;

            printf!("Pintos booting with: \n");
            printf!(
                "\tram: 0x%llx ~ 0x%llx (Usable: %'llu kB)\n",
                ram_start,
                ram_end,
                RAM_PHYS_SIZE / 1024
            );

            let free_start = pg_round_up(core::ptr::addr_of!(_end) as u64);
            let ram_end_va = ptov(ram_end);
            crate::ASSERT!(free_start < ram_end_va);

            let total_pages = (ram_end_va - free_start) / PGSIZE;
            let half = total_pages / 2;
            let user_pages = if half > USER_PAGE_LIMIT as u64 {
                USER_PAGE_LIMIT as u64
            } else {
                half
            };
            let kern_pages = total_pages - user_pages;

            let kern_start = free_start;
            let kern_end = kern_start + kern_pages * PGSIZE;
            let user_start = kern_end;
            let user_end = ram_end_va;

            let mut bm_base = free_start;
            init_pool(&raw mut KERNEL_POOL, &mut bm_base, kern_start, kern_end);
            init_pool(&raw mut USER_POOL, &mut bm_base, user_start, user_end);

            let usable_bound = bm_base;
            crate::ASSERT!(usable_bound < kern_end);

            /* Mark usable pages in kernel pool as free. */
            let k_idx = (pg_no(usable_bound) - pg_no(KERNEL_POOL.base as u64)) as usize;
            let k_cnt = ((kern_end - usable_bound) / PGSIZE) as usize;
            bitmap_set_multiple(KERNEL_POOL.used_map, k_idx, k_cnt, false);

            /* Mark all pages in user pool as free. */
            let u_cnt = ((user_end - user_start) / PGSIZE) as usize;
            bitmap_set_multiple(USER_POOL.used_map, 0, u_cnt, false);

            ram_end
        }
    }
}

pub use init_arch::palloc_init;

/* ========================================================================= */
/*                           Shared allocator core                           */
/* ========================================================================= */

pub unsafe fn palloc_get_multiple(flags: PallocFlags, page_cnt: usize) -> *mut u8 {
    unsafe {
        let pool = if flags & PAL_USER != 0 {
            &raw mut USER_POOL
        } else {
            &raw mut KERNEL_POOL
        };

        lock_acquire(&raw mut (*pool).lock);
        let page_idx = bitmap_scan_and_flip((*pool).used_map, 0, page_cnt, false);
        lock_release(&raw mut (*pool).lock);

        let pages = if page_idx != BITMAP_ERROR {
            (*pool).base.add(PGSIZE as usize * page_idx)
        } else {
            core::ptr::null_mut()
        };

        if !pages.is_null() {
            if flags & PAL_ZERO != 0 {
                memset(pages, 0, PGSIZE as usize * page_cnt);
            }
        } else if flags & PAL_ASSERT != 0 {
            PANIC!("palloc_get: out of pages");
        }

        pages
    }
}

pub unsafe fn palloc_get_page(flags: PallocFlags) -> *mut u8 {
    unsafe { palloc_get_multiple(flags, 1) }
}

pub unsafe fn palloc_free_multiple(pages: *mut u8, page_cnt: usize) {
    unsafe {
        crate::ASSERT!(pg_ofs(pages as u64) == 0);
        if pages.is_null() || page_cnt == 0 {
            return;
        }

        let pool = if page_from_pool(&KERNEL_POOL, pages) {
            &raw mut KERNEL_POOL
        } else if page_from_pool(&USER_POOL, pages) {
            &raw mut USER_POOL
        } else {
            crate::ASSERT!(false);
            unreachable!()
        };

        let page_idx = (pg_no(pages as u64) - pg_no((*pool).base as u64)) as usize;

        memset(pages, 0xcc, PGSIZE as usize * page_cnt);
        crate::ASSERT!(bitmap_all((*pool).used_map, page_idx, page_cnt));
        bitmap_set_multiple((*pool).used_map, page_idx, page_cnt, false);
    }
}

pub unsafe fn palloc_free_page(page: *mut u8) {
    unsafe { palloc_free_multiple(page, 1) }
}

unsafe fn init_pool(p: *mut Pool, bm_base: &mut u64, start: u64, end: u64) {
    unsafe {
        let pgcnt = (end - start) / PGSIZE;
        let bm_pages = div_round_up(
            crate::lib::kernel::bitmap::bitmap_buf_size(pgcnt as usize) as u64,
            PGSIZE,
        ) * PGSIZE;

        lock_init(&raw mut (*p).lock);
        (*p).used_map =
            bitmap_create_in_buf(pgcnt as usize, *bm_base as *mut u64, bm_pages as usize);
        (*p).base = start as *mut u8;

        bitmap_set_all((*p).used_map, true);

        *bm_base += bm_pages;
    }
}

unsafe fn page_from_pool(pool: *const Pool, page: *const u8) -> bool {
    unsafe {
        let page_no = pg_no(page as u64);
        let start_page = pg_no((*pool).base as u64);
        let end_page = start_page + bitmap_size((*pool).used_map) as u64;
        page_no >= start_page && page_no < end_page
    }
}

#[allow(unused_imports)]
use list as _;

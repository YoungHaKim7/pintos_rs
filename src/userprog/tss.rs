//! Task-State Segment (`x86_64`) and no-op stub (`aarch64`).

#[cfg(target_arch = "x86_64")]
mod arch {
    use crate::threads::palloc::{PAL_ASSERT, PAL_ZERO, palloc_get_page};
    use crate::threads::vaddr::PGSIZE;

    #[repr(C, packed)]
    pub struct TaskState {
        pub res1: u32,
        pub rsp0: u64,
        pub rsp1: u64,
        pub rsp2: u64,
        pub res2: u64,
        pub ist1: u64,
        pub ist2: u64,
        pub ist3: u64,
        pub ist4: u64,
        pub ist5: u64,
        pub ist6: u64,
        pub ist7: u64,
        pub res3: u64,
        pub res4: u16,
        pub iomb: u16,
    }

    #[unsafe(no_mangle)]
    pub static mut tss: *mut TaskState = core::ptr::null_mut();

    pub unsafe fn tss_init() {
        unsafe {
            tss = palloc_get_page(PAL_ASSERT | PAL_ZERO) as *mut TaskState;
            tss_update(crate::threads::thread::thread_current() as *mut u8);
        }
    }

    pub unsafe fn tss_get() -> *mut TaskState {
        unsafe {
            crate::ASSERT!(!tss.is_null());
            tss
        }
    }

    pub unsafe fn tss_update(next: *mut u8) {
        unsafe {
            crate::ASSERT!(!tss.is_null());
            (*tss).rsp0 = next as u64 + PGSIZE;
        }
    }
}

#[cfg(target_arch = "aarch64")]
mod arch {
    /// AArch64 uses dedicated `SP_EL1` / `SP_EL0` registers without a TSS.
    pub unsafe fn tss_init() {}
    pub unsafe fn tss_update(_next: *mut u8) {}
}

pub use arch::*;

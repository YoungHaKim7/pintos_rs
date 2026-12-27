//! Exception and page-fault handlers for `x86_64` and `aarch64`.

use crate::printf;

/* Page-fault error code bits (exception.h PF_*). */
pub const PF_P: u64 = 1 << 0; /* 0: not-present page. 1: rights violation. */
pub const PF_W: u64 = 1 << 1; /* 0: read access. 1: write access. */
pub const PF_U: u64 = 1 << 2; /* 0: kernel access. 1: user access. */

/* Number of page faults processed. */
static mut PAGE_FAULT_CNT: i64 = 0;

/* Prints exception statistics. */
pub unsafe fn exception_print_stats() {
    unsafe {
        printf!("Exception: %lld page faults\n", PAGE_FAULT_CNT);
    }
}

/* ========================================================================= */
/*                                  x86_64                                   */
/* ========================================================================= */

#[cfg(target_arch = "x86_64")]
mod arch {
    use super::{PAGE_FAULT_CNT, PF_P, PF_U, PF_W};
    use crate::PANIC;
    use crate::intrinsic::rcr2;
    use crate::printf;
    use crate::threads::interrupt::{
        IntrFrame, IntrHandlerFunc, IntrLevel, intr_dump_frame, intr_enable, intr_name,
        intr_register_int,
    };
    use crate::threads::loader::{SEL_KCSEG, SEL_UCSEG};
    use crate::threads::thread::{thread_current, thread_exit, thread_name};

    extern "C" fn kill(f: *mut IntrFrame) {
        unsafe {
            match (*f).cs {
                SEL_UCSEG => {
                    printf!(
                        "%s: dying due to interrupt %#04llx (%s).\n",
                        thread_name(),
                        (*f).vec_no,
                        intr_name((*f).vec_no as u8)
                    );
                    intr_dump_frame(f);
                    thread_exit();
                }

                SEL_KCSEG => {
                    intr_dump_frame(f);
                    PANIC!("Kernel bug - unexpected interrupt in kernel");
                }

                _ => {
                    printf!(
                        "Interrupt %#04llx (%s) in unknown segment %04x.\n",
                        (*f).vec_no,
                        intr_name((*f).vec_no as u8),
                        (*f).cs
                    );
                    thread_exit();
                }
            }
        }
    }

    extern "C" fn page_fault(f: *mut IntrFrame) {
        unsafe {
            let fault_addr = rcr2();
            intr_enable();

            let not_present = (*f).error_code & PF_P == 0;
            let write = (*f).error_code & PF_W != 0;
            let user = (*f).error_code & PF_U != 0;

            if crate::vm::vm_try_handle_fault(f, fault_addr, user, write, not_present) {
                return;
            }

            PAGE_FAULT_CNT += 1;

            printf!(
                "Page fault at %p: %s error %s page in %s context.\n",
                fault_addr,
                if not_present {
                    "not present".as_bytes()
                } else {
                    "rights violation".as_bytes()
                },
                if write {
                    "writing".as_bytes()
                } else {
                    "reading".as_bytes()
                },
                if user {
                    "user".as_bytes()
                } else {
                    "kernel".as_bytes()
                },
            );
            if user {
                (*thread_current()).exit_status = -1;
            }
            kill(f);
        }
    }

    pub unsafe fn exception_init() {
        unsafe {
            intr_register_int(
                3,
                3,
                IntrLevel::On,
                kill,
                c"#BP Breakpoint Exception".as_ptr().cast(),
            );
            intr_register_int(
                4,
                3,
                IntrLevel::On,
                kill,
                c"#OF Overflow Exception".as_ptr().cast(),
            );
            intr_register_int(
                5,
                3,
                IntrLevel::On,
                kill,
                c"#BR BOUND Range Exceeded Exception".as_ptr().cast(),
            );

            intr_register_int(
                0,
                0,
                IntrLevel::On,
                kill,
                c"#DE Divide Error".as_ptr().cast(),
            );
            intr_register_int(
                1,
                0,
                IntrLevel::On,
                kill,
                c"#DB Debug Exception".as_ptr().cast(),
            );
            intr_register_int(
                6,
                0,
                IntrLevel::On,
                kill,
                c"#UD Invalid Opcode Exception".as_ptr().cast(),
            );
            intr_register_int(
                7,
                0,
                IntrLevel::On,
                kill,
                c"#NM Device Not Available Exception".as_ptr().cast(),
            );
            intr_register_int(
                11,
                0,
                IntrLevel::On,
                kill,
                c"#NP Segment Not Present".as_ptr().cast(),
            );
            intr_register_int(
                12,
                0,
                IntrLevel::On,
                kill,
                c"#SS Stack Fault Exception".as_ptr().cast(),
            );
            intr_register_int(
                13,
                0,
                IntrLevel::On,
                kill,
                c"#GP General Protection Exception".as_ptr().cast(),
            );
            intr_register_int(
                16,
                0,
                IntrLevel::On,
                kill,
                c"#MF x87 FPU Floating-Point Error".as_ptr().cast(),
            );
            intr_register_int(
                19,
                0,
                IntrLevel::On,
                kill,
                c"#XF SIMD Floating-Point Exception".as_ptr().cast(),
            );

            intr_register_int(
                14,
                0,
                IntrLevel::Off,
                page_fault,
                c"#PF Page-Fault Exception".as_ptr().cast(),
            );
        }
    }

    #[allow(unused_imports)]
    use IntrHandlerFunc as _;
}

/* ========================================================================= */
/*                                 aarch64                                   */
/* ========================================================================= */

#[cfg(target_arch = "aarch64")]
mod arch {
    use super::PAGE_FAULT_CNT;
    use crate::PANIC;
    use crate::printf;
    use crate::threads::interrupt::{IntrFrame, intr_dump_frame, intr_enable};
    use crate::threads::thread::{thread_current, thread_exit, thread_name};

    /* ESR_EL1 Exception Classes (EC = ESR[31:26]). */
    const EC_SVC_AARCH64: u64 = 0x15;
    const EC_IABT_LOWER: u64 = 0x20;
    const EC_IABT_SAME: u64 = 0x21;
    const EC_DABT_LOWER: u64 = 0x24;
    const EC_DABT_SAME: u64 = 0x25;

    pub unsafe fn exception_init() {
        /* VBAR_EL1 vectors are installed in intr_init(). */
    }

    unsafe fn kill(f: *mut IntrFrame) {
        unsafe {
            if (*f).is_user_mode() {
                printf!(
                    "%s: dying due to exception (esr=%#08llx).\n",
                    thread_name(),
                    (*f).esr
                );
                intr_dump_frame(f);
                (*thread_current()).exit_status = -1;
                thread_exit();
            } else {
                intr_dump_frame(f);
                PANIC!("Kernel bug - unexpected synchronous exception in kernel");
            }
        }
    }

    unsafe fn page_fault(f: *mut IntrFrame, ec: u64) {
        unsafe {
            let fault_addr = (*f).far;
            let user = ec == EC_IABT_LOWER || ec == EC_DABT_LOWER;
            let iss = (*f).esr & 0x01ff_ffff;
            let write = (ec == EC_DABT_LOWER || ec == EC_DABT_SAME) && ((iss & (1 << 6)) != 0);
            let dfsc = iss & 0x3f;
            /* Translation faults (level 0..3) have DFSC 0b000100..0b000111. */
            let not_present = (dfsc & 0x3c) == 0x04;

            intr_enable();

            if crate::vm::vm_try_handle_fault(f, fault_addr, user, write, not_present) {
                return;
            }

            PAGE_FAULT_CNT += 1;

            printf!(
                "Page fault at %p: %s error %s page in %s context.\n",
                fault_addr,
                if not_present {
                    "not present".as_bytes()
                } else {
                    "rights violation".as_bytes()
                },
                if write {
                    "writing".as_bytes()
                } else {
                    "reading".as_bytes()
                },
                if user {
                    "user".as_bytes()
                } else {
                    "kernel".as_bytes()
                },
            );

            if user {
                (*thread_current()).exit_status = -1;
            }
            kill(f);
        }
    }

    /// Dispatches all AArch64 synchronous exceptions (syscalls, aborts, faults).
    pub unsafe fn aarch64_handle_sync(f: *mut IntrFrame) {
        unsafe {
            let ec = ((*f).esr >> 26) & 0x3f;
            match ec {
                EC_SVC_AARCH64 => {
                    /* User syscall via `svc #0`: enable IRQs so blocking syscalls
                    work, then dispatch through shared syscall_handler(). */
                    intr_enable();
                    crate::userprog::syscall::syscall_handler(f);
                }
                EC_IABT_LOWER | EC_IABT_SAME | EC_DABT_LOWER | EC_DABT_SAME => {
                    page_fault(f, ec);
                }
                _ => {
                    kill(f);
                }
            }
        }
    }
}

pub use arch::*;

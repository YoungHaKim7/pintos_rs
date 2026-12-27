//! System timer driver: 8254 PIT on `x86_64`, ARM Generic Timer on `aarch64`.
//!
//! Both targets run at `TIMER_FREQ = 100` Hz and share the identical Pintos
//! alarm sleep-list and calibration implementation.

use crate::ASSERT;
use crate::lib::kernel::list::{self, List, ListElem};
use crate::printf;
use crate::threads::interrupt::{
    IntrFrame, IntrLevel, intr_context, intr_disable, intr_get_level, intr_register_ext,
    intr_set_level,
};
use crate::threads::thread::{Thread, thread_block, thread_current, thread_tick, thread_unblock};

/* Number of timer interrupts per second. */
pub const TIMER_FREQ: i32 = 100;

const _: () = assert!(TIMER_FREQ >= 19);
const _: () = assert!(TIMER_FREQ <= 1000);

/* Number of timer ticks since OS booted. */
static mut TICKS: i64 = 0;

/* Number of loops per timer tick (initialized by timer_calibrate()). */
static mut LOOPS_PER_TICK: u32 = 0;

#[cfg(target_arch = "aarch64")]
static mut TICKS_PER_IRQ: u64 = 625_000;

/* A blocked thread waiting for its wake-up tick (lives on the
sleeping thread's stack while it is blocked). */
#[repr(C)]
struct SleepElem {
    wake_tick: i64,
    thread: *mut Thread,
    elem: ListElem,
}

static mut SLEEP_LIST: List = unsafe { core::mem::zeroed() };

unsafe fn sleep_less(a: *const ListElem, b: *const ListElem, _aux: *mut ()) -> bool {
    unsafe {
        let sa = list::list_entry::<SleepElem>(
            a as *mut ListElem,
            core::mem::offset_of!(SleepElem, elem),
        );
        let sb = list::list_entry::<SleepElem>(
            b as *mut ListElem,
            core::mem::offset_of!(SleepElem, elem),
        );
        (*sa).wake_tick < (*sb).wake_tick
    }
}

/* Sets up the hardware timer to interrupt TIMER_FREQ times per second. */
pub fn timer_init() {
    unsafe {
        list::list_init(core::ptr::addr_of_mut!(SLEEP_LIST));

        #[cfg(target_arch = "x86_64")]
        {
            let count: u16 = ((1193180 + TIMER_FREQ / 2) / TIMER_FREQ) as u16;
            crate::intrinsic::outb(0x43, 0x34);
            crate::intrinsic::outb(0x40, (count & 0xff) as u8);
            crate::intrinsic::outb(0x40, (count >> 8) as u8);
            intr_register_ext(0x20, timer_interrupt, c"8254 Timer".as_ptr().cast());
        }

        #[cfg(target_arch = "aarch64")]
        {
            let freq = crate::intrinsic::read_cntfrq();
            let interval = if freq > 0 {
                freq / TIMER_FREQ as u64
            } else {
                625_000
            };
            TICKS_PER_IRQ = interval;
            intr_register_ext(
                crate::threads::loader::IRQ_TIMER as u8,
                timer_interrupt,
                c"ARM Generic Timer".as_ptr().cast(),
            );
            crate::intrinsic::write_cntp_tval(interval);
            crate::intrinsic::write_cntp_ctl(1); /* ENABLE=1, IMASK=0 */
        }
    }
}

/* Calibrates loops_per_tick, used to implement brief delays. */
pub fn timer_calibrate() {
    unsafe {
        ASSERT!(intr_get_level() == IntrLevel::On);
        printf!("Calibrating timer...  ");

        *core::ptr::addr_of_mut!(LOOPS_PER_TICK) = 1u32 << 10;
        while !too_many_loops(LOOPS_PER_TICK.wrapping_shl(1)) {
            *core::ptr::addr_of_mut!(LOOPS_PER_TICK) <<= 1;
            ASSERT!(*core::ptr::addr_of!(LOOPS_PER_TICK) != 0);
        }

        let high_bit = LOOPS_PER_TICK;
        let mut test_bit = high_bit >> 1;
        while test_bit != high_bit >> 10 {
            if !too_many_loops(high_bit | test_bit) {
                *core::ptr::addr_of_mut!(LOOPS_PER_TICK) |= test_bit;
            }
            test_bit >>= 1;
        }

        printf!(
            "%'lu loops/s.\n",
            *core::ptr::addr_of!(LOOPS_PER_TICK) as u64 * TIMER_FREQ as u64
        );
    }
}

/* Returns the number of timer ticks since the OS booted. */
pub fn timer_ticks() -> i64 {
    let old_level = intr_disable();
    let t = unsafe { core::ptr::read_volatile(core::ptr::addr_of!(TICKS)) };
    intr_set_level(old_level);
    t
}

/* Returns the number of timer ticks elapsed since THEN. */
pub fn timer_elapsed(then: i64) -> i64 {
    timer_ticks() - then
}

/* Suspends execution for approximately TICKS timer ticks. */
pub fn timer_sleep(ticks: i64) {
    if ticks <= 0 {
        return;
    }

    ASSERT!(intr_get_level() == IntrLevel::On);
    ASSERT!(!intr_context());

    let old_level = intr_disable();
    unsafe {
        let mut sleeping_thread = SleepElem {
            wake_tick: timer_ticks() + ticks,
            thread: thread_current(),
            elem: core::mem::zeroed(),
        };

        list::list_insert_ordered(
            core::ptr::addr_of_mut!(SLEEP_LIST),
            core::ptr::addr_of_mut!(sleeping_thread.elem),
            sleep_less,
            core::ptr::null_mut(),
        );

        thread_block();
    }
    intr_set_level(old_level);
}

pub fn timer_msleep(ms: i64) {
    real_time_sleep(ms, 1000);
}

pub fn timer_usleep(us: i64) {
    real_time_sleep(us, 1000 * 1000);
}

pub fn timer_nsleep(ns: i64) {
    real_time_sleep(ns, 1000 * 1000 * 1000);
}

pub fn timer_print_stats() {
    printf!("Timer: %ld ticks\n", timer_ticks());
}

extern "C" fn timer_interrupt(_args: *mut IntrFrame) {
    unsafe {
        #[cfg(target_arch = "aarch64")]
        {
            /* Re-arm the ARM generic timer immediately to de-assert PPI 14. */
            crate::intrinsic::write_cntp_tval(TICKS_PER_IRQ);
        }

        *core::ptr::addr_of_mut!(TICKS) += 1;
        thread_tick();
        wake_sleepers();
    }
}

unsafe fn wake_sleepers() {
    unsafe {
        let sleep_list = core::ptr::addr_of_mut!(SLEEP_LIST);
        let now = core::ptr::read_volatile(core::ptr::addr_of!(TICKS));

        while !list::list_empty(sleep_list) {
            let e = list::list_begin(sleep_list);
            let st = list::list_entry::<SleepElem>(e, core::mem::offset_of!(SleepElem, elem));
            if (*st).wake_tick > now {
                break;
            }
            list::list_remove(e);
            thread_unblock((*st).thread);
        }
    }
}

unsafe fn too_many_loops(loops: u32) -> bool {
    unsafe {
        let mut start = core::ptr::read_volatile(core::ptr::addr_of!(TICKS));
        while core::ptr::read_volatile(core::ptr::addr_of!(TICKS)) == start {
            continue;
        }

        start = core::ptr::read_volatile(core::ptr::addr_of!(TICKS));
        busy_wait(loops as i64);

        core::ptr::read_volatile(core::ptr::addr_of!(TICKS)) != start
    }
}

#[inline(never)]
unsafe fn busy_wait(mut loops: i64) {
    unsafe {
        while loops > 0 {
            core::ptr::read_volatile(&loops);
            loops -= 1;
        }
    }
}

fn real_time_sleep(num: i64, denom: i32) {
    let ticks = num * TIMER_FREQ as i64 / denom as i64;

    unsafe {
        ASSERT!(intr_get_level() == IntrLevel::On);
        if ticks > 0 {
            timer_sleep(ticks);
        } else {
            ASSERT!(denom % 1000 == 0);
            busy_wait(
                LOOPS_PER_TICK as i64 * num / 1000 * TIMER_FREQ as i64 / (denom / 1000) as i64,
            );
        }
    }
}

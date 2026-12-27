//! Serial UART driver for `x86_64` (16550A) and `aarch64` (PL011).

/* ========================================================================= */
/*                                  x86_64                                   */
/* ========================================================================= */

#[cfg(target_arch = "x86_64")]
mod arch {
    use crate::devices::input::{input_full, input_putc};
    use crate::devices::intq::{intq_empty, intq_full, intq_getc, intq_init, intq_putc};
    use crate::intrinsic::{inb, outb};
    use crate::threads::interrupt::{
        IntrLevel, intr_disable, intr_get_level, intr_register_ext, intr_set_level,
    };

    const IO_BASE: u16 = 0x3f8;
    const RBR_REG: u16 = IO_BASE;
    const THR_REG: u16 = IO_BASE;
    const IER_REG: u16 = IO_BASE + 1;
    const LS_REG: u16 = IO_BASE;
    const MS_REG: u16 = IO_BASE + 1;
    const IIR_REG: u16 = IO_BASE + 2;
    const FCR_REG: u16 = IO_BASE + 2;
    const LCR_REG: u16 = IO_BASE + 3;
    const MCR_REG: u16 = IO_BASE + 4;
    const LSR_REG: u16 = IO_BASE + 5;

    const IER_RECV: u8 = 0x01;
    const IER_XMIT: u8 = 0x02;
    const LCR_N81: u8 = 0x03;
    const LCR_DLAB: u8 = 0x80;
    const MCR_OUT2: u8 = 0x08;
    const LSR_DR: u8 = 0x01;
    const LSR_THRE: u8 = 0x20;

    #[derive(PartialEq, Clone, Copy)]
    enum Mode {
        Uninit,
        Poll,
        Queue,
    }

    static mut MODE: Mode = Mode::Uninit;
    static mut TXQ: crate::devices::intq::Intq = crate::devices::intq::Intq::EMPTY;

    unsafe fn init_poll() {
        unsafe {
            debug_assert!(MODE == Mode::Uninit);
            outb(IER_REG, 0);
            outb(FCR_REG, 0);
            set_serial(115200);
            outb(MCR_REG, MCR_OUT2);
            intq_init(&raw mut TXQ);
            MODE = Mode::Poll;
        }
    }

    pub fn serial_init_queue() {
        unsafe {
            if MODE == Mode::Uninit {
                init_poll();
            }
            debug_assert!(MODE == Mode::Poll);

            intr_register_ext(0x20 + 4, serial_interrupt, c"serial".as_ptr().cast());
            MODE = Mode::Queue;
            let old_level = intr_disable();
            write_ier();
            intr_set_level(old_level);
        }
    }

    pub fn serial_putc(byte: u8) {
        let old_level = intr_disable();

        unsafe {
            let mode = *core::ptr::addr_of!(MODE);
            if mode != Mode::Queue {
                if mode == Mode::Uninit {
                    init_poll();
                }
                putc_poll(byte);
            } else {
                if old_level == IntrLevel::Off && intq_full(&raw const TXQ) {
                    putc_poll(intq_getc(&raw mut TXQ));
                }

                intq_putc(&raw mut TXQ, byte);
                write_ier();
            }
        }

        intr_set_level(old_level);
    }

    pub fn serial_flush() {
        let old_level = intr_disable();
        unsafe {
            while !intq_empty(&raw const TXQ) {
                putc_poll(intq_getc(&raw mut TXQ));
            }
        }
        intr_set_level(old_level);
    }

    pub fn serial_notify() {
        unsafe {
            debug_assert!(intr_get_level() == IntrLevel::Off);
            if MODE == Mode::Queue {
                write_ier();
            }
        }
    }

    unsafe fn set_serial(bps: i32) {
        unsafe {
            let base_rate: i32 = 1843200 / 16;
            let divisor: u16 = (base_rate / bps) as u16;

            debug_assert!((300..=115200).contains(&bps));

            outb(LCR_REG, LCR_N81 | LCR_DLAB);
            outb(LS_REG, (divisor & 0xff) as u8);
            outb(MS_REG, (divisor >> 8) as u8);
            outb(LCR_REG, LCR_N81);
        }
    }

    unsafe fn putc_poll(byte: u8) {
        unsafe {
            debug_assert!(intr_get_level() == IntrLevel::Off);
            while inb(LSR_REG) & LSR_THRE == 0 {
                continue;
            }
            outb(THR_REG, byte);
        }
    }

    unsafe fn write_ier() {
        unsafe {
            let mut ier: u8 = 0;

            debug_assert!(intr_get_level() == IntrLevel::Off);

            if !intq_empty(&raw const TXQ) {
                ier |= IER_XMIT;
            }

            if !input_full() {
                ier |= IER_RECV;
            }

            outb(IER_REG, ier);
        }
    }

    extern "C" fn serial_interrupt(_f: *mut crate::threads::interrupt::IntrFrame) {
        unsafe {
            inb(IIR_REG);

            while !input_full() && inb(LSR_REG) & LSR_DR != 0 {
                input_putc(inb(RBR_REG));
            }

            while !intq_empty(&raw const TXQ) && inb(LSR_REG) & LSR_THRE != 0 {
                outb(THR_REG, intq_getc(&raw mut TXQ));
            }

            write_ier();
        }
    }
}

/* ========================================================================= */
/*                                 aarch64                                   */
/* ========================================================================= */

#[cfg(target_arch = "aarch64")]
mod arch {
    use crate::devices::input::{input_full, input_putc};
    use crate::devices::intq::{intq_empty, intq_full, intq_getc, intq_init, intq_putc};
    use crate::intrinsic::{mmio_read32, mmio_write32};
    use crate::threads::interrupt::{
        IntrLevel, intr_disable, intr_get_level, intr_register_ext, intr_set_level,
    };
    use crate::threads::loader::{IRQ_UART0, PL011_PHYS};
    use crate::threads::vaddr::ptov;

    /* PL011 register offsets. */
    const UART_DR: u64 = 0x00;
    const UART_FR: u64 = 0x18;
    const UART_LCR_H: u64 = 0x2c;
    const UART_CR: u64 = 0x30;
    const UART_IMSC: u64 = 0x38;
    const UART_ICR: u64 = 0x44;

    /* Flag Register bits. */
    const FR_RXFE: u32 = 1 << 4; /* RX FIFO empty */
    const FR_TXFF: u32 = 1 << 5; /* TX FIFO full */

    /* Interrupt Mask bits. */
    const INT_RXIM: u32 = 1 << 4;
    const INT_TXIM: u32 = 1 << 5;

    #[derive(PartialEq, Clone, Copy)]
    enum Mode {
        Uninit,
        Poll,
        Queue,
    }

    static mut MODE: Mode = Mode::Uninit;
    static mut TXQ: crate::devices::intq::Intq = crate::devices::intq::Intq::EMPTY;

    #[inline]
    fn uart_base() -> u64 {
        ptov(PL011_PHYS)
    }

    unsafe fn init_poll() {
        unsafe {
            debug_assert!(MODE == Mode::Uninit);
            let base = uart_base();
            mmio_write32(base + UART_CR, 0); /* Disable UART */
            mmio_write32(base + UART_IMSC, 0); /* Mask all interrupts */
            mmio_write32(base + UART_ICR, 0x7ff); /* Clear pending interrupts */
            mmio_write32(base + UART_LCR_H, 0x60); /* 8N1, FIFO disabled */
            mmio_write32(base + UART_CR, 0x301); /* UARTEN | TXE | RXE */
            intq_init(&raw mut TXQ);
            MODE = Mode::Poll;
        }
    }

    pub fn serial_init_queue() {
        unsafe {
            if MODE == Mode::Uninit {
                init_poll();
            }
            debug_assert!(MODE == Mode::Poll);

            intr_register_ext(IRQ_UART0 as u8, serial_interrupt, c"pl011".as_ptr().cast());
            MODE = Mode::Queue;
            let old_level = intr_disable();
            write_imsc();
            intr_set_level(old_level);
        }
    }

    pub fn serial_putc(byte: u8) {
        let old_level = intr_disable();

        unsafe {
            let mode = *core::ptr::addr_of!(MODE);
            if mode != Mode::Queue {
                if mode == Mode::Uninit {
                    init_poll();
                }
                putc_poll(byte);
            } else {
                let base = uart_base();
                /* Fast path: if queue is empty and TX register can accept a byte
                immediately, write it directly so TX never stalls on edge IRQs. */
                if intq_empty(&raw const TXQ) && (mmio_read32(base + UART_FR) & FR_TXFF) == 0 {
                    mmio_write32(base + UART_DR, byte as u32);
                } else {
                    if old_level == IntrLevel::Off && intq_full(&raw const TXQ) {
                        putc_poll(intq_getc(&raw mut TXQ));
                    }
                    intq_putc(&raw mut TXQ, byte);
                    write_imsc();
                }
            }
        }

        intr_set_level(old_level);
    }

    pub fn serial_flush() {
        let old_level = intr_disable();
        unsafe {
            while !intq_empty(&raw const TXQ) {
                putc_poll(intq_getc(&raw mut TXQ));
            }
        }
        intr_set_level(old_level);
    }

    pub fn serial_notify() {
        unsafe {
            debug_assert!(intr_get_level() == IntrLevel::Off);
            if MODE == Mode::Queue {
                write_imsc();
            }
        }
    }

    unsafe fn putc_poll(byte: u8) {
        unsafe {
            debug_assert!(intr_get_level() == IntrLevel::Off);
            let base = uart_base();
            while (mmio_read32(base + UART_FR) & FR_TXFF) != 0 {
                core::hint::spin_loop();
            }
            mmio_write32(base + UART_DR, byte as u32);
        }
    }

    unsafe fn write_imsc() {
        unsafe {
            debug_assert!(intr_get_level() == IntrLevel::Off);
            let mut mask = 0u32;
            if !intq_empty(&raw const TXQ) {
                mask |= INT_TXIM;
            }
            if !input_full() {
                mask |= INT_RXIM;
            }
            mmio_write32(uart_base() + UART_IMSC, mask);
        }
    }

    extern "C" fn serial_interrupt(_f: *mut crate::threads::interrupt::IntrFrame) {
        unsafe {
            let base = uart_base();

            while !input_full() && (mmio_read32(base + UART_FR) & FR_RXFE) == 0 {
                let ch = (mmio_read32(base + UART_DR) & 0xff) as u8;
                input_putc(ch);
            }

            while !intq_empty(&raw const TXQ) && (mmio_read32(base + UART_FR) & FR_TXFF) == 0 {
                mmio_write32(base + UART_DR, intq_getc(&raw mut TXQ) as u32);
            }

            mmio_write32(base + UART_ICR, INT_RXIM | INT_TXIM);
            write_imsc();
        }
    }
}

pub use arch::*;

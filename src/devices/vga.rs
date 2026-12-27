//! VGA text screen support (`x86_64`) and no-op stub (`aarch64`).

#[cfg(target_arch = "x86_64")]
mod arch {
    use crate::intrinsic::{inb, outb, outw};
    use crate::lib::string::memmove;
    use crate::threads::interrupt::{intr_disable, intr_set_level};
    use crate::threads::vaddr::ptov;

    const COL_CNT: usize = 80;
    const ROW_CNT: usize = 25;
    const GRAY_ON_BLACK: u8 = 0x07;

    static mut CX: usize = 0;
    static mut CY: usize = 0;
    static mut INITED: bool = false;
    static mut FB: *mut [[u8; 2]; COL_CNT] = core::ptr::null_mut();

    unsafe fn init() {
        unsafe {
            if !INITED {
                FB = ptov(0xb8000) as *mut [[u8; 2]; COL_CNT];
                let (x, y) = find_cursor();
                CX = x;
                CY = y;
                INITED = true;
            }
        }
    }

    pub fn vga_putc(c: u8) {
        let old_level = intr_disable();

        unsafe {
            init();

            match c {
                b'\n' => newline(),
                0x0c => cls(),
                0x08 => {
                    if CX > 0 {
                        CX -= 1;
                    }
                }
                b'\r' => CX = 0,
                b'\t' => {
                    CX = (CX + 1 + 7) & !7;
                    if CX >= COL_CNT {
                        newline();
                    }
                }
                _ => {
                    (*FB.add(CY))[CX][0] = c;
                    (*FB.add(CY))[CX][1] = GRAY_ON_BLACK;
                    CX += 1;
                    if CX >= COL_CNT {
                        newline();
                    }
                }
            }

            move_cursor();
        }

        intr_set_level(old_level);
    }

    unsafe fn cls() {
        unsafe {
            for y in 0..ROW_CNT {
                clear_row(y);
            }
            CX = 0;
            CY = 0;
            move_cursor();
        }
    }

    unsafe fn clear_row(y: usize) {
        unsafe {
            for x in 0..COL_CNT {
                (*FB.add(y))[x][0] = b' ';
                (*FB.add(y))[x][1] = GRAY_ON_BLACK;
            }
        }
    }

    unsafe fn newline() {
        unsafe {
            CX = 0;
            CY += 1;
            if CY >= ROW_CNT {
                CY = ROW_CNT - 1;
                memmove(
                    FB as *mut u8,
                    FB.add(1) as *const u8,
                    core::mem::size_of::<[[u8; 2]; COL_CNT]>() * (ROW_CNT - 1),
                );
                clear_row(ROW_CNT - 1);
            }
        }
    }

    unsafe fn move_cursor() {
        unsafe {
            let cp = (CX + COL_CNT * CY) as u16;
            outw(0x3d4, 0x0e | ((cp >> 8) & 0xff) as u16);
            outw(0x3d4, 0x0f | ((cp << 8) & 0xff00));
        }
    }

    unsafe fn find_cursor() -> (usize, usize) {
        unsafe {
            let mut cp: u16;

            outb(0x3d4, 0x0e);
            cp = (inb(0x3d5) as u16) << 8;

            outb(0x3d4, 0x0f);
            cp |= inb(0x3d5) as u16;

            (cp as usize % COL_CNT, cp as usize / COL_CNT)
        }
    }
}

#[cfg(target_arch = "aarch64")]
mod arch {
    /// QEMU `virt` uses PL011 serial as its console; VGA is a no-op.
    #[inline]
    pub fn vga_putc(_c: u8) {}
}

pub use arch::*;

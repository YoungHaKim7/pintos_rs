//! PS/2 keyboard driver (`x86_64`) and stub (`aarch64`).

#[cfg(target_arch = "x86_64")]
mod arch {
    use crate::{
        intrinsic::inb,
        lib::string::strlen,
        printf,
        threads::interrupt::{IntrFrame, intr_register_ext},
    };

    const DATA_REG: u16 = 0x60;

    static mut LEFT_SHIFT: bool = false;
    static mut RIGHT_SHIFT: bool = false;
    static mut LEFT_ALT: bool = false;
    static mut RIGHT_ALT: bool = false;
    static mut LEFT_CTRL: bool = false;
    static mut RIGHT_CTRL: bool = false;
    static mut CAPS_LOCK: bool = false;
    static mut KEY_CNT: i64 = 0;

    pub fn kbd_init() {
        unsafe { intr_register_ext(0x21, keyboard_interrupt, c"8042 Keyboard".as_ptr().cast()) };
    }

    pub fn kbd_print_stats() {
        printf!("Keyboard: %lld keys pressed\n", unsafe {
            *core::ptr::addr_of!(KEY_CNT)
        });
    }

    #[repr(C)]
    struct Keymap {
        first_scancode: u8,
        chars: *const u8,
    }

    unsafe impl Sync for Keymap {}

    static INVARIANT_KEYMAP: [Keymap; 9] = [
        Keymap {
            first_scancode: 0x01,
            chars: c"\x1b".as_ptr().cast(),
        },
        Keymap {
            first_scancode: 0x0e,
            chars: c"\x08".as_ptr().cast(),
        },
        Keymap {
            first_scancode: 0x0f,
            chars: c"\tQWERTYUIOP".as_ptr().cast(),
        },
        Keymap {
            first_scancode: 0x1c,
            chars: c"\r".as_ptr().cast(),
        },
        Keymap {
            first_scancode: 0x1e,
            chars: c"ASDFGHJKL".as_ptr().cast(),
        },
        Keymap {
            first_scancode: 0x2c,
            chars: c"ZXCVBNM".as_ptr().cast(),
        },
        Keymap {
            first_scancode: 0x37,
            chars: c"*".as_ptr().cast(),
        },
        Keymap {
            first_scancode: 0x39,
            chars: c" ".as_ptr().cast(),
        },
        Keymap {
            first_scancode: 0x00,
            chars: core::ptr::null(),
        },
    ];

    static UNSHIFTED_KEYMAP: [Keymap; 6] = [
        Keymap {
            first_scancode: 0x02,
            chars: c"1234567890-=".as_ptr().cast(),
        },
        Keymap {
            first_scancode: 0x1a,
            chars: c"[]".as_ptr().cast(),
        },
        Keymap {
            first_scancode: 0x27,
            chars: c";'`".as_ptr().cast(),
        },
        Keymap {
            first_scancode: 0x2b,
            chars: c"\\".as_ptr().cast(),
        },
        Keymap {
            first_scancode: 0x33,
            chars: c",./".as_ptr().cast(),
        },
        Keymap {
            first_scancode: 0x00,
            chars: core::ptr::null(),
        },
    ];

    static SHIFTED_KEYMAP: [Keymap; 6] = [
        Keymap {
            first_scancode: 0x02,
            chars: c"!@#$%^&*()_+".as_ptr().cast(),
        },
        Keymap {
            first_scancode: 0x1a,
            chars: c"{}".as_ptr().cast(),
        },
        Keymap {
            first_scancode: 0x27,
            chars: c":\"~".as_ptr().cast(),
        },
        Keymap {
            first_scancode: 0x2b,
            chars: c"|".as_ptr().cast(),
        },
        Keymap {
            first_scancode: 0x33,
            chars: c"<>?".as_ptr().cast(),
        },
        Keymap {
            first_scancode: 0x00,
            chars: core::ptr::null(),
        },
    ];

    extern "C" fn keyboard_interrupt(_args: *mut IntrFrame) {
        unsafe {
            let shift = *core::ptr::addr_of!(LEFT_SHIFT) || *core::ptr::addr_of!(RIGHT_SHIFT);
            let alt = *core::ptr::addr_of!(LEFT_ALT) || *core::ptr::addr_of!(RIGHT_ALT);
            let ctrl = *core::ptr::addr_of!(LEFT_CTRL) || *core::ptr::addr_of!(RIGHT_CTRL);

            let mut c: u8 = 0;

            let mut code = inb(DATA_REG) as u32;
            if code == 0xe0 {
                code = (code << 8) | inb(DATA_REG) as u32;
            }

            let release = (code & 0x80) != 0;
            code &= !0x80u32;

            if code == 0x3a {
                if !release {
                    let caps_lock = core::ptr::addr_of_mut!(CAPS_LOCK);
                    *caps_lock = !*caps_lock;
                }
            } else if map_key(&INVARIANT_KEYMAP, code, &mut c)
                || (!shift && map_key(&UNSHIFTED_KEYMAP, code, &mut c))
                || (shift && map_key(&SHIFTED_KEYMAP, code, &mut c))
            {
                if !release {
                    if ctrl && (0x40..0x60).contains(&c) {
                        c -= 0x40;
                    } else if shift == *core::ptr::addr_of!(CAPS_LOCK) {
                        c = c.to_ascii_lowercase();
                    }

                    if alt {
                        c = c.wrapping_add(0x80);
                    }

                    if !crate::devices::input::input_full() {
                        *core::ptr::addr_of_mut!(KEY_CNT) += 1;
                        crate::devices::input::input_putc(c);
                    }
                }
            } else {
                type ShiftKey = (u32, *mut bool);

                let shift_keys: [ShiftKey; 6] = [
                    (0x2a, core::ptr::addr_of_mut!(LEFT_SHIFT)),
                    (0x36, core::ptr::addr_of_mut!(RIGHT_SHIFT)),
                    (0x38, core::ptr::addr_of_mut!(LEFT_ALT)),
                    (0xe038, core::ptr::addr_of_mut!(RIGHT_ALT)),
                    (0x1d, core::ptr::addr_of_mut!(LEFT_CTRL)),
                    (0xe01d, core::ptr::addr_of_mut!(RIGHT_CTRL)),
                ];

                for key in shift_keys {
                    if key.0 == code {
                        *key.1 = !release;
                        break;
                    }
                }
            }
        }
    }

    fn map_key(k: &[Keymap], scancode: u32, c: &mut u8) -> bool {
        for km in k {
            if km.first_scancode == 0 {
                break;
            }
            let first = km.first_scancode as u32;
            if scancode >= first && scancode < first + unsafe { strlen(km.chars) } as u32 {
                *c = unsafe { *km.chars.add((scancode - first) as usize) };
                return true;
            }
        }

        false
    }
}

#[cfg(target_arch = "aarch64")]
mod arch {
    use crate::printf;

    /// QEMU `virt` has no PS/2 8042 keyboard (console input arrives via PL011 UART).
    pub fn kbd_init() {}

    pub fn kbd_print_stats() {
        printf!("Keyboard: %lld keys pressed\n", 0i64);
    }
}

pub use arch::*;

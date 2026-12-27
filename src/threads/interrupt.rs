//! Interrupt control, interrupt controller setup, and dispatch for both
//! `x86_64` (IDT + 8259A PIC) and `aarch64` (VBAR_EL1 + GICv2).

/* Interrupts on or off? (C's `enum intr_level`.) */
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntrLevel {
    Off, /* Interrupts disabled. */
    On,  /* Interrupts enabled. */
}

/* ========================================================================= */
/*                                  x86_64                                   */
/* ========================================================================= */

#[cfg(target_arch = "x86_64")]
mod arch {
    use super::IntrLevel;
    use crate::{
        intrinsic::{DescPtr, cli, lidt, ltr, outb, rcr2, read_eflags, sti},
        lib::stdio::Arg,
        threads::loader::{SEL_KCSEG, SEL_KDSEG, SEL_TSS, SEL_UCSEG, SEL_UDSEG},
    };

    const INTR_CNT: usize = 256;
    const FLAG_IF: u64 = 1 << 9;
    const FLAG_MBS: u64 = 0x2;

    #[repr(C, packed)]
    #[derive(Clone, Copy)]
    pub struct GpRegisters {
        pub r15: u64,
        pub r14: u64,
        pub r13: u64,
        pub r12: u64,
        pub r11: u64,
        pub r10: u64,
        pub r9: u64,
        pub r8: u64,
        pub rsi: u64,
        pub rdi: u64,
        pub rbp: u64,
        pub rdx: u64,
        pub rcx: u64,
        pub rbx: u64,
        pub rax: u64,
    }

    #[repr(C, packed)]
    #[allow(non_snake_case)]
    #[derive(Clone, Copy)]
    pub struct IntrFrame {
        pub R: GpRegisters,
        pub es: u16,
        pub __pad1: u16,
        pub __pad2: u32,
        pub ds: u16,
        pub __pad3: u16,
        pub __pad4: u32,
        pub vec_no: u64,
        pub error_code: u64,
        pub rip: u64,
        pub cs: u16,
        pub __pad5: u16,
        pub __pad6: u32,
        pub eflags: u64,
        pub rsp: u64,
        pub ss: u16,
        pub __pad7: u16,
        pub __pad8: u32,
    }

    impl IntrFrame {
        #[inline]
        pub fn syscall_nr(&self) -> u64 {
            self.R.rax
        }
        #[inline]
        pub fn arg0(&self) -> u64 {
            self.R.rdi
        }
        #[inline]
        pub fn arg1(&self) -> u64 {
            self.R.rsi
        }
        #[inline]
        pub fn arg2(&self) -> u64 {
            self.R.rdx
        }
        #[inline]
        pub fn set_ret(&mut self, val: u64) {
            self.R.rax = val;
        }
        #[inline]
        pub fn set_pc(&mut self, pc: u64) {
            self.rip = pc;
        }
        #[inline]
        pub fn set_sp(&mut self, sp: u64) {
            self.rsp = sp;
        }
        #[inline]
        pub fn set_entry_args(&mut self, argc: u64, argv: u64) {
            self.R.rdi = argc;
            self.R.rsi = argv;
        }
        #[inline]
        pub fn init_kernel_thread(&mut self, entry: u64, func: u64, aux: u64) {
            self.rip = entry;
            self.R.rdi = func;
            self.R.rsi = aux;
            self.ds = SEL_KDSEG;
            self.es = SEL_KDSEG;
            self.ss = SEL_KDSEG;
            self.cs = SEL_KCSEG;
            self.eflags = FLAG_IF;
        }
        #[inline]
        pub fn init_user_mode(&mut self) {
            self.ds = SEL_UDSEG;
            self.es = SEL_UDSEG;
            self.ss = SEL_UDSEG;
            self.cs = SEL_UCSEG;
            self.eflags = FLAG_IF | FLAG_MBS;
        }
    }

    pub type IntrHandlerFunc = extern "C" fn(frame: *mut IntrFrame);

    #[repr(C, packed)]
    #[derive(Clone, Copy)]
    pub struct Gate {
        w: [u64; 2],
    }

    impl Gate {
        pub const ZERO: Gate = Gate { w: [0; 2] };
    }

    static mut IDT: [Gate; INTR_CNT] = [Gate::ZERO; INTR_CNT];

    static mut IDT_DESC: DescPtr = DescPtr {
        size: (INTR_CNT * core::mem::size_of::<Gate>() - 1) as u16,
        address: 0,
    };

    unsafe extern "C" {
        #[link_name = "intr_stubs"]
        static INTR_STUBS: [*mut u8; INTR_CNT];
    }

    unsafe fn make_gate(g: *mut Gate, function: *mut u8, d: u64, t: u64) {
        let f = function as u64;

        crate::ASSERT!(!function.is_null());
        crate::ASSERT!(d <= 3);
        crate::ASSERT!(t <= 15);

        unsafe {
            *g = Gate {
                w: [
                    (f & 0xffff)
                        | ((SEL_KCSEG as u64) << 16)
                        | (t << 40)
                        | (d << 45)
                        | (1u64 << 47)
                        | (((f >> 16) & 0xffff) << 48),
                    (f >> 32) & 0xffff_ffff,
                ],
            };
        }
    }

    unsafe fn make_intr_gate(g: *mut Gate, function: *mut u8, dpl: u64) {
        unsafe { make_gate(g, function, dpl, 14) }
    }

    unsafe fn make_trap_gate(g: *mut Gate, function: *mut u8, dpl: u64) {
        unsafe { make_gate(g, function, dpl, 15) }
    }

    static mut INTR_HANDLERS: [Option<IntrHandlerFunc>; INTR_CNT] = [None; INTR_CNT];
    static mut INTR_NAMES: [*const u8; INTR_CNT] = [core::ptr::null(); INTR_CNT];
    static mut IN_EXTERNAL_INTR: bool = false;
    static mut YIELD_ON_RETURN: bool = false;

    #[inline]
    pub fn intr_get_level() -> IntrLevel {
        if unsafe { read_eflags() } & FLAG_IF != 0 {
            IntrLevel::On
        } else {
            IntrLevel::Off
        }
    }

    #[inline]
    pub fn intr_set_level(level: IntrLevel) -> IntrLevel {
        if level == IntrLevel::On {
            intr_enable()
        } else {
            intr_disable()
        }
    }

    #[inline]
    pub fn intr_enable() -> IntrLevel {
        let old_level = intr_get_level();
        crate::ASSERT!(!intr_context());
        unsafe { sti() };
        old_level
    }

    #[inline]
    pub fn intr_disable() -> IntrLevel {
        let old_level = intr_get_level();
        unsafe { cli() };
        old_level
    }

    pub unsafe fn intr_init() {
        unsafe {
            pic_init();

            for i in 0..INTR_CNT {
                make_intr_gate(&raw mut IDT[i], INTR_STUBS[i], 0);
                INTR_NAMES[i] = c"unknown".as_ptr().cast();
            }

            ltr(SEL_TSS);

            IDT_DESC.address = core::ptr::addr_of_mut!(IDT) as u64;
            lidt(core::ptr::addr_of!(IDT_DESC));

            INTR_NAMES[0] = c"#DE Divide Error".as_ptr().cast();
            INTR_NAMES[1] = c"#DB Debug Exception".as_ptr().cast();
            INTR_NAMES[2] = c"NMI Interrupt".as_ptr().cast();
            INTR_NAMES[3] = c"#BP Breakpoint Exception".as_ptr().cast();
            INTR_NAMES[4] = c"#OF Overflow Exception".as_ptr().cast();
            INTR_NAMES[5] = c"#BR BOUND Range Exceeded Exception".as_ptr().cast();
            INTR_NAMES[6] = c"#UD Invalid Opcode Exception".as_ptr().cast();
            INTR_NAMES[7] = c"#NM Device Not Available Exception".as_ptr().cast();
            INTR_NAMES[8] = c"#DF Double Fault Exception".as_ptr().cast();
            INTR_NAMES[9] = c"Coprocessor Segment Overrun".as_ptr().cast();
            INTR_NAMES[10] = c"#TS Invalid TSS Exception".as_ptr().cast();
            INTR_NAMES[11] = c"#NP Segment Not Present".as_ptr().cast();
            INTR_NAMES[12] = c"#SS Stack Fault Exception".as_ptr().cast();
            INTR_NAMES[13] = c"#GP General Protection Exception".as_ptr().cast();
            INTR_NAMES[14] = c"#PF Page-Fault Exception".as_ptr().cast();
            INTR_NAMES[16] = c"#MF x87 FPU Floating-Point Error".as_ptr().cast();
            INTR_NAMES[17] = c"#AC Alignment Check Exception".as_ptr().cast();
            INTR_NAMES[18] = c"#MC Machine-Check Exception".as_ptr().cast();
            INTR_NAMES[19] = c"#XF SIMD Floating-Point Exception".as_ptr().cast();
        }
    }

    unsafe fn register_handler(
        vec_no: u8,
        dpl: i32,
        level: IntrLevel,
        handler: IntrHandlerFunc,
        name: *const u8,
    ) {
        unsafe {
            crate::ASSERT!(INTR_HANDLERS[vec_no as usize].is_none());
            if level == IntrLevel::On {
                make_trap_gate(
                    &raw mut IDT[vec_no as usize],
                    INTR_STUBS[vec_no as usize],
                    dpl as u64,
                );
            } else {
                make_intr_gate(
                    &raw mut IDT[vec_no as usize],
                    INTR_STUBS[vec_no as usize],
                    dpl as u64,
                );
            }
            INTR_HANDLERS[vec_no as usize] = Some(handler);
            INTR_NAMES[vec_no as usize] = name;
        }
    }

    pub unsafe fn intr_register_ext(vec_no: u8, handler: IntrHandlerFunc, name: *const u8) {
        unsafe {
            crate::ASSERT!((0x20..=0x2f).contains(&vec_no));
            register_handler(vec_no, 0, IntrLevel::Off, handler, name);
        }
    }

    pub unsafe fn intr_register_int(
        vec_no: u8,
        dpl: i32,
        level: IntrLevel,
        handler: IntrHandlerFunc,
        name: *const u8,
    ) {
        unsafe {
            crate::ASSERT!((vec_no as i32) < 0x20 || (vec_no as i32) > 0x2f);
            register_handler(vec_no, dpl, level, handler, name);
        }
    }

    #[inline]
    pub fn intr_context() -> bool {
        unsafe { IN_EXTERNAL_INTR }
    }

    pub unsafe fn intr_yield_on_return() {
        crate::ASSERT!(intr_context());
        unsafe {
            YIELD_ON_RETURN = true;
        }
    }

    unsafe fn pic_init() {
        unsafe {
            outb(0x21, 0xff);
            outb(0xa1, 0xff);

            outb(0x20, 0x11);
            outb(0x21, 0x20);
            outb(0x21, 0x04);
            outb(0x21, 0x01);

            outb(0xa0, 0x11);
            outb(0xa1, 0x28);
            outb(0xa1, 0x02);
            outb(0xa1, 0x01);

            outb(0x21, 0x00);
            outb(0xa1, 0x00);
        }
    }

    unsafe fn pic_end_of_interrupt(irq: i32) {
        crate::ASSERT!((0x20..0x30).contains(&irq));

        unsafe {
            outb(0x20, 0x20);
            if irq >= 0x28 {
                outb(0xa0, 0x20);
            }
        }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn intr_handler(frame: *mut IntrFrame) {
        unsafe {
            let external = (*frame).vec_no >= 0x20 && (*frame).vec_no < 0x30;
            if external {
                crate::ASSERT!(intr_get_level() == IntrLevel::Off);
                crate::ASSERT!(!intr_context());

                IN_EXTERNAL_INTR = true;
                YIELD_ON_RETURN = false;
            }

            let handler = INTR_HANDLERS[(*frame).vec_no as usize];
            if let Some(handler) = handler {
                handler(frame);
            } else if (*frame).vec_no == 0x27 || (*frame).vec_no == 0x2f {
                /* Spurious PIC IRQ. */
            } else {
                intr_dump_frame(frame);
                crate::PANIC!("Unexpected interrupt");
            }

            if external {
                crate::ASSERT!(intr_get_level() == IntrLevel::Off);
                crate::ASSERT!(intr_context());

                IN_EXTERNAL_INTR = false;
                pic_end_of_interrupt((*frame).vec_no as i32);

                if YIELD_ON_RETURN {
                    crate::threads::thread::thread_yield();
                }
            }
        }
    }

    pub unsafe fn intr_dump_frame(f: *const IntrFrame) {
        unsafe {
            let f = &*f;
            let cr2 = rcr2();
            crate::printf!(
                "Interrupt %#04llx (%s) at rip=%llx\n",
                f.vec_no,
                Arg::Raw(INTR_NAMES[f.vec_no as usize]),
                f.rip
            );
            crate::printf!(" cr2=%016llx error=%16llx\n", cr2, f.error_code);
            crate::printf!(
                "rax %016llx rbx %016llx rcx %016llx rdx %016llx\n",
                f.R.rax,
                f.R.rbx,
                f.R.rcx,
                f.R.rdx
            );
            crate::printf!(
                "rsp %016llx rbp %016llx rsi %016llx rdi %016llx\n",
                f.rsp,
                f.R.rbp,
                f.R.rsi,
                f.R.rdi
            );
            crate::printf!(
                "rip %016llx r8 %016llx  r9 %016llx r10 %016llx\n",
                f.rip,
                f.R.r8,
                f.R.r9,
                f.R.r10
            );
            crate::printf!(
                "r11 %016llx r12 %016llx r13 %016llx r14 %016llx\n",
                f.R.r11,
                f.R.r12,
                f.R.r13,
                f.R.r14
            );
            crate::printf!("r15 %016llx rflags %08llx\n", f.R.r15, f.eflags);
            crate::printf!(
                "es: %04x ds: %04x cs: %04x ss: %04x\n",
                f.es,
                f.ds,
                f.cs,
                f.ss
            );
        }
    }

    pub unsafe fn intr_name(vec: u8) -> *const u8 {
        unsafe { INTR_NAMES[vec as usize] }
    }
}

/* ========================================================================= */
/*                                 aarch64                                   */
/* ========================================================================= */

#[cfg(target_arch = "aarch64")]
mod arch {
    use super::IntrLevel;
    use crate::{
        intrinsic::{cli, mmio_read32, mmio_write8, mmio_write32, read_daif, sti, write_vbar_el1},
        threads::{
            loader::{GICC_PHYS, GICD_PHYS},
            vaddr::ptov,
        },
    };

    const INTR_CNT: usize = 256;

    /* DAIF.I bit (bit 7): 1 = IRQ masked (Off), 0 = IRQ enabled (On). */
    const DAIF_I: u64 = 1 << 7;

    /* SPSR_EL1 values. */
    const SPSR_EL1H_IRQ_ON: u64 = 0x5; /* M=EL1h, DAIF=0 */
    const SPSR_EL0T_IRQ_ON: u64 = 0x0; /* M=EL0t, DAIF=0 */

    /* GICv2 Distributor register offsets. */
    const GICD_CTLR: u64 = 0x000;
    const GICD_TYPER: u64 = 0x004;
    const GICD_ISENABLER: u64 = 0x100;
    const GICD_ICENABLER: u64 = 0x180;
    const GICD_ICPENDR: u64 = 0x280;
    const GICD_IPRIORITYR: u64 = 0x400;
    const GICD_ITARGETSR: u64 = 0x800;

    /* GICv2 CPU Interface register offsets. */
    const GICC_CTLR: u64 = 0x000;
    const GICC_PMR: u64 = 0x004;
    const GICC_IAR: u64 = 0x00c;
    const GICC_EOIR: u64 = 0x010;

    /// AArch64 interrupt / exception frame (304 bytes, 16-byte aligned).
    /// Layout MUST match `asm/aarch64/vectors.S` exactly.
    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct IntrFrame {
        pub x: [u64; 31], /* x0..x30 (offsets 0..248) */
        pub sp: u64,      /* saved SP_EL0 (EL0) or kernel SP (EL1) (offset 248) */
        pub elr: u64,     /* ELR_EL1 (return PC) (offset 256) */
        pub spsr: u64,    /* SPSR_EL1 (saved PSTATE) (offset 264) */
        pub esr: u64,     /* ESR_EL1 (exception syndrome) (offset 272) */
        pub far: u64,     /* FAR_EL1 (fault address) (offset 280) */
        pub vec_no: u64,  /* vector slot or GIC INTID (offset 288) */
        pub _pad: u64,    /* pad to 304 bytes (16-byte aligned) */
    }

    const _: () = assert!(core::mem::size_of::<IntrFrame>() == 304);

    impl IntrFrame {
        #[inline]
        pub fn syscall_nr(&self) -> u64 {
            self.x[8]
        }
        #[inline]
        pub fn arg0(&self) -> u64 {
            self.x[0]
        }
        #[inline]
        pub fn arg1(&self) -> u64 {
            self.x[1]
        }
        #[inline]
        pub fn arg2(&self) -> u64 {
            self.x[2]
        }
        #[inline]
        pub fn set_ret(&mut self, val: u64) {
            self.x[0] = val;
        }
        #[inline]
        pub fn set_pc(&mut self, pc: u64) {
            self.elr = pc;
        }
        #[inline]
        pub fn set_sp(&mut self, sp: u64) {
            self.sp = sp;
        }
        #[inline]
        pub fn set_entry_args(&mut self, argc: u64, argv: u64) {
            self.x[0] = argc;
            self.x[1] = argv;
        }
        #[inline]
        pub fn init_kernel_thread(&mut self, entry: u64, func: u64, aux: u64) {
            self.elr = entry;
            self.x[0] = func;
            self.x[1] = aux;
            self.spsr = SPSR_EL1H_IRQ_ON;
        }
        #[inline]
        pub fn init_user_mode(&mut self) {
            self.spsr = SPSR_EL0T_IRQ_ON;
        }
        #[inline]
        pub fn is_user_mode(&self) -> bool {
            (self.spsr & 0xf) == 0
        }
    }

    pub type IntrHandlerFunc = extern "C" fn(frame: *mut IntrFrame);

    static mut INTR_HANDLERS: [Option<IntrHandlerFunc>; INTR_CNT] = [None; INTR_CNT];
    static mut INTR_NAMES: [*const u8; INTR_CNT] = [core::ptr::null(); INTR_CNT];
    static mut IN_EXTERNAL_INTR: bool = false;
    static mut YIELD_ON_RETURN: bool = false;

    unsafe extern "C" {
        static exception_vector_table: u8;
    }

    #[inline]
    fn gicd_base() -> u64 {
        ptov(GICD_PHYS)
    }

    #[inline]
    fn gicc_base() -> u64 {
        ptov(GICC_PHYS)
    }

    #[inline]
    pub fn intr_get_level() -> IntrLevel {
        if unsafe { read_daif() } & DAIF_I == 0 {
            IntrLevel::On
        } else {
            IntrLevel::Off
        }
    }

    #[inline]
    pub fn intr_set_level(level: IntrLevel) -> IntrLevel {
        if level == IntrLevel::On {
            intr_enable()
        } else {
            intr_disable()
        }
    }

    #[inline]
    pub fn intr_enable() -> IntrLevel {
        let old_level = intr_get_level();
        crate::ASSERT!(!intr_context());
        unsafe { sti() };
        old_level
    }

    #[inline]
    pub fn intr_disable() -> IntrLevel {
        let old_level = intr_get_level();
        unsafe { cli() };
        old_level
    }

    unsafe fn gic_init() {
        unsafe {
            let gicd = gicd_base();
            let gicc = gicc_base();

            /* Disable distributor while configuring. */
            mmio_write32(gicd + GICD_CTLR, 0);

            let typer = mmio_read32(gicd + GICD_TYPER);
            let max_lines = (((typer & 0x1f) + 1) * 32).min(INTR_CNT as u32);

            /* Disable and clear pending for all interrupts. */
            let mut i = 0u32;
            while i < max_lines {
                mmio_write32(gicd + GICD_ICENABLER + ((i / 32) as u64) * 4, 0xffff_ffff);
                mmio_write32(gicd + GICD_ICPENDR + ((i / 32) as u64) * 4, 0xffff_ffff);
                i += 32;
            }

            /* Set default priority (0xA0) for all interrupts and route all SPIs to CPU 0. */
            for irq in 0..max_lines {
                mmio_write8(gicd + GICD_IPRIORITYR + irq as u64, 0xa0);
                if irq >= 32 {
                    mmio_write8(gicd + GICD_ITARGETSR + irq as u64, 0x01);
                }
            }

            /* Enable distributor. */
            mmio_write32(gicd + GICD_CTLR, 1);

            /* Configure CPU interface: allow all priorities, enable Group 0/1 signaling. */
            mmio_write32(gicc + GICC_PMR, 0xff);
            mmio_write32(gicc + GICC_CTLR, 1);
        }
    }

    /// Enables a GICv2 interrupt ID on the distributor.
    pub unsafe fn gic_enable_irq(intid: u32) {
        unsafe {
            let gicd = gicd_base();
            let reg = GICD_ISENABLER + ((intid / 32) as u64) * 4;
            let bit = 1u32 << (intid % 32);
            mmio_write32(gicd + reg, bit);
            if intid >= 32 {
                mmio_write8(gicd + GICD_ITARGETSR + intid as u64, 0x01);
            }
            mmio_write8(gicd + GICD_IPRIORITYR + intid as u64, 0xa0);
        }
    }

    pub unsafe fn intr_init() {
        unsafe {
            for i in 0..INTR_CNT {
                INTR_HANDLERS[i] = None;
                INTR_NAMES[i] = c"unknown".as_ptr().cast();
            }

            /* Install exception vector table into VBAR_EL1. */
            write_vbar_el1(core::ptr::addr_of!(exception_vector_table) as u64);

            /* Initialize GICv2. */
            gic_init();
        }
    }

    /// Registers an external GIC interrupt `vec_no` (INTID < 256) and enables it.
    pub unsafe fn intr_register_ext(vec_no: u8, handler: IntrHandlerFunc, name: *const u8) {
        unsafe {
            let idx = vec_no as usize;
            crate::ASSERT!(INTR_HANDLERS[idx].is_none());
            INTR_HANDLERS[idx] = Some(handler);
            INTR_NAMES[idx] = name;
            gic_enable_irq(vec_no as u32);
        }
    }

    #[allow(dead_code)]
    pub unsafe fn intr_register_int(
        vec_no: u8,
        _dpl: i32,
        _level: IntrLevel,
        handler: IntrHandlerFunc,
        name: *const u8,
    ) {
        unsafe {
            let idx = vec_no as usize;
            INTR_HANDLERS[idx] = Some(handler);
            INTR_NAMES[idx] = name;
        }
    }

    #[inline]
    pub fn intr_context() -> bool {
        unsafe { IN_EXTERNAL_INTR }
    }

    pub unsafe fn intr_yield_on_return() {
        crate::ASSERT!(intr_context());
        unsafe {
            YIELD_ON_RETURN = true;
        }
    }

    /// External IRQ dispatcher called from `asm/aarch64/vectors.S`.
    #[unsafe(no_mangle)]
    pub extern "C" fn aarch64_irq_handler(frame: *mut IntrFrame) {
        unsafe {
            let gicc = gicc_base();
            let iar = mmio_read32(gicc + GICC_IAR);
            let intid = iar & 0x3ff;

            /* 1020..1023 are spurious interrupt IDs in GICv2. */
            if intid >= 1020 {
                return;
            }

            (*frame).vec_no = intid as u64;

            crate::ASSERT!(intr_get_level() == IntrLevel::Off);
            crate::ASSERT!(!intr_context());

            IN_EXTERNAL_INTR = true;
            YIELD_ON_RETURN = false;

            if (intid as usize) < INTR_CNT {
                if let Some(handler) = INTR_HANDLERS[intid as usize] {
                    handler(frame);
                } else {
                    intr_dump_frame(frame);
                    crate::PANIC!("Unexpected IRQ %u", intid as u64);
                }
            } else {
                intr_dump_frame(frame);
                crate::PANIC!("IRQ out of range %u", intid as u64);
            }

            crate::ASSERT!(intr_get_level() == IntrLevel::Off);
            crate::ASSERT!(intr_context());

            IN_EXTERNAL_INTR = false;
            /* Signal End-Of-Interrupt BEFORE yielding to another thread! */
            mmio_write32(gicc + GICC_EOIR, iar);

            if YIELD_ON_RETURN {
                crate::threads::thread::thread_yield();
            }
        }
    }

    /// Synchronous / FIQ / SError dispatcher called from `asm/aarch64/vectors.S`.
    #[unsafe(no_mangle)]
    pub extern "C" fn aarch64_sync_handler(frame: *mut IntrFrame) {
        unsafe {
            crate::userprog::exception::aarch64_handle_sync(frame);
        }
    }

    pub unsafe fn intr_dump_frame(f: *const IntrFrame) {
        unsafe {
            let f = &*f;
            crate::printf!(
                "Exception vec=%#04llx at elr=%016llx spsr=%016llx\n",
                f.vec_no,
                f.elr,
                f.spsr
            );
            crate::printf!(" esr=%016llx far=%016llx sp=%016llx\n", f.esr, f.far, f.sp);
            crate::printf!(
                "x0  %016llx x1  %016llx x2  %016llx x3  %016llx\n",
                f.x[0],
                f.x[1],
                f.x[2],
                f.x[3]
            );
            crate::printf!(
                "x4  %016llx x5  %016llx x6  %016llx x7  %016llx\n",
                f.x[4],
                f.x[5],
                f.x[6],
                f.x[7]
            );
            crate::printf!(
                "x8  %016llx x9  %016llx x10 %016llx x11 %016llx\n",
                f.x[8],
                f.x[9],
                f.x[10],
                f.x[11]
            );
            crate::printf!(
                "x28 %016llx x29 %016llx x30 %016llx\n",
                f.x[28],
                f.x[29],
                f.x[30]
            );
        }
    }

    pub unsafe fn intr_name(vec: u8) -> *const u8 {
        unsafe { INTR_NAMES[vec as usize] }
    }
}

pub use arch::*;

//! Disk driver: ATA (IDE) controller on `x86_64`, VirtIO-MMIO v2 Block on `aarch64`.
//!
//! Both targets present the identical Pintos disk interface:
//!   `disk_init`, `disk_get(chan_no, dev_no)`, `disk_size`, `disk_read`,
//!   `disk_write`, `disk_print_stats`.
//!
//! Disk slot assignments:
//!   0:0 - OS image (x86_64)
//!   0:1 - file system (`filesys.dsk`)
//!   1:0 - scratch (`-p` put staging disk)
//!   1:1 - swap (`swap.dsk`)

/* Size of a disk sector in bytes. */
pub const DISK_SECTOR_SIZE: usize = 512;

/* Index of a disk sector within a disk. */
pub type DiskSector = u32;

/* ========================================================================= */
/*                                  x86_64                                   */
/* ========================================================================= */

#[cfg(target_arch = "x86_64")]
mod arch {
    use super::{DISK_SECTOR_SIZE, DiskSector};
    use crate::ASSERT;
    use crate::devices::timer::{timer_msleep, timer_nsleep, timer_usleep};
    use crate::intrinsic::{inb, insw, outb, outsw};
    use crate::lib::debug::debug_panic;
    use crate::lib::kernel::console::vprintf;
    use crate::lib::stdio::Arg;
    use crate::printf;
    use crate::threads::interrupt::{
        IntrFrame, IntrLevel, intr_get_level, intr_register_ext, intr_register_int,
    };
    use crate::threads::synch::{
        Lock, Semaphore, lock_acquire, lock_init, lock_release, sema_down, sema_init, sema_up,
    };

    unsafe fn reg_data(c: *const Channel) -> u16 {
        unsafe { (*c).reg_base }
    }
    unsafe fn reg_error(c: *const Channel) -> u16 {
        unsafe { (*c).reg_base + 1 }
    }
    unsafe fn reg_nsect(c: *const Channel) -> u16 {
        unsafe { (*c).reg_base + 2 }
    }
    unsafe fn reg_lbal(c: *const Channel) -> u16 {
        unsafe { (*c).reg_base + 3 }
    }
    unsafe fn reg_lbam(c: *const Channel) -> u16 {
        unsafe { (*c).reg_base + 4 }
    }
    unsafe fn reg_lbah(c: *const Channel) -> u16 {
        unsafe { (*c).reg_base + 5 }
    }
    unsafe fn reg_device(c: *const Channel) -> u16 {
        unsafe { (*c).reg_base + 6 }
    }
    unsafe fn reg_status(c: *const Channel) -> u16 {
        unsafe { (*c).reg_base + 7 }
    }
    unsafe fn reg_ctl(c: *const Channel) -> u16 {
        unsafe { (*c).reg_base + 0x206 }
    }

    const STA_BSY: u8 = 0x80;
    const STA_DRDY: u8 = 0x40;
    const STA_DRQ: u8 = 0x08;
    const CTL_SRST: u8 = 0x04;
    const DEV_MBS: u8 = 0xa0;
    const DEV_LBA: u8 = 0x40;
    const DEV_DEV: u8 = 0x10;
    const CMD_IDENTIFY_DEVICE: u8 = 0xec;
    const CMD_READ_SECTOR_RETRY: u8 = 0x20;
    const CMD_WRITE_SECTOR_RETRY: u8 = 0x30;

    #[repr(C)]
    pub struct Disk {
        pub name: [u8; 8],
        pub channel: *mut Channel,
        pub dev_no: i32,
        pub is_ata: bool,
        pub capacity: DiskSector,
        pub read_cnt: i64,
        pub write_cnt: i64,
    }

    #[repr(C)]
    pub struct Channel {
        pub name: [u8; 8],
        pub reg_base: u16,
        pub irq: u8,
        pub lock: Lock,
        pub expecting_interrupt: bool,
        pub completion_wait: Semaphore,
        pub devices: [Disk; 2],
    }

    const CHANNEL_CNT: usize = 2;
    static mut CHANNELS: [Channel; CHANNEL_CNT] = unsafe { core::mem::zeroed() };

    unsafe fn set_channel_name(c: *mut Channel, chan_no: usize) {
        unsafe {
            (*c).name = [0; 8];
            (*c).name[0] = b'h';
            (*c).name[1] = b'd';
            (*c).name[2] = b'0' + chan_no as u8;
        }
    }

    unsafe fn set_disk_name(d: *mut Disk, c: *const Channel, dev_no: usize) {
        unsafe {
            (*d).name = [0; 8];
            let mut i = 0;
            while i < 7 && (*c).name[i] != 0 {
                (*d).name[i] = (*c).name[i];
                i += 1;
            }
            (*d).name[i] = b':';
            (*d).name[i + 1] = b'0' + dev_no as u8;
        }
    }

    pub fn disk_init() {
        unsafe {
            let channels = (&raw mut CHANNELS).cast::<Channel>();
            for chan_no in 0..CHANNEL_CNT {
                let c = channels.add(chan_no);

                set_channel_name(c, chan_no);
                match chan_no {
                    0 => {
                        (*c).reg_base = 0x1f0;
                        (*c).irq = 14 + 0x20;
                    }
                    1 => {
                        (*c).reg_base = 0x170;
                        (*c).irq = 15 + 0x20;
                    }
                    _ => {
                        debug_panic(file!(), line!(), "disk_init: NOT REACHED", &[]);
                    }
                }
                lock_init(core::ptr::addr_of_mut!((*c).lock));
                (*c).expecting_interrupt = false;
                sema_init(core::ptr::addr_of_mut!((*c).completion_wait), 0);

                for dev_no in 0..2 {
                    let d = core::ptr::addr_of_mut!((*c).devices[dev_no]);
                    set_disk_name(d, c, dev_no);
                    (*d).channel = c;
                    (*d).dev_no = dev_no as i32;
                    (*d).is_ata = false;
                    (*d).capacity = 0;
                    (*d).read_cnt = 0;
                    (*d).write_cnt = 0;
                }

                intr_register_ext((*c).irq, interrupt_handler, (*c).name.as_ptr());

                reset_channel(c);

                if check_device_type(core::ptr::addr_of_mut!((*c).devices[0])) {
                    check_device_type(core::ptr::addr_of_mut!((*c).devices[1]));
                }

                for dev_no in 0..2 {
                    if (*core::ptr::addr_of!((*c).devices[dev_no])).is_ata {
                        identify_ata_device(core::ptr::addr_of_mut!((*c).devices[dev_no]));
                    }
                }
            }

            register_disk_inspect_intr();
        }
    }

    pub fn disk_print_stats() {
        unsafe {
            for chan_no in 0..CHANNEL_CNT {
                for dev_no in 0..2 {
                    let d = disk_get(chan_no as i32, dev_no);
                    if !d.is_null() && (*d).is_ata {
                        vprintf(
                            "%s: %lld reads, %lld writes\n",
                            &[
                                Arg::Raw((*d).name.as_ptr()),
                                Arg::I((*d).read_cnt),
                                Arg::I((*d).write_cnt),
                            ],
                        );
                    }
                }
            }
        }
    }

    pub unsafe fn disk_get(chan_no: i32, dev_no: i32) -> *mut Disk {
        unsafe {
            ASSERT!(dev_no == 0 || dev_no == 1);

            if chan_no < CHANNEL_CNT as i32 {
                let d =
                    core::ptr::addr_of_mut!(CHANNELS[chan_no as usize].devices[dev_no as usize]);
                if (*d).is_ata {
                    return d;
                }
            }
            core::ptr::null_mut()
        }
    }

    pub unsafe fn disk_size(d: *mut Disk) -> DiskSector {
        unsafe {
            ASSERT!(!d.is_null());
            (*d).capacity
        }
    }

    pub unsafe fn disk_read(d: *mut Disk, sec_no: DiskSector, buffer: *mut u8) {
        unsafe {
            ASSERT!(!d.is_null());
            ASSERT!(!buffer.is_null());

            let c = (*d).channel;
            lock_acquire(core::ptr::addr_of_mut!((*c).lock));
            select_sector(d, sec_no);
            issue_pio_command(c, CMD_READ_SECTOR_RETRY);
            sema_down(core::ptr::addr_of_mut!((*c).completion_wait));
            if !wait_while_busy(d) {
                debug_panic(
                    file!(),
                    line!(),
                    "%s: disk read failed, sector=%u",
                    &[Arg::Raw((*d).name.as_ptr()), Arg::U(sec_no as u64)],
                );
            }
            input_sector(c, buffer);
            (*d).read_cnt += 1;
            lock_release(core::ptr::addr_of_mut!((*c).lock));
        }
    }

    pub unsafe fn disk_write(d: *mut Disk, sec_no: DiskSector, buffer: *const u8) {
        unsafe {
            ASSERT!(!d.is_null());
            ASSERT!(!buffer.is_null());

            let c = (*d).channel;
            lock_acquire(core::ptr::addr_of_mut!((*c).lock));
            select_sector(d, sec_no);
            issue_pio_command(c, CMD_WRITE_SECTOR_RETRY);
            if !wait_while_busy(d) {
                debug_panic(
                    file!(),
                    line!(),
                    "%s: disk write failed, sector=%u",
                    &[Arg::Raw((*d).name.as_ptr()), Arg::U(sec_no as u64)],
                );
            }
            output_sector(c, buffer);
            sema_down(core::ptr::addr_of_mut!((*c).completion_wait));
            (*d).write_cnt += 1;
            lock_release(core::ptr::addr_of_mut!((*c).lock));
        }
    }

    unsafe fn reset_channel(c: *mut Channel) {
        unsafe {
            let mut present = [false; 2];

            for (dev_no, is_present) in present.iter_mut().enumerate() {
                let d = core::ptr::addr_of_mut!((*c).devices[dev_no]);

                select_device(d);

                outb(reg_nsect(c), 0x55);
                outb(reg_lbal(c), 0xaa);

                outb(reg_nsect(c), 0xaa);
                outb(reg_lbal(c), 0x55);

                outb(reg_nsect(c), 0x55);
                outb(reg_lbal(c), 0xaa);

                *is_present = inb(reg_nsect(c)) == 0x55 && inb(reg_lbal(c)) == 0xaa;
            }

            outb(reg_ctl(c), 0);
            timer_usleep(10);
            outb(reg_ctl(c), CTL_SRST);
            timer_usleep(10);
            outb(reg_ctl(c), 0);

            timer_msleep(150);

            if present[0] {
                select_device(core::ptr::addr_of_mut!((*c).devices[0]));
                wait_while_busy(core::ptr::addr_of_mut!((*c).devices[0]));
            }

            if present[1] {
                select_device(core::ptr::addr_of_mut!((*c).devices[1]));
                for _i in 0..3000 {
                    if inb(reg_nsect(c)) == 1 && inb(reg_lbal(c)) == 1 {
                        break;
                    }
                    timer_msleep(10);
                }
                wait_while_busy(core::ptr::addr_of_mut!((*c).devices[1]));
            }
        }
    }

    unsafe fn check_device_type(d: *mut Disk) -> bool {
        unsafe {
            let c = (*d).channel;

            select_device(d);

            let error = inb(reg_error(c));
            let lbam = inb(reg_lbam(c));
            let lbah = inb(reg_lbah(c));
            let status = inb(reg_status(c));

            if (error != 1 && (error != 0x81 || (*d).dev_no == 1))
                || (status & STA_DRDY) == 0
                || (status & STA_BSY) != 0
            {
                (*d).is_ata = false;
                error != 0x81
            } else {
                (*d).is_ata = (lbam == 0 && lbah == 0) || (lbam == 0x3c && lbah == 0xc3);
                true
            }
        }
    }

    unsafe fn identify_ata_device(d: *mut Disk) {
        unsafe {
            let c = (*d).channel;
            let mut id = [0u16; DISK_SECTOR_SIZE / 2];

            ASSERT!((*d).is_ata);

            select_device_wait(d);
            issue_pio_command(c, CMD_IDENTIFY_DEVICE);
            sema_down(core::ptr::addr_of_mut!((*c).completion_wait));
            if !wait_while_busy(d) {
                (*d).is_ata = false;
                return;
            }
            input_sector(c, id.as_mut_ptr() as *mut u8);

            (*d).capacity = id[60] as u32 | ((id[61] as u32) << 16);

            vprintf(
                "%s: detected %'u sector (",
                &[Arg::Raw((*d).name.as_ptr()), Arg::U((*d).capacity as u64)],
            );
            let kb_sector = (1024 / DISK_SECTOR_SIZE) as u32;
            if (*d).capacity > kb_sector * 1024 * 1024 {
                vprintf(
                    "%'u GB",
                    &[Arg::U(((*d).capacity / (kb_sector * 1024 * 1024)) as u64)],
                );
            } else if (*d).capacity > kb_sector * 1024 {
                vprintf(
                    "%'u MB",
                    &[Arg::U(((*d).capacity / (kb_sector * 1024)) as u64)],
                );
            } else if (*d).capacity > kb_sector {
                vprintf("%'u kB", &[Arg::U(((*d).capacity / kb_sector) as u64)]);
            } else {
                vprintf(
                    "%'u byte",
                    &[Arg::U(((*d).capacity * DISK_SECTOR_SIZE as u32) as u64)],
                );
            }
            printf!(") disk, model \"");
            print_ata_string(core::ptr::addr_of_mut!(id[27]) as *mut u8, 40);
            printf!("\", serial \"");
            print_ata_string(core::ptr::addr_of_mut!(id[10]) as *mut u8, 20);
            printf!("\"\n");
        }
    }

    fn isspace(c: u8) -> bool {
        matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
    }

    unsafe fn print_ata_string(string: *mut u8, mut size: usize) {
        unsafe {
            while size > 0 {
                let c = *string.add((size - 1) ^ 1);
                if c != b'\0' && !isspace(c) {
                    break;
                }
                size -= 1;
            }

            for i in 0..size {
                printf!("%c", *string.add(i ^ 1) as char);
            }
        }
    }

    unsafe fn select_sector(d: *mut Disk, sec_no: DiskSector) {
        unsafe {
            let c = (*d).channel;

            ASSERT!(sec_no < (*d).capacity);
            ASSERT!(sec_no < (1u32 << 28));

            select_device_wait(d);
            outb(reg_nsect(c), 1);
            outb(reg_lbal(c), sec_no as u8);
            outb(reg_lbam(c), (sec_no >> 8) as u8);
            outb(reg_lbah(c), (sec_no >> 16) as u8);
            outb(
                reg_device(c),
                DEV_MBS
                    | DEV_LBA
                    | (if (*d).dev_no == 1 { DEV_DEV } else { 0 })
                    | (sec_no >> 24) as u8,
            );
        }
    }

    unsafe fn issue_pio_command(c: *mut Channel, command: u8) {
        unsafe {
            ASSERT!(intr_get_level() == IntrLevel::On);
            (*c).expecting_interrupt = true;
            outb(reg_status(c), command);
        }
    }

    unsafe fn input_sector(c: *mut Channel, sector: *mut u8) {
        unsafe {
            insw(reg_data(c), sector as *mut u16, DISK_SECTOR_SIZE / 2);
        }
    }

    unsafe fn output_sector(c: *mut Channel, sector: *const u8) {
        unsafe {
            outsw(reg_data(c), sector as *const u16, DISK_SECTOR_SIZE / 2);
        }
    }

    unsafe fn wait_until_idle(d: *const Disk) {
        unsafe {
            for _i in 0..1000 {
                if (inb(reg_status((*d).channel)) & (STA_BSY | STA_DRQ)) == 0 {
                    return;
                }
                timer_usleep(10);
            }

            vprintf("%s: idle timeout\n", &[Arg::Raw((*d).name.as_ptr())]);
        }
    }

    unsafe fn wait_while_busy(d: *const Disk) -> bool {
        unsafe {
            let c = (*d).channel;

            for i in 0..3000 {
                if i == 700 {
                    vprintf("%s: busy, waiting...", &[Arg::Raw((*d).name.as_ptr())]);
                }
                if (inb(reg_ctl(c)) & STA_BSY) == 0 {
                    if i >= 700 {
                        printf!("ok\n");
                    }
                    return (inb(reg_ctl(c)) & STA_DRQ) != 0;
                }
                timer_msleep(10);
            }

            printf!("failed\n");
            false
        }
    }

    unsafe fn select_device(d: *const Disk) {
        unsafe {
            let c = (*d).channel;
            let mut dev = DEV_MBS;
            if (*d).dev_no == 1 {
                dev |= DEV_DEV;
            }
            outb(reg_device(c), dev);
            inb(reg_ctl(c));
            timer_nsleep(400);
        }
    }

    unsafe fn select_device_wait(d: *const Disk) {
        unsafe {
            wait_until_idle(d);
            select_device(d);
            wait_until_idle(d);
        }
    }

    extern "C" fn interrupt_handler(f: *mut IntrFrame) {
        unsafe {
            let channels = (&raw mut CHANNELS).cast::<Channel>();
            for chan_no in 0..CHANNEL_CNT {
                let c = channels.add(chan_no);
                if (*f).vec_no as usize == (*c).irq as usize {
                    if (*c).expecting_interrupt {
                        inb(reg_status(c));
                        sema_up(core::ptr::addr_of_mut!((*c).completion_wait));
                    } else {
                        vprintf(
                            "%s: unexpected interrupt\n",
                            &[Arg::Raw((*c).name.as_ptr())],
                        );
                    }
                    return;
                }
            }

            debug_panic(
                file!(),
                line!(),
                "disk: interrupt_handler: NOT REACHED",
                &[],
            );
        }
    }

    extern "C" fn inspect_read_cnt(f: *mut IntrFrame) {
        unsafe {
            let d = disk_get((*f).R.rdx as i32, (*f).R.rcx as i32);
            (*f).R.rax = (*d).read_cnt as u64;
        }
    }

    extern "C" fn inspect_write_cnt(f: *mut IntrFrame) {
        unsafe {
            let d = disk_get((*f).R.rdx as i32, (*f).R.rcx as i32);
            (*f).R.rax = (*d).write_cnt as u64;
        }
    }

    pub fn register_disk_inspect_intr() {
        unsafe {
            intr_register_int(
                0x43,
                3,
                IntrLevel::Off,
                inspect_read_cnt,
                c"Inspect Disk Read Count".as_ptr().cast(),
            );
            intr_register_int(
                0x44,
                3,
                IntrLevel::Off,
                inspect_write_cnt,
                c"Inspect Disk Write Count".as_ptr().cast(),
            );
        }
    }
}

/* ========================================================================= */
/*                                 aarch64                                   */
/* ========================================================================= */

#[cfg(target_arch = "aarch64")]
mod arch {
    use super::{DISK_SECTOR_SIZE, DiskSector};
    use crate::ASSERT;
    use crate::intrinsic::{dmb_sy, dsb_sy, mmio_read32, mmio_write32};
    use crate::lib::debug::debug_panic;
    use crate::lib::kernel::console::vprintf;
    use crate::lib::stdio::Arg;
    use crate::lib::string::memcpy;
    use crate::printf;
    use crate::threads::interrupt::{IntrFrame, intr_register_ext};
    use crate::threads::loader::{
        IRQ_VIRTIO_BASE, VIRTIO_MMIO_BASE, VIRTIO_MMIO_COUNT, VIRTIO_MMIO_STRIDE,
    };
    use crate::threads::palloc::{PAL_ASSERT, PAL_ZERO, palloc_get_page};
    use crate::threads::synch::{
        Lock, Semaphore, lock_acquire, lock_init, lock_release, sema_down, sema_init, sema_up,
    };
    use crate::threads::vaddr::{ptov, vtop};

    /* VirtIO-MMIO register offsets (v2 modern). */
    const REG_MAGIC: u64 = 0x000;
    const REG_VERSION: u64 = 0x004;
    const REG_DEVICE_ID: u64 = 0x008;
    const REG_DEV_FEAT: u64 = 0x010;
    const REG_DEV_FEAT_SEL: u64 = 0x014;
    const REG_DRV_FEAT: u64 = 0x020;
    const REG_DRV_FEAT_SEL: u64 = 0x024;
    const REG_QUEUE_SEL: u64 = 0x030;
    const REG_QUEUE_NUM_MAX: u64 = 0x034;
    const REG_QUEUE_NUM: u64 = 0x038;
    const REG_QUEUE_READY: u64 = 0x044;
    const REG_QUEUE_NOTIFY: u64 = 0x050;
    const REG_INTR_STATUS: u64 = 0x060;
    const REG_INTR_ACK: u64 = 0x064;
    const REG_STATUS: u64 = 0x070;
    const REG_QUEUE_DESC_LOW: u64 = 0x080;
    const REG_QUEUE_DESC_HIGH: u64 = 0x084;
    const REG_QUEUE_AVAIL_LOW: u64 = 0x090;
    const REG_QUEUE_AVAIL_HIGH: u64 = 0x094;
    const REG_QUEUE_USED_LOW: u64 = 0x0a0;
    const REG_QUEUE_USED_HIGH: u64 = 0x0a4;
    const REG_CONFIG: u64 = 0x100;

    const VIRTIO_MAGIC: u32 = 0x7472_6976; /* "virt" */
    const VIRTIO_DEV_BLK: u32 = 2;

    const STATUS_ACK: u32 = 1;
    const STATUS_DRIVER: u32 = 2;
    const STATUS_DRIVER_OK: u32 = 4;
    const STATUS_FEATURES_OK: u32 = 8;

    const VIRTIO_BLK_T_IN: u32 = 0;
    const VIRTIO_BLK_T_OUT: u32 = 1;
    const VIRTIO_BLK_T_GET_ID: u32 = 8;

    const VRING_DESC_F_NEXT: u16 = 1;
    const VRING_DESC_F_WRITE: u16 = 2;

    const QSIZE: usize = 8;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct VirtqDesc {
        addr: u64,
        len: u32,
        flags: u16,
        next: u16,
    }

    #[repr(C)]
    struct VirtqAvail {
        flags: u16,
        idx: u16,
        ring: [u16; QSIZE],
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct VirtqUsedElem {
        id: u32,
        len: u32,
    }

    #[repr(C)]
    struct VirtqUsed {
        flags: u16,
        idx: u16,
        ring: [VirtqUsedElem; QSIZE],
    }

    #[repr(C)]
    struct VirtioBlkReq {
        type_: u32,
        reserved: u32,
        sector: u64,
    }

    /// Per-device DMA page layout (fits easily in one 4 KB page).
    #[repr(C)]
    struct VirtioDma {
        desc: [VirtqDesc; QSIZE], /* 128 bytes */
        avail: VirtqAvail,        /* 20 bytes */
        _pad1: [u8; 108],         /* align used to 256 */
        used: VirtqUsed,          /* 68 bytes */
        _pad2: [u8; 188],         /* align req to 512 */
        req: VirtioBlkReq,        /* 16 bytes */
        status: u8,               /* 1 byte */
        _pad3: [u8; 495],         /* align data to 1024 */
        data: [u8; DISK_SECTOR_SIZE],
    }

    #[repr(C)]
    pub struct Disk {
        pub name: [u8; 8],
        pub present: bool,
        pub mmio_base: u64,
        pub irq: u8,
        pub capacity: DiskSector,
        pub read_cnt: i64,
        pub write_cnt: i64,
        pub lock: Lock,
        pub completion_wait: Semaphore,
        pub last_used_idx: u16,
        dma: *mut VirtioDma,
    }

    /* 4 Pintos slots: [chan 0 dev 0, chan 0 dev 1, chan 1 dev 0, chan 1 dev 1]. */
    static mut DISKS: [Disk; 4] = unsafe { core::mem::zeroed() };

    fn slot_index(chan_no: usize, dev_no: usize) -> usize {
        chan_no * 2 + dev_no
    }

    fn slot_name(idx: usize) -> [u8; 8] {
        let mut name = [0u8; 8];
        name[0] = b'h';
        name[1] = b'd';
        name[2] = b'0' + (idx / 2) as u8;
        name[3] = b':';
        name[4] = b'0' + (idx % 2) as u8;
        name
    }

    unsafe fn virtio_submit(
        d: *mut Disk,
        req_type: u32,
        sector: u64,
        data_len: u32,
        is_write: bool,
    ) -> u8 {
        unsafe {
            let dma = (*d).dma;
            (*dma).req.type_ = req_type;
            (*dma).req.reserved = 0;
            (*dma).req.sector = sector;
            (*dma).status = 0xff;

            (*dma).desc[0] = VirtqDesc {
                addr: vtop(&raw const (*dma).req as u64),
                len: core::mem::size_of::<VirtioBlkReq>() as u32,
                flags: VRING_DESC_F_NEXT,
                next: 1,
            };
            (*dma).desc[1] = VirtqDesc {
                addr: vtop((*dma).data.as_ptr() as u64),
                len: data_len,
                flags: VRING_DESC_F_NEXT | if is_write { 0 } else { VRING_DESC_F_WRITE },
                next: 2,
            };
            (*dma).desc[2] = VirtqDesc {
                addr: vtop(&raw const (*dma).status as u64),
                len: 1,
                flags: VRING_DESC_F_WRITE,
                next: 0,
            };

            let avail_idx = core::ptr::read_volatile(&raw const (*dma).avail.idx);
            let slot = (avail_idx as usize) % QSIZE;
            core::ptr::write_volatile(&raw mut (*dma).avail.ring[slot], 0);
            dmb_sy();
            core::ptr::write_volatile(&raw mut (*dma).avail.idx, avail_idx.wrapping_add(1));
            dsb_sy();

            mmio_write32((*d).mmio_base + REG_QUEUE_NOTIFY, 0);

            /* Wait for completion interrupt. */
            sema_down(&raw mut (*d).completion_wait);
            dmb_sy();

            (*d).last_used_idx = core::ptr::read_volatile(&raw const (*dma).used.idx);
            core::ptr::read_volatile(&raw const (*dma).status)
        }
    }

    unsafe fn init_virtio_slot(mmio: u64, irq: u8) -> Option<Disk> {
        unsafe {
            /* Reset device. */
            mmio_write32(mmio + REG_STATUS, 0);
            dsb_sy();

            let mut status = STATUS_ACK | STATUS_DRIVER;
            mmio_write32(mmio + REG_STATUS, status);

            /* Negotiate features: accept none of the optional features, keep VIRTIO_F_VERSION_1 (bit 32). */
            mmio_write32(mmio + REG_DEV_FEAT_SEL, 0);
            let _low = mmio_read32(mmio + REG_DEV_FEAT);
            mmio_write32(mmio + REG_DRV_FEAT_SEL, 0);
            mmio_write32(mmio + REG_DRV_FEAT, 0);

            mmio_write32(mmio + REG_DEV_FEAT_SEL, 1);
            let high = mmio_read32(mmio + REG_DEV_FEAT);
            mmio_write32(mmio + REG_DRV_FEAT_SEL, 1);
            mmio_write32(mmio + REG_DRV_FEAT, high & 1); /* VIRTIO_F_VERSION_1 */

            status |= STATUS_FEATURES_OK;
            mmio_write32(mmio + REG_STATUS, status);
            if (mmio_read32(mmio + REG_STATUS) & STATUS_FEATURES_OK) == 0 {
                return None;
            }

            /* Configure queue 0. */
            mmio_write32(mmio + REG_QUEUE_SEL, 0);
            let max_q = mmio_read32(mmio + REG_QUEUE_NUM_MAX);
            if max_q < QSIZE as u32 {
                return None;
            }
            mmio_write32(mmio + REG_QUEUE_NUM, QSIZE as u32);

            let dma = palloc_get_page(PAL_ASSERT | PAL_ZERO) as *mut VirtioDma;
            let desc_pa = vtop(&raw const (*dma).desc as u64);
            let avail_pa = vtop(&raw const (*dma).avail as u64);
            let used_pa = vtop(&raw const (*dma).used as u64);

            mmio_write32(mmio + REG_QUEUE_DESC_LOW, desc_pa as u32);
            mmio_write32(mmio + REG_QUEUE_DESC_HIGH, (desc_pa >> 32) as u32);
            mmio_write32(mmio + REG_QUEUE_AVAIL_LOW, avail_pa as u32);
            mmio_write32(mmio + REG_QUEUE_AVAIL_HIGH, (avail_pa >> 32) as u32);
            mmio_write32(mmio + REG_QUEUE_USED_LOW, used_pa as u32);
            mmio_write32(mmio + REG_QUEUE_USED_HIGH, (used_pa >> 32) as u32);
            mmio_write32(mmio + REG_QUEUE_READY, 1);

            status |= STATUS_DRIVER_OK;
            mmio_write32(mmio + REG_STATUS, status);

            /* Read capacity (u64 sectors at REG_CONFIG + 0). */
            let cap_lo = mmio_read32(mmio + REG_CONFIG) as u64;
            let cap_hi = mmio_read32(mmio + REG_CONFIG + 4) as u64;
            let capacity = ((cap_hi << 32) | cap_lo) as DiskSector;

            let mut d = Disk {
                name: [0; 8],
                present: true,
                mmio_base: mmio,
                irq,
                capacity,
                read_cnt: 0,
                write_cnt: 0,
                lock: Lock::EMPTY,
                completion_wait: Semaphore::EMPTY,
                last_used_idx: 0,
                dma,
            };
            lock_init(&raw mut d.lock);
            sema_init(&raw mut d.completion_wait, 0);
            Some(d)
        }
    }

    fn parse_slot_from_serial(serial: &[u8]) -> Option<usize> {
        if serial.len() >= 5 && serial[0] == b'h' && serial[1] == b'd' && serial[3] == b':' {
            let chan = (serial[2].wrapping_sub(b'0')) as usize;
            let dev = (serial[4].wrapping_sub(b'0')) as usize;
            if chan < 2 && dev < 2 {
                return Some(slot_index(chan, dev));
            }
        }
        None
    }

    fn print_disk_banner(d: &Disk, serial: &[u8]) {
        vprintf(
            "%s: detected %'u sector (",
            &[Arg::Raw(d.name.as_ptr()), Arg::U(d.capacity as u64)],
        );
        let kb_sector = (1024 / DISK_SECTOR_SIZE) as u32;
        if d.capacity > kb_sector * 1024 * 1024 {
            vprintf(
                "%'u GB",
                &[Arg::U((d.capacity / (kb_sector * 1024 * 1024)) as u64)],
            );
        } else if d.capacity > kb_sector * 1024 {
            vprintf(
                "%'u MB",
                &[Arg::U((d.capacity / (kb_sector * 1024)) as u64)],
            );
        } else if d.capacity > kb_sector {
            vprintf("%'u kB", &[Arg::U((d.capacity / kb_sector) as u64)]);
        } else {
            vprintf(
                "%'u byte",
                &[Arg::U((d.capacity * DISK_SECTOR_SIZE as u32) as u64)],
            );
        }
        printf!(") disk, model \"VirtIO Block\", serial \"");
        for &b in serial {
            if b == 0 {
                break;
            }
            printf!("%c", b as char);
        }
        printf!("\"\n");
    }

    pub fn disk_init() {
        unsafe {
            for (idx, disk) in DISKS.iter_mut().enumerate() {
                disk.name = slot_name(idx);
                disk.present = false;
            }

            /* Scan all 32 VirtIO-MMIO slots on QEMU `virt`. */
            for i in 0..VIRTIO_MMIO_COUNT {
                let mmio = ptov(VIRTIO_MMIO_BASE + (i as u64) * VIRTIO_MMIO_STRIDE);
                if mmio_read32(mmio + REG_MAGIC) != VIRTIO_MAGIC {
                    continue;
                }
                if mmio_read32(mmio + REG_VERSION) != 2 {
                    continue;
                }
                if mmio_read32(mmio + REG_DEVICE_ID) != VIRTIO_DEV_BLK {
                    continue;
                }

                let irq = (IRQ_VIRTIO_BASE + i as u32) as u8;
                let Some(mut dev) = init_virtio_slot(mmio, irq) else {
                    continue;
                };

                /* Temporarily park in first free slot to register IRQ & query serial. */
                let mut tmp_slot = None;
                for cand in [1usize, 2, 3, 0] {
                    if !DISKS[cand].present {
                        tmp_slot = Some(cand);
                        break;
                    }
                }
                let Some(mut target) = tmp_slot else {
                    break;
                };

                dev.name = slot_name(target);
                DISKS[target] = dev;
                /* Re-init lock/sema in their final storage address (List head/tail self-ptrs!). */
                lock_init(&raw mut DISKS[target].lock);
                sema_init(&raw mut DISKS[target].completion_wait, 0);

                intr_register_ext(irq, virtio_interrupt, DISKS[target].name.as_ptr());

                /* Query VirtIO serial ID to map `hd0:1`, `hd1:0`, `hd1:1` deterministically. */
                let mut serial = [0u8; 20];
                let d_ptr = &raw mut DISKS[target];
                let dma_data = &raw mut (*(*d_ptr).dma).data as *mut u8;
                core::ptr::write_bytes(dma_data, 0, 20);
                if virtio_submit(d_ptr, VIRTIO_BLK_T_GET_ID, 0, 20, false) == 0 {
                    memcpy(serial.as_mut_ptr(), dma_data, 20);
                }

                if let Some(desired) = parse_slot_from_serial(&serial)
                    && desired != target
                    && !DISKS[desired].present
                {
                    /* Move descriptor to its requested Pintos slot. */
                    let moved = core::ptr::read(&raw const DISKS[target]);
                    DISKS[target].present = false;
                    DISKS[desired] = moved;
                    DISKS[desired].name = slot_name(desired);
                    lock_init(&raw mut DISKS[desired].lock);
                    sema_init(&raw mut DISKS[desired].completion_wait, 0);
                    target = desired;
                }

                print_disk_banner(&DISKS[target], &serial);
            }
        }
    }

    pub fn disk_print_stats() {
        unsafe {
            for d in &DISKS {
                if d.present {
                    vprintf(
                        "%s: %lld reads, %lld writes\n",
                        &[
                            Arg::Raw(d.name.as_ptr()),
                            Arg::I(d.read_cnt),
                            Arg::I(d.write_cnt),
                        ],
                    );
                }
            }
        }
    }

    pub unsafe fn disk_get(chan_no: i32, dev_no: i32) -> *mut Disk {
        unsafe {
            ASSERT!(dev_no == 0 || dev_no == 1);
            if (0..2).contains(&chan_no) {
                let idx = slot_index(chan_no as usize, dev_no as usize);
                if DISKS[idx].present {
                    return &raw mut DISKS[idx];
                }
            }
            core::ptr::null_mut()
        }
    }

    pub unsafe fn disk_size(d: *mut Disk) -> DiskSector {
        unsafe {
            ASSERT!(!d.is_null());
            (*d).capacity
        }
    }

    pub unsafe fn disk_read(d: *mut Disk, sec_no: DiskSector, buffer: *mut u8) {
        unsafe {
            ASSERT!(!d.is_null());
            ASSERT!(!buffer.is_null());
            ASSERT!(sec_no < (*d).capacity);

            lock_acquire(&raw mut (*d).lock);
            let st = virtio_submit(
                d,
                VIRTIO_BLK_T_IN,
                sec_no as u64,
                DISK_SECTOR_SIZE as u32,
                false,
            );
            if st != 0 {
                debug_panic(
                    file!(),
                    line!(),
                    "%s: disk read failed, sector=%u",
                    &[Arg::Raw((*d).name.as_ptr()), Arg::U(sec_no as u64)],
                );
            }
            memcpy(buffer, (*(*d).dma).data.as_ptr(), DISK_SECTOR_SIZE);
            (*d).read_cnt += 1;
            lock_release(&raw mut (*d).lock);
        }
    }

    pub unsafe fn disk_write(d: *mut Disk, sec_no: DiskSector, buffer: *const u8) {
        unsafe {
            ASSERT!(!d.is_null());
            ASSERT!(!buffer.is_null());
            ASSERT!(sec_no < (*d).capacity);

            lock_acquire(&raw mut (*d).lock);
            memcpy((*(*d).dma).data.as_mut_ptr(), buffer, DISK_SECTOR_SIZE);
            let st = virtio_submit(
                d,
                VIRTIO_BLK_T_OUT,
                sec_no as u64,
                DISK_SECTOR_SIZE as u32,
                true,
            );
            if st != 0 {
                debug_panic(
                    file!(),
                    line!(),
                    "%s: disk write failed, sector=%u",
                    &[Arg::Raw((*d).name.as_ptr()), Arg::U(sec_no as u64)],
                );
            }
            (*d).write_cnt += 1;
            lock_release(&raw mut (*d).lock);
        }
    }

    extern "C" fn virtio_interrupt(f: *mut IntrFrame) {
        unsafe {
            let irq = (*f).vec_no as u8;
            let disks = (&raw mut DISKS).cast::<Disk>();
            for idx in 0..4 {
                let d = disks.add(idx);
                if (*d).present && (*d).irq == irq {
                    let st = mmio_read32((*d).mmio_base + REG_INTR_STATUS);
                    if st != 0 {
                        mmio_write32((*d).mmio_base + REG_INTR_ACK, st);
                        sema_up(&raw mut (*d).completion_wait);
                    }
                    return;
                }
            }
        }
    }
}

pub use arch::*;

use core::{
    mem::offset_of,
    sync::atomic::Ordering::{self, Acquire},
};

use crate::{
    KERNEL_PHYS_BASE, KERNEL_VIRT_BASE,
    driver::io::virtio::transport::{VirtioMmio, VirtioMmioReg},
};

pub const VIRTQ_DESC_F_NEXT: u16 = 0x01;
pub const VIRTQ_DESC_F_WRITE: u16 = 0x02;
pub const VIRTQ_AVAIL_F_NO_INTERRUPT: u16 = 0x01;
pub const QUEUE_SIZE: usize = 64;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VirtQDesc {
    pub addr: u64,
    pub len: u32,
    pub flags: u16,
    pub next: u16,
}

impl VirtQDesc {
    pub const fn writable() -> Self {
        Self {
            addr: 0,
            len: 0,
            flags: VIRTQ_DESC_F_WRITE,
            next: 0,
        }
    }
}

#[repr(C)]
pub struct VirtQAvail {
    pub flags: u16,
    pub idx: u16,
    pub ring: [u16; QUEUE_SIZE],
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct VirtQUsedElem {
    pub id: u32,
    pub len: u32,
}

#[repr(C)]
pub struct VirtQUsed {
    pub flags: u16,
    pub idx: u16,
    pub ring: [VirtQUsedElem; QUEUE_SIZE],
}

#[repr(C, align(16))]
pub struct VirtQueue {
    pub desc: [VirtQDesc; QUEUE_SIZE],
    pub avail: VirtQAvail,
    pub used: VirtQUsed,
    pub last_used_idx: u16,
    pub free_head: u16,
    pub num_free: u16,
}

impl VirtQueue {
    pub fn new() -> Self {
        Self {
            desc: [VirtQDesc::default(); QUEUE_SIZE],
            avail: VirtQAvail {
                flags: 0,
                idx: 0,
                ring: [0u16; QUEUE_SIZE],
            },
            used: VirtQUsed {
                flags: 0,
                idx: 0,
                ring: [VirtQUsedElem::default(); QUEUE_SIZE],
            },
            last_used_idx: 0,
            free_head: 0,
            num_free: 0,
        }
    }

    pub fn alloc_desc(&mut self) -> Option<u16> {
        if self.num_free < 1 {
            return None;
        }

        let prev = self.free_head;
        self.free_head = self.desc[prev as usize].next;
        self.num_free -= 1;
        return Some(prev);
    }

    pub fn free_desc(&mut self, num: u16) {
        self.desc[num as usize].next = self.free_head;
        self.free_head = num;
        self.num_free += 1;
    }

    pub fn init_free_list(&mut self) {
        for i in 0..QUEUE_SIZE {
            self.desc[i].next = ((i + 1) % QUEUE_SIZE) as u16;
        }

        self.free_head = 0;
        self.num_free = QUEUE_SIZE as u16;
    }

    pub fn add_chain(&mut self, chain: &[(u64, u32, u16)], no_interrupt: bool) -> Option<u16> {
        if chain.is_empty() || chain.len() > self.num_free as usize {
            return None;
        }

        let head = self.alloc_desc()?;
        let mut idx = head;

        for (i, &(addr, len, flags)) in chain.iter().enumerate() {
            let next = if i + 1 < chain.len() {
                self.alloc_desc()?
            } else {
                0
            };
            let flags = if i + 1 < chain.len() {
                flags | VIRTQ_DESC_F_NEXT
            } else {
                flags
            };
            self.desc[idx as usize] = VirtQDesc {
                addr,
                len,
                flags,
                next,
            };
            idx = next;
        }

        let avail_idx = self.avail.idx;
        self.avail.ring[avail_idx as usize % QUEUE_SIZE] = head;
        core::sync::atomic::fence(Ordering::Release);
        self.avail.idx = avail_idx.wrapping_add(1);

        if no_interrupt {
            self.avail.flags = VIRTQ_AVAIL_F_NO_INTERRUPT;
        }

        Some(head)
    }

    pub fn pop_used(&mut self) -> Option<(u16, u32)> {
        core::sync::atomic::fence(Acquire);

        let idx = unsafe { core::ptr::read_volatile(&self.used.idx) };
        if idx == self.last_used_idx {
            return None;
        }
        let e = unsafe {
            core::ptr::read_volatile(&self.used.ring[self.last_used_idx as usize % QUEUE_SIZE])
        };

        self.last_used_idx = self.last_used_idx.wrapping_add(1);
        Some((e.id as u16, e.len))
    }

    pub fn phys_addr(&self) -> u64 {
        let kernel_virt_base = KERNEL_VIRT_BASE.load(core::sync::atomic::Ordering::Relaxed);
        let kernel_phys_base = KERNEL_PHYS_BASE.load(core::sync::atomic::Ordering::Relaxed);
        self as *const _ as u64 - kernel_virt_base + kernel_phys_base
    }

    pub fn free_chain(&mut self, head: u16) {
        let mut current = head;

        loop {
            let next = self.desc[current as usize].next;
            let more = self.desc[current as usize].flags & VIRTQ_DESC_F_NEXT != 0;
            self.free_desc(current);
            if !more {
                return;
            }
            current = next;
        }
    }

    pub fn notify(&self, device: &VirtioMmio, queue_idx: u32) {
        core::sync::atomic::fence(Ordering::SeqCst);
        device.write(VirtioMmioReg::QueueNotify, queue_idx);
    }
}

pub fn setup_queue(device: &VirtioMmio, queue_idx: u32, queue: &mut VirtQueue, phys_base: u64) {
    queue.init_free_list();

    device.write(VirtioMmioReg::QueueSel, queue_idx);

    if device.read(VirtioMmioReg::QueueNumMax) < QUEUE_SIZE as u32 {
        return; // or propagate an error
    }
    device.write(VirtioMmioReg::QueueNum, QUEUE_SIZE as u32);

    let desc_phys = phys_base + offset_of!(VirtQueue, desc) as u64;
    device.write(VirtioMmioReg::QueueDescLow, (desc_phys & 0xFFFFFFFF) as u32);
    device.write(VirtioMmioReg::QueueDescHigh, (desc_phys >> 32) as u32);

    let avail_phys = phys_base + offset_of!(VirtQueue, avail) as u64;
    device.write(
        VirtioMmioReg::QueueDriverLow,
        (avail_phys & 0xFFFFFFFF) as u32,
    );
    device.write(VirtioMmioReg::QueueDriverHigh, (avail_phys >> 32) as u32);

    let used_phys = phys_base + offset_of!(VirtQueue, used) as u64;
    device.write(
        VirtioMmioReg::QueueDeviceLow,
        (used_phys & 0xFFFFFFFF) as u32,
    );
    device.write(VirtioMmioReg::QueueDeviceHigh, (used_phys >> 32) as u32);
    device.write(VirtioMmioReg::QueueReady, 1);
}

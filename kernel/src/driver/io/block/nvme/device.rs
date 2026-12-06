use crate::{
    arch::arch::PageTable,
    driver::io::{
        block::{BlockDevice, BlockError, nvme::helpers::*},
        pci::{PCIBar, PCIDevice, enable_memory_and_bus_master},
    },
    println,
    util::wait_until,
};
use alloc::vec::Vec;
use spin::mutex::Mutex;

#[cfg(target_arch = "aarch64")]
use crate::arch::aarch64::paging::{alloc_dma_frame, dealloc_dma_frame, map_mmio};

#[cfg(target_arch = "x86_64")]
use crate::arch::x86_64::paging::{alloc_dma_frame, dealloc_dma_frame, map_mmio};

#[derive(Debug)]
pub struct NVMeDevice {
    pub bar0: PCIBar,
    pub regs: NVMeRegs,
    pub pci_device: PCIDevice,
    pub admin_sq: NVMeQueue,
    pub admin_cq: NVMeQueue,
    pub io_sq: NVMeQueue,
    pub io_cq: NVMeQueue,
    pub queues: Mutex<Queues>,
    pub sector_size: u32,
    pub capacity_sectors: u64,
    pub dstrd: u64,
    pub mdts: u64,
}

impl NVMeDevice {
    pub fn initialize(&mut self, mapper: &mut PageTable) -> bool {
        if !self.bar0.is_64bit || self.bar0.is_io {
            println!(
                "NVMe device initialization failed: BAR0 is not 64 bit or is I/O\nPCI Device: {:?}",
                self.pci_device
            );
            return false;
        }

        enable_memory_and_bus_master(
            self.pci_device.bus,
            self.pci_device.slot,
            self.pci_device.function,
        );
        map_mmio(self.bar0.base, mapper, self.bar0.size as u64);

        let version = self.regs.vs();
        let (major, minor) = (version >> 16, (version >> 8) & 0xFF);

        if (major, minor) < (1, 3) {
            println!(
                "NVMe device initialization failed: Device does not support NVMe 1.3\nPCI Device: {:?}",
                self.pci_device
            );
            return false;
        }

        let cap = self.regs.cap();
        // NVM command set support
        if (cap >> 37) & 1 != 1 {
            println!(
                "NVMe device initialization failed: Device does not support the NVM command set\nPCI Device: {:?}",
                self.pci_device
            );
            return false;
        }

        let mpsmin = (cap >> 48) & 0xF;
        let mpsmax = (cap >> 52) & 0xF;
        self.dstrd = (cap >> 32) & 0xF;

        let min_supported_mem_size = 1u64 << (12 + mpsmin);
        let max_supported_mem_size = 1u64 << (12 + mpsmax);

        if 4096 < min_supported_mem_size || 4096 > max_supported_mem_size {
            println!(
                "NVMe device initialization failed: Device does not support 4096 page size\nPCI Device: {:?}",
                self.pci_device
            );
            return false;
        }

        let Some((admin_cq_phys, admin_cq_virt)) = alloc_dma_frame() else {
            println!("NVMe device initialization failed: Failed allocating a DMA frame");
            return false;
        };

        self.admin_cq.phys = admin_cq_phys;
        self.admin_cq.virt = admin_cq_virt as u64;

        let Some((admin_sq_phys, admin_sq_virt)) = alloc_dma_frame() else {
            println!("NVMe device initialization failed: Failed allocating a DMA frame");
            return false;
        };

        self.admin_sq.phys = admin_sq_phys;
        self.admin_sq.virt = admin_sq_virt as u64;

        self.regs.set_cc(self.regs.cc() & 0); // reset

        if !wait_until(|| self.regs.csts() & 1 == 0, 100_000) {
            println!(
                "NVMe device initialization failed: Device did not process NVMe reset in time\nPCI Device: {:?}",
                self.pci_device
            );
            return false;
        };

        // only 52 most significant bits according to nvme spec??
        self.regs
            .set_aqa(((self.admin_cq.size as u32) << 16) | self.admin_sq.size as u32);
        self.regs.set_asq(self.admin_sq.phys & !0xFFF);
        self.regs.set_acq(self.admin_cq.phys & !0xFFF);

        let mut cc = self.regs.cc();

        const CLEAR_MASK: u32 = 0xF | (0xF << 7) | (1 << 11) | (3 << 14) | 1;

        cc &= !CLEAR_MASK;
        cc &= 0x0 << 3; // NVM command set
        cc &= 0x0 << 7; // set MPS to 4096 (exponent 0)
        cc &= 0x0 << 11; // round robin
        cc &= 0x0 << 14; // no shutdown notification

        cc |= 0x6 << 16; // 2^6 = 64 bytes
        cc |= 0x4 << 20; // 2^4 = 16 bytes
        cc |= 0x1; // enable

        self.regs.set_cc(cc);

        if !wait_until(|| self.regs.csts() & 1 == 1, 100_000) {
            println!(
                "NVMe device initialization failed: Device did not process NVMe re-enable in time\nPCI Device: {:?}",
                self.pci_device
            );
            return false;
        };

        if (self.regs.csts() >> 1) & 1 == 1 {
            println!(
                "NVMe device initialization failed: Device had fatal error during init\nPCI Device: {:?}",
                self.pci_device
            );
            return false;
        }

        if !self.create_io_queues() {
            println!(
                "NVMe device initialization failed: Creating I/O queues failed\nPCI Device: {:?}",
                self.pci_device
            );
            return false;
        }

        return true;
    }

    fn submit(&self, queue_sel: QueueSel, mut cmd: NVMeCommand) -> Result<(), BlockError> {
        let mut q = self.queues.lock();
        cmd.cdw0 = (cmd.cdw0 & !0xFFFF_0000) | ((q.next_cid as u32) << 16);
        q.next_cid = q.next_cid.wrapping_add(1);
        let Queues {
            admin_sq,
            admin_cq,
            io_sq,
            io_cq,
            ..
        } = &mut *q;
        let (sq_cur, cq_cur) = match queue_sel {
            QueueSel::Admin => (admin_sq, admin_cq),
            QueueSel::Io => (io_sq, io_cq),
        };

        let (sq, cq) = match queue_sel {
            QueueSel::Admin => (&self.admin_sq, &self.admin_cq),
            QueueSel::Io => (&self.io_sq, &self.io_cq),
        };

        let regs = self.regs.clone();
        let doorbell_stride = 4 << self.dstrd;
        let sq_slots = sq.size as usize + 1;
        let cq_slots = cq.size as usize + 1;

        unsafe {
            core::ptr::write_volatile((sq.virt as *mut NVMeCommand).add(sq_cur.tail as usize), cmd);
        }

        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        sq_cur.tail = (sq_cur.tail + 1) % sq_slots as u16;
        regs.set_sq_tdbl(sq.id as u64, doorbell_stride, sq_cur.tail as u32);

        let expected = cq_cur.phase;
        let head = cq_cur.head as usize;
        let cqe = cq.virt as *const u32;
        if !wait_until(
            || unsafe {
                ((core::ptr::read_volatile(cqe.add(head * 4 + 3)) >> 16) & 1) as u8
                    == expected as u8
            },
            1000_000_000,
        ) {
            return Err(BlockError::IOTimeout);
        }
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);

        let dw3 = unsafe { core::ptr::read_volatile(cqe.add(head * 4 + 3)) };
        let status = (dw3 >> 16) as u16;
        cq_cur.head = (head + 1) as u16 % (cq_slots as u16);
        if cq_cur.head == 0 {
            cq_cur.phase = !expected;
        }

        regs.set_cq_hdbl(cq.id as u64, doorbell_stride, cq_cur.head as u32);

        if status >> 1 != 0 {
            println!("NVMe command failed with status {:#06x}", status);
            return Err(BlockError::SystemError);
        }
        Ok(())
    }

    pub fn create_io_queues(&mut self) -> bool {
        const IO_QUEUE_ID: u16 = 1;

        let Some((io_cq_phys, io_cq_virt)) = alloc_dma_frame() else {
            println!("NVMe device initialization failed: Failed allocating a DMA frame");
            return false;
        };

        self.io_cq.phys = io_cq_phys;
        self.io_cq.virt = io_cq_virt as u64;

        let mut cmd = NVMeCommand::new(0x05, 0);
        cmd.nsid = 0;
        cmd.prp1 = io_cq_phys;
        cmd.cdw10 = IO_QUEUE_ID as u32 | ((self.io_cq.size as u32) << 16);
        cmd.cdw11 = 1; // physically contagious;

        if self.submit(QueueSel::Admin, cmd).is_err() {
            println!("NVMe device initialization failed: Creating I/O CQ failed");
            return false;
        }

        let Some((io_sq_phys, io_sq_virt)) = alloc_dma_frame() else {
            println!("NVMe device initialization failed: Failed allocating a DMA frame");
            return false;
        };

        self.io_sq.phys = io_sq_phys;
        self.io_sq.virt = io_sq_virt as u64;

        let mut cmd = NVMeCommand::new(0x01, 0);
        cmd.prp1 = io_sq_phys;
        cmd.cdw10 = IO_QUEUE_ID as u32 | ((self.io_sq.size as u32) << 16);
        cmd.cdw11 = 1 | ((IO_QUEUE_ID as u32) << 16); // physically contagious;

        if self.submit(QueueSel::Admin, cmd).is_err() {
            println!("NVMe device initialization failed: Creating I/O SQ failed");
            return false;
        }

        return true;
    }

    pub fn identify(&mut self) -> bool {
        let Some((buf_phys, buf_virt)) = alloc_dma_frame() else {
            return false;
        };

        let mut cmd = NVMeCommand::new(0x06, 0);
        cmd.nsid = 0;
        cmd.prp1 = buf_phys;
        cmd.cdw10 = 0x01;

        if self.submit(QueueSel::Admin, cmd).is_ok() {
            let mn = unsafe { core::slice::from_raw_parts(buf_virt as *const u8, 64) };
            let window = &mn[24..64];
            let len = window.iter().position(|&b| b == 0).unwrap_or(40);
            if let Ok(model) = core::str::from_utf8(&window[..len]) {
                println!("NVMe model: {}", model.trim());
            }
            self.mdts = 1 << (12 + unsafe { *(buf_virt as *const u8).add(77) });
        }

        let mut cmd = NVMeCommand::new(0x06, 0);
        cmd.nsid = 1;
        cmd.prp1 = buf_phys;
        cmd.cdw10 = 0x00;

        if let Some(error) = self.submit(QueueSel::Admin, cmd).err() {
            println!("NVMe Namespace IDENTIFY failed: {:?}", error);
            return false;
        }

        self.capacity_sectors = unsafe { (buf_virt as *const u64).read_unaligned() };

        let flbas = unsafe { *(buf_virt as *const u8).add(26) };
        let idx = flbas & 0xF;
        let ds = unsafe { *(buf_virt as *const u8).add(128 + 4 * idx as usize + 2) };
        self.sector_size = 1 << ds;

        return true;
    }
}

impl BlockDevice for NVMeDevice {
    fn read_sectors(&self, sector: u64, count: u32, buffer: &mut [u8]) -> Result<(), BlockError> {
        let ss = self.sector_size as u64;
        if count == 0 {
            return Ok(());
        }

        let total_bytes = count as u64 * ss;
        if buffer.len() < total_bytes as usize {
            return Err(BlockError::SystemError);
        }

        let mut chunk_sectors = 4096 / ss;
        if self.mdts != 0 && self.mdts < chunk_sectors * ss {
            chunk_sectors = (self.mdts / ss).max(1);
        }

        let total = count as u64;
        let frame_count = total.div_ceil(chunk_sectors);

        let mut frames = Vec::with_capacity(frame_count as usize);
        for _ in 0..frame_count {
            match alloc_dma_frame() {
                Some(frame) => frames.push(frame),
                None => {
                    for (phys, _) in &frames {
                        dealloc_dma_frame(*phys);
                    }
                    return Err(BlockError::SystemError);
                }
            }
        }

        let mut result = Ok(());
        for (n, (phys, _)) in frames.iter().enumerate() {
            let start = sector + n as u64 * chunk_sectors;
            let remaining = total - n as u64 * chunk_sectors;
            let mut cmd = NVMeCommand::new(0x02, 0);
            cmd.nsid = 1;
            cmd.cdw10 = start as u32;
            cmd.cdw11 = (start >> 32) as u32;
            cmd.cdw12 = chunk_sectors.min(remaining) as u32 - 1;
            cmd.prp1 = *phys;
            if let Err(error) = self.submit(QueueSel::Io, cmd) {
                result = Err(error);
                break;
            }
        }

        if result.is_ok() {
            let mut copied = 0u64;
            for (_, virt) in &frames {
                let n = core::cmp::min(4096, total_bytes - copied);
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        *virt,
                        buffer.as_mut_ptr().add(copied as usize),
                        n as usize,
                    );
                }
                copied += n;
            }
        }

        for (phys, _) in &frames {
            dealloc_dma_frame(*phys); // do not the memory leak
        }

        result
    }

    fn write_sectors(&self, sector: u64, count: u32, buffer: &[u8]) -> Result<(), BlockError> {
        let ss = self.sector_size as u64;
        if count == 0 {
            return Ok(());
        }

        let total_bytes = count as u64 * ss;
        if buffer.len() < total_bytes as usize {
            return Err(BlockError::SystemError);
        }

        let mut chunk_sectors = 4096 / ss;
        if self.mdts != 0 && self.mdts < chunk_sectors * ss {
            chunk_sectors = (self.mdts / ss).max(1);
        }

        let total = count as u64;
        let frame_count = total.div_ceil(chunk_sectors);

        let mut frames = Vec::with_capacity(frame_count as usize);
        for _ in 0..frame_count {
            match alloc_dma_frame() {
                Some(frame) => frames.push(frame),
                None => {
                    for (phys, _) in &frames {
                        dealloc_dma_frame(*phys);
                    }
                    return Err(BlockError::SystemError);
                }
            }
        }

        let mut copied = 0u64;
        for (_, virt) in &frames {
            let n = core::cmp::min(4096, total_bytes - copied);
            unsafe {
                core::ptr::copy_nonoverlapping(
                    buffer.as_ptr().add(copied as usize),
                    *virt,
                    n as usize,
                );
            }
            copied += n;
        }

        let mut result = Ok(());
        for (n, (phys, _)) in frames.iter().enumerate() {
            let start = sector + n as u64 * chunk_sectors;
            let remaining = total - n as u64 * chunk_sectors;
            let mut cmd = NVMeCommand::new(0x01, 0);
            cmd.nsid = 1;
            cmd.cdw10 = start as u32;
            cmd.cdw11 = (start >> 32) as u32;
            cmd.cdw12 = chunk_sectors.min(remaining) as u32 - 1;
            cmd.prp1 = *phys;
            if let Err(error) = self.submit(QueueSel::Io, cmd) {
                result = Err(error);
                break;
            }
        }

        for (phys, _) in &frames {
            dealloc_dma_frame(*phys);
        }

        result
    }

    fn sector_size(&self) -> u32 {
        self.sector_size
    }
    fn capacity_sectors(&self) -> u64 {
        self.capacity_sectors
    }
    fn device_type(&self) -> &str {
        "NVMe"
    }
}

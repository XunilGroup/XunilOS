use crate::{
    arch::arch::PageTable,
    driver::io::{
        block::{BlockDevice, BlockError},
        pci::{PCIBar, PCIDevice, enable_memory_and_bus_master},
    },
    println,
    util::wait_until,
};
use alloc::vec::Vec;

#[cfg(target_arch = "aarch64")]
use crate::arch::aarch64::paging::{alloc_dma_frame, map_mmio};

#[cfg(target_arch = "x86_64")]
use crate::arch::x86_64::paging::{MMIO_VIRT_BASE, alloc_dma_frame, map_mmio};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NVMeCommand {
    pub cdw0: u32, // bits 7:0 opcode, bits 31:16 command id
    pub nsid: u32, // cdw1
    pub cdw2: u32,
    pub cdw3: u32,
    pub mptr: u64, // cdw4-5, metadata pointer
    pub prp1: u64, // cdw6-7
    pub prp2: u64, // cdw8-9
    pub cdw10: u32,
    pub cdw11: u32,
    pub cdw12: u32,
    pub cdw13: u32,
    pub cdw14: u32,
    pub cdw15: u32,
}

impl NVMeCommand {
    fn new(opcode: u8, cid: u16) -> Self {
        NVMeCommand {
            cdw0: opcode as u32 | ((cid as u32) << 16),
            nsid: 0,
            cdw2: 0,
            cdw3: 0,
            mptr: 0,
            prp1: 0,
            prp2: 0,
            cdw10: 0,
            cdw11: 0,
            cdw12: 0,
            cdw13: 0,
            cdw14: 0,
            cdw15: 0,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NVMeCompletion {
    pub dw0: u32,
    pub dw1: u32,
    pub sq_head_and_id: u32, // low 16: SQ head pointer, high 16: SQ id
    pub cid_and_status: u32, // low 16: command id, high 16: status (bit 16 = phase tag)
}

#[repr(C)]
#[derive(Debug, Clone)]
pub struct NVMeQueue {
    phys: u64,
    virt: u64,
    size: u8,
    pub id: u16,
    pub head: u16,
    pub tail: u16,
    pub phase: bool,
}

#[derive(Debug, Clone)]
pub struct NVMeRegs {
    base: u64,
}

impl NVMeRegs {
    pub fn read32(&self, offset: u64) -> u32 {
        return unsafe { core::ptr::read_volatile((self.base + offset) as *const u32) };
    }

    pub fn write32(&self, offset: u64, data: u32) {
        unsafe { core::ptr::write_volatile((self.base + offset) as *mut u32, data) };
    }

    pub fn read64(&self, offset: u64) -> u64 {
        return unsafe { core::ptr::read_volatile((self.base + offset) as *const u64) };
    }

    pub fn write64(&self, offset: u64, data: u64) {
        unsafe { core::ptr::write_volatile((self.base + offset) as *mut u64, data) };
    }

    pub fn cap(&self) -> u64 {
        self.read64(0)
    }

    pub fn vs(&self) -> u32 {
        self.read32(0x08)
    }

    pub fn intms(&self) -> u32 {
        self.read32(0x0C)
    }

    pub fn intmc(&self) -> u32 {
        self.read32(0x10)
    }

    pub fn cc(&self) -> u32 {
        self.read32(0x14)
    }

    pub fn set_cc(&self, data: u32) {
        self.write32(0x14, data);
    }

    pub fn csts(&self) -> u32 {
        self.read32(0x1C)
    }

    pub fn aqa(&self) -> u32 {
        self.read32(0x24)
    }

    pub fn set_aqa(&self, data: u32) {
        self.write32(0x24, data)
    }

    pub fn asq(&self) -> u64 {
        self.read64(0x28)
    }

    pub fn set_asq(&self, data: u64) {
        self.write64(0x28, data)
    }

    pub fn acq(&self) -> u64 {
        self.read64(0x30)
    }

    pub fn set_acq(&self, data: u64) {
        self.write64(0x30, data)
    }

    pub fn sq_tdbl(&self, qid: u64, stride: u64) -> u32 {
        self.read32(0x1000 + (2 * qid) * stride)
    }

    pub fn set_sq_tdbl(&self, qid: u64, stride: u64, data: u32) {
        self.write32(0x1000 + (2 * qid) * stride, data)
    }

    pub fn cq_hdbl(&self, qid: u64, stride: u64) -> u32 {
        self.read32(0x1000 + (2 * qid + 1) * stride)
    }

    pub fn set_cq_hdbl(&self, qid: u64, stride: u64, data: u32) {
        self.write32(0x1000 + (2 * qid + 1) * stride, data)
    }
}

#[derive(Debug, Clone)]
pub struct NVMeDevice {
    pub bar0: PCIBar,
    pub regs: NVMeRegs,
    pub pci_device: PCIDevice,
    admin_sq: NVMeQueue,
    admin_cq: NVMeQueue,
    io_sq: NVMeQueue,
    io_cq: NVMeQueue,
    sector_size: u32,
    capacity_sectors: u64,
    dstrd: u64,
    next_cid: u16,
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

        cc |= 0x6 << 16; // 2^6 = 64 i/o sq entries
        cc |= 0x4 << 20; // 2^4 = 16 i/o cq entries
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

    fn submit(&mut self, cmd: &NVMeCommand) -> Result<(), BlockError> {
        let regs = self.regs.clone();
        let doorbell_stride = 4 << self.dstrd;
        let slots = self.admin_sq.size as usize + 1;

        unsafe {
            core::ptr::write_volatile(
                (self.admin_sq.virt as *mut NVMeCommand).add(self.admin_sq.tail as usize),
                *cmd,
            );
        }

        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        self.admin_sq.tail = (self.admin_sq.tail + 1) % slots as u16;
        regs.set_sq_tdbl(
            self.admin_sq.id as u64,
            doorbell_stride,
            self.admin_sq.tail as u32,
        );

        let expected = self.admin_cq.phase;
        let head = self.admin_cq.head as usize;
        let cqe = self.admin_cq.virt as *const u32;
        if !wait_until(
            || unsafe {
                ((core::ptr::read_volatile(cqe.add(head * 4 + 3)) >> 16) & 1) as u8
                    == expected as u8
            },
            10_000_000,
        ) {
            return Err(BlockError::IOTimeout);
        }
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);

        let dw3 = unsafe { core::ptr::read_volatile(cqe.add(head * 4 + 3)) };
        let status = (dw3 >> 16) as u16;
        self.admin_cq.head = (head + 1) as u16 % (slots as u16);
        if self.admin_cq.head == 0 {
            self.admin_cq.phase = !expected;
        }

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

        let mut cmd = NVMeCommand::new(0x05, self.next_cid);
        self.next_cid = self.next_cid.wrapping_add(1);
        cmd.nsid = 0;
        cmd.prp1 = io_cq_phys;
        cmd.cdw10 = IO_QUEUE_ID as u32 | ((self.io_cq.size as u32) << 16);
        cmd.cdw11 = 1; // physically contagious;
        if self.submit(&cmd).is_err() {
            println!("NVMe device initialization failed: Creating I/O CQ failed");
            return false;
        }

        let Some((io_sq_phys, io_sq_virt)) = alloc_dma_frame() else {
            println!("NVMe device initialization failed: Failed allocating a DMA frame");
            return false;
        };

        self.io_sq.phys = io_sq_phys;
        self.io_sq.virt = io_sq_virt as u64;

        let mut cmd = NVMeCommand::new(0x01, self.next_cid);
        self.next_cid = self.next_cid.wrapping_add(1);
        cmd.prp1 = io_sq_phys;
        cmd.cdw10 = IO_QUEUE_ID as u32 | ((self.io_sq.size as u32) << 16);
        cmd.cdw11 = 1 | ((IO_QUEUE_ID as u32) << 16); // physically contagious;
        if self.submit(&cmd).is_err() {
            println!("NVMe device initialization failed: Creating I/O SQ failed");
            return false;
        }

        return true;
    }

    pub fn identify(&mut self) -> bool {
        let Some((buf_phys, buf_virt)) = alloc_dma_frame() else {
            return false;
        };

        let mut cmd = NVMeCommand::new(0x06, self.next_cid);
        self.next_cid = self.next_cid.wrapping_add(1);
        cmd.nsid = 0;
        cmd.prp1 = buf_phys;
        cmd.cdw10 = 0x01;
        if self.submit(&cmd).is_ok() {
            let mn = unsafe { core::slice::from_raw_parts(buf_virt as *const u8, 64) };
            let window = &mn[24..64];
            let len = window.iter().position(|&b| b == 0).unwrap_or(40);
            if let Ok(model) = core::str::from_utf8(&window[..len]) {
                println!("NVMe model: {}", model.trim());
            }
        }

        let mut cmd = NVMeCommand::new(0x06, self.next_cid);
        self.next_cid = self.next_cid.wrapping_add(1);
        cmd.nsid = 1;
        cmd.prp1 = buf_phys;
        cmd.cdw10 = 0x00;
        if self.submit(&cmd).is_err() {
            println!("NVMe Namespace IDENTIFY failed");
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
        Err(BlockError::SystemError)
    }
    fn write_sectors(&self, sector: u64, count: u32, buffer: &[u8]) -> Result<(), BlockError> {
        Err(BlockError::SystemError)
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

pub fn discover_nvme(pci_devices: Vec<PCIDevice>, mapper: &mut PageTable) -> Vec<NVMeDevice> {
    let mut nvme_devices = Vec::new();

    for device in pci_devices {
        // NVme devices
        if device.class == 0x01 && device.subclass == 0x08 {
            println!("NVMe Drive found!");
            if let Some(bar0) = device.bars[0] {
                #[cfg(target_arch = "x86_64")]
                let mmio_virt_base = MMIO_VIRT_BASE;

                // TODO: make this work on aarch64
                #[cfg(target_arch = "aarch64")]
                let mmio_virt_base = 0;

                let mut nvme_device = NVMeDevice {
                    regs: NVMeRegs {
                        base: mmio_virt_base + bar0.base,
                    },
                    bar0: bar0,
                    pci_device: device,
                    capacity_sectors: 0,
                    sector_size: 0,
                    admin_cq: NVMeQueue {
                        phys: 0,
                        virt: 0,
                        size: 64 - 1,
                        phase: true,
                        id: 0,
                        head: 0,
                        tail: 0,
                    },
                    admin_sq: NVMeQueue {
                        phys: 0,
                        virt: 0,
                        size: 64 - 1,
                        phase: true,
                        id: 0,
                        head: 0,
                        tail: 0,
                    },
                    io_cq: NVMeQueue {
                        phys: 0,
                        virt: 0,
                        size: 64 - 1,
                        phase: true,
                        id: 1,
                        head: 0,
                        tail: 0,
                    },
                    io_sq: NVMeQueue {
                        phys: 0,
                        virt: 0,
                        size: 64 - 1,
                        phase: true,
                        id: 1,
                        head: 0,
                        tail: 0,
                    },
                    dstrd: 0,
                    next_cid: 0,
                };

                if !nvme_device.initialize(mapper) {
                    continue;
                };

                // accurate capacity and sector size is required for RW ops
                if !nvme_device.identify() {
                    continue;
                };

                nvme_devices.push(nvme_device);
            }
        }
    }

    return nvme_devices;
}

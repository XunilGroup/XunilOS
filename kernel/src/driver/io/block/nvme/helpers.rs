#[derive(Debug, Default)]
pub struct QueueCursor {
    pub head: u16,
    pub tail: u16,
    pub phase: bool,
}

#[derive(Debug)]
pub struct Queues {
    pub admin_sq: QueueCursor,
    pub admin_cq: QueueCursor,
    pub io_sq: QueueCursor,
    pub io_cq: QueueCursor,
    pub next_cid: u16,
}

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
    pub fn new(opcode: u8, cid: u16) -> Self {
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
    pub phys: u64,
    pub virt: u64,
    pub size: u8,
    pub id: u16,
}

#[derive(Debug, Clone)]
pub struct NVMeRegs {
    pub base: u64,
}

pub enum QueueSel {
    Admin,
    Io,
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

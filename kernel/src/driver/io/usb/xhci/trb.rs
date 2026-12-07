// TRB types
pub const TRB_TYPE_NORMAL: u32 = 1 << 10;
pub const TRB_TYPE_SETUP: u32 = 2 << 10;
pub const TRB_TYPE_DATA: u32 = 3 << 10;
pub const TRB_TYPE_STATUS: u32 = 4 << 10;
pub const TRB_TYPE_LINK: u32 = 6 << 10;

// generic flags
pub const TRB_CYCLE: u32 = 1 << 0;
pub const TRB_ISP: u32 = 1 << 2;
pub const TRB_CHAIN: u32 = 1 << 4;
pub const TRB_IOC: u32 = 1 << 5;
pub const TRB_IDT: u32 = 1 << 6;

// setup TRB
pub const TRB_DATA_OUT: u32 = 2 << 16;
pub const TRB_DATA_IN: u32 = 3 << 16;

// status/data TRB
pub const TRB_DIRECTION_IN: u32 = 1 << 16;

// completion codes
#[repr(u8)]
pub enum CompletionCode {
    Success = 1,
    DataBufferError = 2,
    BabbleDetected = 3,
    USBTransactionError = 4,
    TRBError = 5,
    StallError = 6,
    ResourceError = 7,
    ShortPacket = 13,
    CommandRingStopped = 24,
    CommandAborted = 25,
}

#[repr(C)]
pub struct TRB {
    pub dw0: u32,
    pub dw1: u32,
    pub dw2: u32,
    pub dw3: u32,
}

pub fn normal_trb(buf_phys: u64, length: u32, flags: u32) -> TRB {
    TRB {
        dw0: buf_phys as u32,
        dw1: (buf_phys >> 32) as u32,
        dw2: length,
        dw3: TRB_TYPE_NORMAL | flags,
    }
}

pub fn setup_trb(
    request_type: u8,
    request: u8,
    value: u16,
    index: u16,
    length: u16,
    cycle: bool,
    data_dir: Option<bool>,
) -> TRB {
    let mut dw3 = TRB_TYPE_SETUP | TRB_IDT;
    if cycle {
        dw3 |= TRB_CYCLE;
    }
    if let Some(is_in) = data_dir {
        dw3 |= if is_in { TRB_DATA_IN } else { TRB_DATA_OUT };
    }

    TRB {
        dw0: request_type as u32 | (request as u32) << 8 | (value as u32) << 16,
        dw1: index as u32 | (length as u32) << 16,
        dw2: 8,
        dw3,
    }
}

pub fn data_trb(buf_phys: u64, length: u32, flags: u32) -> TRB {
    TRB {
        dw0: buf_phys as u32,
        dw1: (buf_phys >> 32) as u32,
        dw2: length,
        dw3: TRB_TYPE_DATA | flags,
    }
}

pub fn status_trb(flags: u32) -> TRB {
    TRB {
        dw0: 0,
        dw1: 0,
        dw2: 0,
        dw3: TRB_TYPE_STATUS | flags,
    }
}

pub fn link_trb(segment_ptr: u64, interrupter_target: u16, toggle_cycle: bool, flags: u32) -> TRB {
    let mut dw2 = (interrupter_target & (0x1FF << 2)) as u32;

    if toggle_cycle {
        dw2 |= 0b10
    }

    TRB {
        dw0: segment_ptr as u32,
        dw1: (segment_ptr >> 32) as u32,
        dw2,
        dw3: TRB_TYPE_LINK | flags,
    }
}

// NOTE: AI-generated, not writing down by hand

#[repr(C)]
#[derive(Clone, Copy)]
pub struct InputControlCtx {
    pub drop_flags: u32,
    pub add_flags: u32,
    pub reserved: [u32; 6],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SlotCtx {
    pub dev_info: u32, // Route String [19:0] | Speed [23:20] | MTT [25] | Hub [26] | Ctx Entries [31:27]
    pub dev_info2: u32, // Max Exit Latency [15:0] | Root Hub Port [23:16]
    pub tt_info: u32,  // set to 0 for root hub devices
    pub dev_state: u32, // Device Address [7:0] | Slot State [31:27]
    pub reserved: [u32; 4],
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct EpCtx {
    pub ep_info: u32, // EP State [2:0] | Mult [9:8] | Max PStreams [14:10] | LSA [15] | Interval [23:16]
    pub ep_info2: u32, // Force Event [0] | Error Count [2:1] | EP Type [5:3] | Max Burst [15:8] | Max Packet [31:16]
    pub deq_ptr: u64,  // cycle bit in bit 0
    pub tx_info: u32,  // Avg TRB Length [15:0] | Max ESIT Payload [31:16]
    pub reserved: [u32; 3],
}

// InputControlCtx + SlotCtx + 31 * EpCtx = 1056 bytes (pad to 2048)
#[repr(C)]
pub struct DeviceCtx {
    pub input_control: InputControlCtx,
    pub slot: SlotCtx,
    pub eps: [EpCtx; 31],
}

pub const SLOT_ROUTE_STRING_MASK: u32 = 0x000F_FFFF;
pub const SLOT_SPEED_MASK: u32 = 0x00F0_0000;
pub const SLOT_SPEED_FULL: u32 = 0 << 20;
pub const SLOT_SPEED_LOW: u32 = 1 << 20;
pub const SLOT_SPEED_HIGH: u32 = 2 << 20;
pub const SLOT_SPEED_SUPER: u32 = 3 << 20;
pub const SLOT_MTT: u32 = 1 << 25;
pub const SLOT_HUB: u32 = 1 << 26;
pub const SLOT_CTX_ENTRIES_MASK: u32 = 0xF800_0000;

pub const SLOT_ROOT_HUB_PORT_MASK: u32 = 0x00FF_0000;

pub const SLOT_DEV_ADDR_MASK: u32 = 0x0000_00FF;
pub const SLOT_STATE_MASK: u32 = 0xF800_0000;
pub const SLOT_STATE_DISABLED: u32 = 0 << 27;
pub const SLOT_STATE_DEFAULT: u32 = 1 << 27;
pub const SLOT_STATE_ADDRESSED: u32 = 2 << 27;
pub const SLOT_STATE_CONFIGURED: u32 = 3 << 27;

pub const EP_STATE_MASK: u32 = 0x7;
pub const EP_STATE_DISABLED: u32 = 0;
pub const EP_STATE_RUNNING: u32 = 1;
pub const EP_STATE_HALTED: u32 = 2;
pub const EP_STATE_STOPPED: u32 = 3;
pub const EP_STATE_ERROR: u32 = 4;

pub const EP_INTERVAL_MASK: u32 = 0x00FF_0000;

pub const EP_TYPE_MASK: u32 = 0x38;
pub const EP_TYPE_ISOC_OUT: u32 = 1 << 3;
pub const EP_TYPE_BULK_OUT: u32 = 2 << 3;
pub const EP_TYPE_INT_OUT: u32 = 3 << 3;
pub const EP_TYPE_CTRL: u32 = 4 << 3;
pub const EP_TYPE_ISOC_IN: u32 = 5 << 3;
pub const EP_TYPE_BULK_IN: u32 = 6 << 3;
pub const EP_TYPE_INT_IN: u32 = 7 << 3;

pub const EP_MAX_PACKET_MASK: u32 = 0xFFFF_0000;

pub const CTX_FLAG_SLOT: u32 = 1 << 0;
pub const CTX_FLAG_EP0: u32 = 1 << 1;

pub const fn ep_flag(ep_index: u8) -> u32 {
    1 << (ep_index as u32 + 1)
}

pub fn set_slot_device_context(dcba_virt: u64, slot: u8, device_ctx_phys: u64) {
    unsafe {
        core::ptr::write_volatile((dcba_virt + slot as u64 * 8) as *mut u64, device_ctx_phys);
    }
}

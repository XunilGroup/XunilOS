use crate::driver::io::usb::xhci::trb::TRB;

pub enum XHCIEvent {
    TransferEvent {
        trb_ptr: u64,
        completion_code: u8,
        residue: u32,
        slot_id: u8,
        ep_index: u8,
    },
    CommandCompletionEvent {
        cmd_trb_ptr: u64,
        completion_code: u8,
        parameter: u32,
        slot_id: u8,
    },
    PortStatusChange {
        port_id: u8,
    },
    Unknown(u32),
}

// completion codes
#[repr(u8)]
#[derive(Debug)]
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

pub fn parse_event(trb: TRB) -> XHCIEvent {
    let event_type = (trb.dw3 >> 10) & 0x3F;
    let slot_id = ((trb.dw3 >> 24) & 0xFF) as u8;

    match event_type {
        32 => XHCIEvent::TransferEvent {
            trb_ptr: (trb.dw0 as u64) | ((trb.dw1 as u64) << 32),
            residue: trb.dw2 & 0xFFFFFF,
            completion_code: (trb.dw2 >> 24) as u8,
            slot_id,
            ep_index: (((trb.dw3 >> 16) & 0x1F) as u8).wrapping_sub(1),
        },
        33 => XHCIEvent::CommandCompletionEvent {
            cmd_trb_ptr: (trb.dw0 as u64) | ((trb.dw1 as u64) << 32),
            completion_code: (trb.dw2 >> 24) as u8,
            parameter: trb.dw2 & 0xFFFFFF,
            slot_id,
        },
        34 => XHCIEvent::PortStatusChange {
            port_id: (trb.dw0 >> 24) as u8,
        },
        _ => XHCIEvent::Unknown(event_type),
    }
}

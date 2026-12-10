use alloc::sync::Arc;
use spin::mutex::Mutex;

use crate::driver::io::usb::xhci::{regs::XHCIRegs, ring::Ring};

pub struct XHCIDevice {
    pub regs: XHCIRegs,
    pub slot_id: u8,
    pub ep_in: u8,
    pub ep_out: u8,
    pub bulk_in: Ring,
    pub bulk_out: Ring,
    pub event_ring: Arc<Mutex<Ring>>,
}

impl XHCIDevice {
    pub fn initialize(&mut self) {}
}

use crate::driver::io::usb::xhci::trb::{TRB, link_trb};

pub struct Ring {
    pub enqueue: u16,
    pub dequeue: u16,
    pub phys: u64,
    pub virt: u64,
    pub cycle_state: bool,
}
impl Ring {
    pub fn new(phys: u64, virt: u64, trb_count: usize) -> Ring {
        unsafe {
            for i in 0..trb_count {
                core::ptr::write_volatile(
                    (virt as usize + i * size_of::<TRB>()) as *mut TRB,
                    TRB {
                        dw0: 0,
                        dw1: 0,
                        dw2: 0,
                        dw3: 0,
                    },
                );
            }
        }

        unsafe {
            core::ptr::write_volatile(
                (virt as usize + (trb_count - 1) * size_of::<TRB>()) as *mut TRB,
                link_trb(phys, 0, true, 0),
            );
        }

        Self {
            enqueue: 0,
            dequeue: 0,
            phys,
            virt,
            cycle_state: true,
        }
    }
}

use crate::driver::io::usb::xhci::{
    event::{XHCIEvent, parse_event},
    regs::XHCIRegs,
    trb::{TRB, TRB_CYCLE, link_trb},
};

pub struct Ring {
    pub enqueue: u16,
    pub dequeue: u16,
    pub phys: u64,
    pub virt: u64,
    pub cycle_state: bool,
    pub trb_count: u16,
}
impl Ring {
    pub fn new(phys: u64, virt: u64, trb_count: u16) -> Ring {
        unsafe {
            for i in 0..trb_count {
                core::ptr::write_volatile(
                    (virt as usize + i as usize * size_of::<TRB>()) as *mut TRB,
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
                (virt as usize + (trb_count as usize - 1) * size_of::<TRB>()) as *mut TRB,
                link_trb(phys, 0, true, 0),
            );
        }

        Self {
            enqueue: 0,
            dequeue: 0,
            phys,
            virt,
            cycle_state: true,
            trb_count,
        }
    }

    pub fn enqueue(&mut self, regs: &XHCIRegs, trb: TRB) {
        unsafe {
            core::ptr::write_volatile(
                (self.virt as usize + self.enqueue as usize * size_of::<TRB>()) as *mut TRB,
                trb,
            )
        };
        self.enqueue = (self.enqueue + 1) % self.trb_count;
        if self.enqueue == 0 {
            self.cycle_state = !self.cycle_state;
        }
        regs.ring_command_doorbell();
    }

    pub fn dequeue(&mut self, regs: &XHCIRegs) -> Option<XHCIEvent> {
        let trb = unsafe {
            core::ptr::read_volatile(
                (self.virt as usize + self.dequeue as usize * size_of::<TRB>()) as *const TRB,
            )
        };

        if trb.dw3 & TRB_CYCLE == 1 {
            self.dequeue = (self.dequeue + 1) % self.trb_count;

            if self.dequeue == 0 {
                self.cycle_state = !self.cycle_state;
            }

            regs.set_erdp(
                (self.phys + (self.dequeue as u64 * size_of::<TRB>() as u64))
                    | self.cycle_state as u64,
            );

            return Some(parse_event(trb));
        } else {
            return None;
        }
    }
}

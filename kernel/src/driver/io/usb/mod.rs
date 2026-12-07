use alloc::vec::Vec;

#[cfg(target_arch = "x86_64")]
use crate::arch::x86_64::paging::MMIO_VIRT_BASE;
use crate::{
    arch::arch::PageTable,
    driver::io::{
        pci::PCIDevice,
        usb::xhci::{XHCIController, ring::Ring},
    },
    println,
};

pub mod mass_storage;
pub mod xhci;

pub fn discover_xhci(pci_devices: Vec<PCIDevice>, mapper: &mut PageTable) {
    let mut xhci_controllers = Vec::<XHCIController>::with_capacity(64);
    for device in pci_devices {
        if device.class == 0x0C && device.subclass == 0x03 {
            if device.prog_if == 0x30 {
                if let Some(bar0) = device.bars[0] {
                    #[cfg(target_arch = "x86_64")]
                    let mmio_virt_base = MMIO_VIRT_BASE;

                    // TODO: make this work on aarch64
                    #[cfg(target_arch = "aarch64")]
                    let mmio_virt_base = 0;

                    let mut xhci_controller = XHCIController {
                        bar0,
                        pci_device: device,
                        regs: xhci::regs::XHCIRegs {
                            base: mmio_virt_base + bar0.base,
                            caplength: 0,
                            dboff: 0,
                            rtsoff: 0,
                        },
                        max_slots: 0,
                        max_ports: 0,
                        command_ring: Ring {
                            enqueue: 0,
                            dequeue: 0,
                            virt: 0,
                            phys: 0,
                            cycle_state: false,
                            trb_count: 0,
                        },
                        event_ring: Ring {
                            enqueue: 0,
                            dequeue: 0,
                            virt: 0,
                            phys: 0,
                            cycle_state: false,
                            trb_count: 0,
                        },
                        dcba_phys: 0,
                        dcba_virt: 0,
                    };

                    if !xhci_controller.initialize(mapper) {
                        continue;
                    };

                    xhci_controllers.push(xhci_controller);

                    println!(
                        "XHCI controller found and reset at bus {} slot {}",
                        device.bus, device.slot,
                    );
                }
            }
        }
    }
}
pub fn discover_mass_storage() {}

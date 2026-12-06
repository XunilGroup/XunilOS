use crate::{
    arch::arch::PageTable,
    driver::io::{
        block::nvme::{device::NVMeDevice, helpers::*},
        pci::PCIDevice,
    },
    println,
};
use alloc::vec::Vec;
use spin::mutex::Mutex;

#[cfg(target_arch = "x86_64")]
use crate::arch::x86_64::paging::MMIO_VIRT_BASE;

pub mod device;
pub mod helpers;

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
                        size: 255,
                        id: 0,
                    },
                    admin_sq: NVMeQueue {
                        phys: 0,
                        virt: 0,
                        size: 63,
                        id: 0,
                    },
                    io_cq: NVMeQueue {
                        phys: 0,
                        virt: 0,
                        size: 255,
                        id: 1,
                    },
                    io_sq: NVMeQueue {
                        phys: 0,
                        virt: 0,
                        size: 63,
                        id: 1,
                    },
                    dstrd: 0,
                    queues: Mutex::new(Queues {
                        admin_sq: QueueCursor {
                            head: 0,
                            tail: 0,
                            phase: true,
                        },
                        admin_cq: QueueCursor {
                            head: 0,
                            tail: 0,
                            phase: true,
                        },
                        io_sq: QueueCursor {
                            head: 0,
                            tail: 0,
                            phase: true,
                        },
                        io_cq: QueueCursor {
                            head: 0,
                            tail: 0,
                            phase: true,
                        },
                        next_cid: 0,
                    }),
                    mdts: 0,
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

use core::hint::spin_loop;

use crate::{
    arch::arch::PageTable,
    driver::io::{
        pci::{PCIBar, PCIDevice, enable_memory_and_bus_master},
        usb::xhci::{
            regs::{XHCIPortRegs, XHCIRegs},
            ring::Ring,
        },
    },
    println,
    util::wait_until,
};

#[cfg(target_arch = "aarch64")]
use crate::arch::aarch64::paging::{alloc_dma_frame, map_mmio};

#[cfg(target_arch = "x86_64")]
use crate::arch::x86_64::paging::{alloc_dma_frame, map_mmio};

pub mod context;
pub mod device;
pub mod event;
pub mod regs;
pub mod ring;
pub mod trb;

pub struct XHCIController {
    pub bar0: PCIBar,
    pub pci_device: PCIDevice,
    pub regs: XHCIRegs,
    pub max_slots: u8,
    pub max_ports: u8,
    pub command_ring: Ring,
    pub event_ring: Ring,
    pub dcba_phys: u64,
    pub dcba_virt: u64,
}

impl XHCIController {
    pub fn initialize(&mut self, mapper: &mut PageTable) -> bool {
        if self.bar0.is_io {
            println!(
                "Failed to initialize XHCI Controller: BAR0 is I/O\nPCI Device: {:?}",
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

        let cap = self.regs.caplength();
        let version = (cap >> 16) & 0xFFFF;
        let major = ((version >> 8) & 0xF) as u8;
        let minor = ((version >> 4) & 0xF) as u8;

        if (major, minor) < (1, 0) {
            println!(
                "Failed to initialize XHCI Controller: Unsupported HC version: {}.{}\nPCI Device: {:?}",
                major, minor, self.pci_device
            );
            return false;
        }

        println!("XHCI Controller Version: {}.{}", major, minor);

        self.regs.set_dboff();
        self.regs.set_rtsoff();

        // halt controller
        self.regs.set_usbcmd(self.regs.usbcmd() & !1);

        if !wait_until(|| self.regs.usbsts() & 1 == 1, 10_000_000) {
            println!(
                "Failed to initialize XHCI Controller: Controller did not halt in time\nPCI Device: {:?}",
                self.pci_device
            );
            return false;
        };

        // reset controller
        self.regs.set_usbcmd(self.regs.usbcmd() | 0b10);

        if !wait_until(|| (self.regs.usbcmd() >> 1) & 1 == 0, 10_000_000) {
            println!(
                "Failed to initialize XHCI Controller: Controller did not reset in time\nPCI Device: {:?}",
                self.pci_device
            );
            return false;
        };

        if !wait_until(|| (self.regs.usbsts() >> 2) & 1 == 0, 10_000_000) {
            println!(
                "Failed to initialize XHCI Controller: Controller did not reset in time\nPCI Device: {:?}",
                self.pci_device
            );
            return false;
        };

        let pagesize = self.regs.pagesize();

        if pagesize != 4096 {
            println!(
                "Failed to initialize XHCI Controller: Only 4096 pagesize is supported, got: {}\nPCI Device: {:?}",
                pagesize, self.pci_device
            );
            return false;
        }

        let hcsparams1 = self.regs.hcsparams1();
        self.max_slots = hcsparams1 as u8;
        self.max_ports = (hcsparams1 >> 24) as u8;

        let mut frames: [(u64, *mut u8); 6] = [(0, 0 as *mut u8); 6];
        for n in 0..4 {
            if let Some(frame) = alloc_dma_frame() {
                frames[n] = frame;
            } else {
                println!(
                    "Failed to initialize XHCI Controller: Could not allocate DMA frame\nPCI Device: {:?}",
                    self.pci_device
                );
                return false;
            }
        }

        let (command_ring_phys, command_ring_virt) = frames[0];
        let (event_ring_phys, event_ring_virt) = frames[1];
        let (erst_phys, erst_virt) = frames[2];
        let (dcba_phys, dcba_virt) = frames[3];

        self.command_ring = Ring::new(command_ring_phys, command_ring_virt as u64, 256);
        self.event_ring = Ring::new(event_ring_phys, event_ring_virt as u64, 256);

        unsafe {
            core::ptr::write(erst_virt as *mut u64, event_ring_phys);
            core::ptr::write((erst_virt as u64 + 8) as *mut u64, 256);
        };

        self.dcba_phys = dcba_phys;
        self.dcba_virt = dcba_virt as u64;

        self.regs.set_dcbaap(dcba_phys);
        self.regs.set_crcr(command_ring_phys | 1);
        self.regs.set_config(self.max_slots as u32);
        self.regs.set_erstba(erst_phys);
        self.regs.set_erstsz(1);
        self.regs.set_erdp(event_ring_phys | 1 | (1 << 3));

        self.regs.set_usbcmd(self.regs.usbcmd() | 1);

        if !wait_until(|| self.regs.usbsts() & 1 == 0, 100_000) {
            println!(
                "Failed to initialize XHCI Controller: Controller did not start in time\nPCI Device: {:?}",
                self.pci_device
            );
            return false;
        };

        self.initialize_ports();

        return true;
    }

    pub fn initialize_ports(&self) {
        println!("Initializing {} ports", self.max_ports);

        for i in 0..self.max_ports {
            let port = self.regs.port(i);
            port.set_portsc(port.portsc() | (1 << 4)); // power on
        }

        for _ in 0..1_000_000 {
            spin_loop();
        }

        for i in 0..self.max_ports {
            let port = self.regs.port(i);

            // check if device is connected
            if port.portsc() & 1 == 0 {
                continue;
            } else {
                println!("Port {}: Device is connected", i);
            }

            port.set_portsc(port.portsc() | (1 << 6)); // reset

            if !wait_until(|| (port.portsc() >> 19) & 1 == 0, 1_000_000) {
                println!("Port {}: Reset change did not trigger in time", i);
                continue;
            }

            if !wait_until(|| (port.portsc() >> 1) & 1 == 1, 1_000_000) {
                println!("Port {}: Port enable did not trigger in time", i);
                continue;
            }

            self.initialize_port(i, port);
        }
    }

    pub fn initialize_port(&self, index: u8, port: XHCIPortRegs) {
        // wait for connection
        if !wait_until(|| port.portsc() & 1 == 1, 1_000_000) {
            println!("Port {}: Port did not connect in time", index);
            return;
        }

        println!(
            "Succesfully initialized XHCI port {} (Speed: {})",
            index,
            match (port.portsc() >> 10) & 0xF {
                1 => "Full Speed (12 Mbps)",
                2 => "Low Speed (1.5 Mbps)",
                3 => "High Speed (480 Mbps)",
                4 => "SuperSpeed (5Gbps)",
                _ => "Unknown",
            }
        )
    }
}

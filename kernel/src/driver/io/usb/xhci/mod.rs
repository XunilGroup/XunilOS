use core::{hint::spin_loop, mem::transmute};

use alloc::{sync::Arc, vec::Vec};
use spin::mutex::Mutex;

use crate::{
    arch::arch::PageTable,
    driver::io::{
        pci::{PCIBar, PCIDevice, enable_memory_and_bus_master},
        usb::xhci::{
            context::{
                DeviceCtx, EP_STATE_MASK, EP_STATE_RUNNING, EP_TYPE_BULK_IN, EP_TYPE_BULK_OUT,
                EpCtx, InputControlCtx, SlotCtx, set_slot_device_context,
            },
            device::XHCIDevice,
            event::{CompletionCode, XHCIEvent},
            regs::{XHCIPortRegs, XHCIRegs},
            ring::Ring,
            trb::{
                TRB_DIRECTION_IN, TRB_IOC, address_device_command_trb,
                configure_endpoint_command_trb, data_trb, enable_slot_command_trb, setup_trb,
                status_trb,
            },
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
    pub event_ring: Arc<Mutex<Ring>>,
    pub dcba_phys: u64,
    pub dcba_virt: u64,
    pub devices: Vec<XHCIDevice>,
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
        self.event_ring = Arc::new(Mutex::new(Ring::new(
            event_ring_phys,
            event_ring_virt as u64,
            256,
        )));

        unsafe {
            core::ptr::write(erst_virt as *mut u64, event_ring_phys);
            core::ptr::write((erst_virt as u64 + 8) as *mut u64, 256);
        };

        self.dcba_phys = dcba_phys;
        self.dcba_virt = dcba_virt as u64;

        self.regs.set_dcbaap(dcba_phys);
        self.regs.set_crcr(command_ring_phys | 1);
        self.regs.set_config(self.max_slots as u32);
        self.regs.set_erstsz(1);
        self.regs.set_erstba(erst_phys);
        self.regs.set_erdp(event_ring_phys);

        self.regs.set_usbcmd(self.regs.usbcmd() | 1);

        if !wait_until(|| self.regs.usbsts() & 1 == 0, 100_000) {
            println!(
                "Failed to initialize XHCI Controller: Controller did not start in time\nPCI Device: {:?}",
                self.pci_device
            );
            return false;
        };

        println!(
            "XHCI controller found and reset at bus {} slot {}",
            self.pci_device.bus, self.pci_device.slot,
        );

        self.initialize_ports();

        return true;
    }

    pub fn initialize_ports(&mut self) {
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

    pub fn command_transfer(
        &self,
        ep0_transfer_ring: &mut Ring,
        slot_id: u16,
        request_type: u8,
        request: u8,
        value: u16,
        index: u16,
        length: u16,
        data_dir: Option<bool>,
    ) -> Option<u64> {
        if data_dir.is_some() && length > 4096 {
            panic!("buf length is too large for command transfer");
        }

        let mut event_ring = self.event_ring.lock();
        ep0_transfer_ring.enqueue(setup_trb(
            request_type,
            request,
            value,
            index,
            length,
            data_dir,
        ));

        let mut buf_virt_outside = 0u64;

        if data_dir.is_some() {
            let Some((buf_phys, buf_virt)) = alloc_dma_frame() else {
                return None;
            };

            buf_virt_outside = buf_virt as u64;

            ep0_transfer_ring.enqueue(data_trb(buf_phys, length as u32, 0, data_dir));
        };

        let mut status_flags = TRB_IOC;

        if data_dir != Some(true) {
            status_flags |= TRB_DIRECTION_IN;
        }

        ep0_transfer_ring.enqueue(status_trb(status_flags));

        self.regs.ring_doorbell(slot_id, 1);

        let mut i = 0;
        loop {
            if i >= 10_000_000 {
                break;
            }

            #[allow(unused_variables)]
            if let Some(event) = event_ring.dequeue(&self.regs) {
                match event {
                    XHCIEvent::TransferEvent {
                        trb_ptr,
                        completion_code,
                        residue,
                        slot_id,
                        ep_index,
                    } => match unsafe { transmute::<u8, CompletionCode>(completion_code) } {
                        CompletionCode::Success => {
                            return Some(buf_virt_outside);
                        }
                        _ => {
                            println!(
                                "Command transfer error, completion code: {}",
                                completion_code
                            );
                            return None;
                        }
                    },
                    _ => continue,
                }
            }

            i += 1;
        }

        return None;
    }

    pub fn initialize_port(&mut self, index: u8, port: XHCIPortRegs) {
        // wait for connection
        if !wait_until(|| port.portsc() & 1 == 1, 1_000_000) {
            println!("Port {}: Port did not connect in time", index);
            return;
        }

        self.command_ring.enqueue(enable_slot_command_trb());
        self.regs.ring_command_doorbell();

        let mut event_ring = self.event_ring.lock();

        let mut enabled_slot_id: u8 = 0;
        let mut i = 0;
        loop {
            if i >= 10_000_000 {
                break;
            }

            #[allow(unused_variables)]
            if let Some(event) = event_ring.dequeue(&self.regs) {
                match event {
                    XHCIEvent::CommandCompletionEvent {
                        cmd_trb_ptr,
                        completion_code,
                        parameter,
                        slot_id,
                    } => match unsafe { transmute::<u8, CompletionCode>(completion_code) } {
                        CompletionCode::Success => enabled_slot_id = slot_id,
                        _ => {
                            println!(
                                "Port {} error: Enabling a slot got completion code: {}",
                                index, completion_code
                            );
                            return;
                        }
                    },
                    _ => continue,
                }
                break;
            }

            i += 1;
        }

        if enabled_slot_id == 0 {
            println!(
                "Port {} error: Enabling a slot did not get a completion response in time",
                index
            );
            return;
        }

        let Some((input_ctx_phys, input_ctx_virt)) = alloc_dma_frame() else {
            println!("Port {} error: Could not allocate DMA frame", index);
            return;
        };

        let Some((output_ctx_phys, output_ctx_virt)) = alloc_dma_frame() else {
            println!("Port {} error: Could not allocate DMA frame", index);
            return;
        };

        let Some((transfer_ring_phys, transfer_ring_virt)) = alloc_dma_frame() else {
            println!("Port {} error: Could not allocate DMA frame", index);
            return;
        };

        let mut ep0_tranfer_ring = Ring::new(transfer_ring_phys, transfer_ring_virt as u64, 256);

        let device_speed = (port.portsc() >> 10) & 0xF;
        let max_packet_size: u16 = match device_speed {
            1 => 8,
            2 => 8,
            3 => 64,
            4 => 512,
            _ => 64,
        };

        let mut eps = [EpCtx::default(); 31];
        eps[0] = EpCtx {
            ep_info: 1,
            ep_info2: (4 << 3) | ((max_packet_size as u32) << 16) | (3 << 1), // control EP type, Error count = 3
            deq_ptr: transfer_ring_phys | 1,
            tx_info: max_packet_size as u32,
            reserved: [0u32; 3],
        };

        let encoded_speed = match device_speed {
            1 => 0,
            2 => 1,
            3 => 2,
            4 => 3,
            _ => return,
        };

        unsafe {
            core::ptr::write(
                input_ctx_virt as *mut DeviceCtx,
                DeviceCtx {
                    input_control: InputControlCtx {
                        drop_flags: 0,
                        add_flags: 0b11,
                        reserved: [0u32; 6],
                    },
                    slot: SlotCtx {
                        dev_info: ((encoded_speed & 0xF) << 20),
                        dev_info2: ((index as u32 + 1) << 16),
                        tt_info: 0,
                        dev_state: 0,
                        reserved: [0u32; 4],
                    },
                    eps,
                },
            )
        }
        set_slot_device_context(self.dcba_virt, enabled_slot_id, output_ctx_phys);

        self.command_ring.enqueue(address_device_command_trb(
            input_ctx_phys,
            false,
            enabled_slot_id,
        ));
        self.regs.ring_command_doorbell();

        let mut device_addr: u8 = 0;
        let mut i = 0;
        loop {
            if i >= 10_000_000 {
                break;
            }

            #[allow(unused_variables)]
            if let Some(event) = event_ring.dequeue(&self.regs) {
                match event {
                    XHCIEvent::CommandCompletionEvent {
                        cmd_trb_ptr,
                        completion_code,
                        parameter,
                        slot_id,
                    } => match unsafe { transmute::<u8, CompletionCode>(completion_code) } {
                        CompletionCode::Success => {
                            if slot_id != enabled_slot_id {
                                continue;
                            }

                            device_addr =
                                unsafe { (*(output_ctx_virt as *const SlotCtx)).dev_state as u8 };
                        }
                        _ => {
                            println!(
                                "Port {} error: Requesting device address got completion code: {}",
                                index, completion_code
                            );
                            return;
                        }
                    },
                    _ => continue,
                }
                break;
            }

            i += 1;
        }

        println!("Device Addr: {}", device_addr);

        let base = output_ctx_virt as *const u8;
        unsafe {
            let ep0 = (base.add(32)) as *const EpCtx;
            if (*ep0).ep_info & EP_STATE_MASK != EP_STATE_RUNNING {
                println!("Port {} error: EP0 is not running", index);
                return;
            }
        }

        drop(event_ring);

        // GET_DESCRIPTOR Device (max packet size and num configurations are unused)
        let (_max_packet_size, _num_configurations, vendor_id, product_id) = match self
            .command_transfer(
                &mut ep0_tranfer_ring,
                enabled_slot_id as u16,
                0x80,
                0x06,
                0x0100,
                0,
                18,
                Some(true),
            ) {
            Some(buf_virt) => {
                let resp = unsafe { core::slice::from_raw_parts(buf_virt as *const u8, 18) };
                let vid = u16::from_le_bytes([resp[8], resp[9]]);
                let pid = u16::from_le_bytes([resp[10], resp[11]]);
                (resp[7], resp[17], vid, pid)
            }
            _ => {
                println!(
                    "Port {} error: GET_DESCRIPTOR Device control transfer failed",
                    index
                );
                return;
            }
        };

        // GET_DESCRIPTOR Config
        let (configuration_desc_length, configuration_value) = match self.command_transfer(
            &mut ep0_tranfer_ring,
            enabled_slot_id as u16,
            0x80,
            0x06,
            0x0200,
            0,
            9,
            Some(true),
        ) {
            Some(buf_virt) => {
                let resp = unsafe { core::slice::from_raw_parts(buf_virt as *const u8, 9) };
                (resp[2] as u32 | ((resp[3] as u32) << 8), resp[5])
            }
            _ => {
                println!(
                    "Port {} error: GET_DESCRIPTOR Config control transfer failed",
                    index
                );
                return;
            }
        };

        let device_config = match self.command_transfer(
            &mut ep0_tranfer_ring,
            enabled_slot_id as u16,
            0x80,
            0x06,
            0x0200,
            0,
            configuration_desc_length as u16,
            Some(true),
        ) {
            Some(buf_virt) => unsafe {
                core::slice::from_raw_parts(
                    buf_virt as *const u8,
                    configuration_desc_length as usize,
                )
            },
            _ => {
                println!(
                    "Port {} error: GET_DESCRIPTOR Config control transfer failed",
                    index
                );
                return;
            }
        };

        let mut n = 0;
        let mut num_endpoints = 0;
        let mut class = 0;
        let mut subclass = 0;
        let mut protocol = 0;
        let mut bulk_in = 0;
        let mut bulk_out = 0;
        let mut in_size = 0;
        let mut out_size = 0;

        loop {
            if n >= configuration_desc_length {
                break;
            }

            let length = device_config[n as usize];
            let descriptor_type = device_config[(n + 1) as usize];

            match descriptor_type {
                4 => {
                    // interface descriptor
                    if device_config[(n + 3) as usize] != 0 {
                        println!(
                            "Port {} error: Interface descriptor alternate setting is not 0",
                            index
                        );
                        return;
                    }

                    num_endpoints = device_config[(n + 4) as usize];
                    class = device_config[(n + 5) as usize];
                    subclass = device_config[(n + 6) as usize];
                    protocol = device_config[(n + 7) as usize];
                }

                5 => {
                    if num_endpoints <= 0 {
                        println!(
                            "Port {} Warning: Found more endpoints than device advertises; stopping enumeration",
                            index
                        );
                        return;
                    }

                    // check if endpoint is BULK
                    if device_config[(n + 3) as usize] & 0b11 == 0b10 {
                        let endpoint_addr = device_config[(n + 2) as usize];
                        let ep_num = endpoint_addr & 0x0f;
                        let size = (device_config[(n + 4) as usize] as u16)
                            | ((device_config[(n + 5) as usize] as u16) << 8);
                        match (endpoint_addr >> 7) & 1 {
                            1 => {
                                bulk_out = ep_num;
                                out_size = size;
                            }
                            0 => {
                                bulk_in = ep_num;
                                in_size = size;
                            }
                            _ => {}
                        };
                    } else {
                        println!("Port {} Warning: Found non-bulk endpoint; ignoring", index);
                    }

                    num_endpoints -= 1;
                }
                _ => {}
            }

            n += length as u32;
        }

        if class != 0x08 || subclass != 0x06 || protocol != 0x50 {
            println!(
                "Port {} Warning: Found unsupported device; stopping enumeration",
                index
            );
            return;
        }

        if self
            .command_transfer(
                &mut ep0_tranfer_ring,
                enabled_slot_id as u16,
                0x00,
                0x09,
                configuration_value as u16,
                0,
                0,
                None,
            )
            .is_none()
        {
            println!(
                "Port {} error: SET_CONFIGURATION control transfer failed",
                index
            );
            return;
        };

        let Some((bulk_in_ring_phys, bulk_in_ring_virt)) = alloc_dma_frame() else {
            println!("Port {} error: Could not allocate DMA frame", index);
            return;
        };

        let Some((bulk_out_ring_phys, bulk_out_ring_virt)) = alloc_dma_frame() else {
            println!("Port {} error: Could not allocate DMA frame", index);
            return;
        };

        let mut device = XHCIDevice {
            regs: self.regs.clone(),
            slot_id: enabled_slot_id,
            ep_in: bulk_in,
            ep_out: bulk_out,
            bulk_in: Ring::new(bulk_in_ring_phys, bulk_in_ring_virt as u64, in_size as u16),
            bulk_out: Ring::new(
                bulk_out_ring_phys,
                bulk_out_ring_virt as u64,
                out_size as u16,
            ),
            event_ring: Arc::clone(&self.event_ring),
        };

        unsafe {
            (*(input_ctx_virt as *mut DeviceCtx))
                .input_control
                .add_flags = 0b01 | (1 << (bulk_in as u32) + 1) | (1 << (bulk_out as u32) + 1);
            (*(input_ctx_virt as *mut DeviceCtx)).slot = *(output_ctx_virt as *const SlotCtx);

            (*(input_ctx_virt as *mut DeviceCtx)).eps[bulk_in as usize] = EpCtx {
                ep_info: 1,
                ep_info2: EP_TYPE_BULK_IN | ((max_packet_size as u32) << 16) | (3 << 1), // bulk in EP type, Error count = 3
                deq_ptr: bulk_in_ring_phys | 1,
                tx_info: max_packet_size as u32,
                reserved: [0u32; 3],
            };

            (*(input_ctx_virt as *mut DeviceCtx)).eps[bulk_out as usize] = EpCtx {
                ep_info: 1,
                ep_info2: EP_TYPE_BULK_OUT | ((max_packet_size as u32) << 16) | (3 << 1), // bulk in EP type, Error count = 3
                deq_ptr: bulk_out_ring_phys | 1,
                tx_info: max_packet_size as u32,
                reserved: [0u32; 3],
            };
        }

        self.command_ring.enqueue(configure_endpoint_command_trb(
            input_ctx_phys,
            false,
            enabled_slot_id,
        ));
        self.regs.ring_command_doorbell();

        let mut event_ring = self.event_ring.lock();
        let mut i = 0;
        loop {
            if i >= 10_000_000 {
                break;
            }

            #[allow(unused_variables)]
            if let Some(event) = event_ring.dequeue(&self.regs) {
                match event {
                    XHCIEvent::CommandCompletionEvent {
                        cmd_trb_ptr,
                        completion_code,
                        parameter,
                        slot_id,
                    } => match unsafe { transmute::<u8, CompletionCode>(completion_code) } {
                        CompletionCode::Success => {
                            if slot_id != enabled_slot_id {
                                continue;
                            }
                        }
                        _ => {
                            println!(
                                "Port {} error: Configuring endpoint got completion code: {}",
                                index, completion_code
                            );
                            return;
                        }
                    },
                    _ => continue,
                }
                break;
            }

            i += 1;
        }

        let base = output_ctx_virt as *const u8;
        unsafe {
            let ep_in = (base.add(32 * (bulk_in as usize + 1))) as *const EpCtx;
            let ep_out = (base.add(32 * (bulk_out as usize + 1))) as *const EpCtx;

            if (*ep_in).ep_info & EP_STATE_MASK != EP_STATE_RUNNING
                || (*ep_out).ep_info & EP_STATE_MASK != EP_STATE_RUNNING
            {
                println!("Port {} error: EP IN or EP OUT is not running", index);
                return;
            }
        }

        device.initialize();

        self.devices.push(device);

        println!(
            "Succesfully initialized XHCI port {} (Speed: {}): Got VendorID={:04x} ProductID={:04x} Slot={} dev_addr={}",
            index,
            match device_speed {
                1 => "Full Speed (12 Mbps)",
                2 => "Low Speed (1.5 Mbps)",
                3 => "High Speed (480 Mbps)",
                4 => "SuperSpeed (5Gbps)",
                _ => "Unknown",
            },
            vendor_id,
            product_id,
            enabled_slot_id,
            device_addr
        )
    }
}
